//! Sondar, native build: hotkey -> microphone -> Deepgram live -> Groq clean-up -> paste, a tray icon, and a
//! dashboard that runs as its own process only while it is open (`--dashboard`).
//! Ctrl+Win starts, Ctrl+Win again pastes, Esc cancels. Hindi comes out in English letters.
//! `--open`: start (or reach the running copy) and open the dashboard.
#![windows_subsystem = "windows"]

mod audio;
mod dashboard;
mod deepgram;
mod hinglish;
mod history;
mod hook;
mod install;
mod messages;
mod paste;
mod pill;
mod polish;
mod setup;
mod styles;
mod tape;
mod tray;
mod ui;
mod util;
mod window;
mod writer;

use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use deepgram::{Ctl, Heard, CANCEL, FINISH};
use util::{log, memory_mb};
use writer::{Job, To, Writer};

pub enum Event {
    /// true: Ctrl+Shift+Win, written in your style; false: Ctrl+Win, Clean
    Start(bool),
    /// Shift came a moment later: in your style after all
    Style,
    /// the keys were another program's shortcut: as if nothing had happened
    Undo,
    /// true: with Shift, in your style
    Finish(bool, To),
    Cancel,
    /// close the message the pill shows
    Close,
    /// this recording stopped by itself
    Ended(u64, deepgram::Ended),
    /// the internet is gone, so this recording has paused: its microphone goes off (deepgram.rs switches it on again)
    Paused(u64),
    /// the PC is locked or going to sleep
    Away,
    Quit,
}

struct Session {
    /// the pill's number for it
    turn: u64,
    ctl: Arc<Ctl>,
    /// none once the recording has paused
    mic: Option<audio::Mic>,
    heard: thread::JoinHandle<Option<Heard>>,
    style: Option<String>,
}

fn main() {
    util::log_crashes();
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let after = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).map(String::as_str);
    if has("--focus-check") {
        // for testing: after 2 s, say whether the window in front has a text box to type into
        thread::sleep(Duration::from_secs(2));
        return paste::check();
    }
    if let Some(what) = after("--test") {
        return test(what, has("--style"));
    }
    if has("--pill-shots") {
        return pill::shots(std::path::Path::new(after("--pill-shots").unwrap_or("pill")));
    }
    if has("--pill-demo") {
        return pill_demo();
    }
    // draws the window without showing it: the steps come from a file, the pictures go beside it
    for (what, draw) in [("--dashboard-shots", dashboard::shots as fn(&str, &std::path::Path)), ("--setup-shots", setup::shots)] {
        // it presses real buttons, so only with a home of its own
        if let Some(steps) = after(what).filter(|_| std::env::var_os("SONDAR_HOME").is_some()).map(std::path::Path::new) {
            return draw(&std::fs::read_to_string(steps).unwrap_or_default(), steps.parent().unwrap_or(steps));
        }
    }
    if has("--dashboard") {
        return dashboard::run(has("--measure"), after("--page").and_then(|p| p.parse().ok()));
    }
    if has("--uninstall") {
        return setup::run(true);
    }
    if install::is_setup() {
        return setup::run(false);
    }
    if tray::already_running(has("--open")) {
        return; // one copy only; the running one opens the dashboard
    }
    let (tx, rx) = mpsc::channel::<Event>();
    hook::start(tx.clone());
    tray::start();
    pill::start();
    deepgram::keep_warm();
    tape::recover();
    writer::send_saved_ones();
    if has("--open") || util::key("deepgram").is_empty() {
        tray::open_dashboard(None); // the first time: straight to Settings > Keys
    }
    log(&format!("Sondar {} started, {} MB", env!("CARGO_PKG_VERSION"), memory_mb()));
    run(rx, tx);
}

/// The life of the app: one recording at a time, and whatever became of it goes to the writer.
fn run(events: Receiver<Event>, tx: Sender<Event>) {
    let writer = Writer::start();
    let mut session: Option<Session> = None;
    let restyle = |s: &mut Session| {
        let style = s.style.get_or_insert_with(styles::current);
        pill::style(s.turn, styles::label(style));
    };
    for ev in events {
        match (ev, session.take()) {
            (Event::Start(styled), None) => match begin(styled, &tx) {
                Ok(s) => session = Some(s),
                Err(m) => {
                    hook::idle();
                    util::sound("error");
                    m.show();
                }
            },
            (Event::Start(_), Some(s)) => {
                hook::idle(); // it was on after all
                finish(s, To::Window(paste::target()), &writer);
            }
            (Event::Style, Some(mut s)) => {
                restyle(&mut s);
                session = Some(s);
            }
            (Event::Finish(styled, to), Some(mut s)) => {
                if styled {
                    restyle(&mut s);
                }
                finish(s, to, &writer);
            }
            (Event::Undo, Some(s)) => {
                log("another program's shortcut: taken back");
                s.ctl.set(CANCEL);
                pill::undo();
                microphone_off(s.mic);
            }
            (Event::Cancel, Some(s)) => {
                util::sound("cancel");
                s.ctl.set(CANCEL);
                pill::undo(); // had you said something, the pill offers it in a moment
                microphone_off(s.mic);
            }
            (Event::Paused(turn), Some(mut s)) if s.turn == turn => {
                microphone_off(s.mic.take());
                session = Some(s);
            }
            (Event::Ended(turn, why), Some(s)) if s.turn == turn => stopped(s, why, &writer),
            (Event::Away, Some(s)) => stopped(s, deepgram::Ended::Away, &writer),
            (Event::Close, s) => {
                pill::close_message();
                session = s;
            }
            (Event::Quit, s) => {
                if let Some(s) = s {
                    s.ctl.set(CANCEL);
                    let _ = s.heard.join();
                }
                writer::give_up(); // it does not wait for the internet any more: the recordings are kept
                let until = Instant::now() + Duration::from_secs(10);
                while writer::pending() > 0 && Instant::now() < until {
                    thread::sleep(Duration::from_millis(50));
                }
                history::flush();
                log("quit");
                std::process::exit(0);
            }
            (_, s) => session = s, // for a recording that is already finished
        }
    }
}

/// The recording stopped by itself.
fn stopped(s: Session, why: deepgram::Ended, writer: &Writer) {
    log(&format!("stopped by itself: {why:?}"));
    hook::idle();
    finish(s, To::Pill(why), writer);
}

/// Starts a recording, or says why not.
fn begin(styled: bool, tx: &Sender<Event>) -> Result<Session, pill::Msg> {
    let key = util::key("deepgram");
    if key.is_empty() {
        return Err(messages::no_key());
    }
    let (lang, started) = (lang(), Instant::now());
    let style = styled.then(styles::current);
    // the pill shows the moment you press, before the microphone has opened
    let turn = pill::show(pill::State::Listening { style: style.as_deref().map(styles::label) });
    let (sound_tx, sound) = mpsc::channel::<Vec<u8>>();
    let mic = audio::Mic::start(sound_tx).map_err(|e| {
        log(&format!("could not start: {e:?}"));
        messages::no_sound(&e)
    })?;
    // the link opens while the microphone already records: nothing said in the first second is lost
    let ctl = Arc::new(Ctl::default());
    let heard = {
        let (ctl, style, tx) = (ctl.clone(), style.clone(), tx.clone());
        thread::spawn(move || {
            let tell = |e| {
                let _ = tx.send(e);
            };
            deepgram::listen(&key, tape::Tape::new(lang, style), sound, &ctl, turn, started, tell)
        })
    };
    log(&format!("listening ({lang}{})", if styled { ", style" } else { "" }));
    Ok(Session { turn, ctl, mic: Some(mic), heard, style })
}

fn finish(s: Session, to: To, writer: &Writer) {
    let stopped = Instant::now();
    util::sound("stop");
    s.ctl.set(FINISH);
    writer.add(Job { heard: s.heard, style: s.style, to, stopped });
    microphone_off(s.mic);
}

fn microphone_off(mic: Option<audio::Mic>) {
    drop(mic);
    audio::LEVEL.store(0, Ordering::Relaxed);
}

/// What you speak, from Settings: Deepgram's language code.
fn lang() -> &'static str {
    match util::load_json("settings.json")["speak"].as_str().unwrap_or("en") {
        "hinglish" | "mixed" => "hi", // "mixed" is from version 1
        _ => "en",
    }
}

/// `--test <wav> [--style]`: the clip takes the microphone's place and goes the whole way a dictation goes, at speaking
/// speed; the text and what the pill says end up in native-test-out.txt. `--test saved`: sends the recordings that wait.
/// SONDAR_TEST_DO="away 5" (or style, undo, cancel, stop; close: the X or Esc while it waits after you have stopped; again:
/// a second recording of four seconds): that happens after so many seconds.
fn test(what: &str, styled: bool) {
    if std::env::var_os("SONDAR_HOME").is_none() {
        return; // a test must never touch your own settings, History and recordings
    }
    let out = util::home().join("native-test-out.txt");
    let _ = std::fs::remove_file(&out);
    tape::recover();
    if what == "saved" {
        let r = writer::send_saved();
        let _ = std::fs::write(&out, format!("{r:?}, {} waiting\nPILL: {}\n", tape::waiting().len(), pill::said()));
        return;
    }
    std::env::set_var("SONDAR_TEST_MIC", what);
    deepgram::keep_warm();
    thread::sleep(Duration::from_millis(3500)); // as in the app: a line is ready
    let (tx, rx) = mpsc::channel::<Event>();
    let (keys, later) = (tx.clone(), tx.clone());
    thread::spawn(move || run(rx, tx));
    let _ = keys.send(Event::Start(styled));
    let what = std::env::var("SONDAR_TEST_DO").unwrap_or_default();
    if let Some((what, secs)) = what.split_once(' ') {
        let (what, secs, out) = (what.to_string(), secs.parse().unwrap_or(0.0), out.clone());
        thread::spawn(move || {
            thread::sleep(Duration::from_secs_f32(secs));
            log(&format!("test: {what}, the pill says {}", pill::said()));
            if what == "again" {
                let _ = later.send(Event::Start(false)); // you go on and say something else
                thread::sleep(Duration::from_secs(4));
            }
            let _ = later.send(match what.as_str() {
                "close" => Event::Close,
                "again" => Event::Finish(false, To::File(util::home().join("second.txt"))),
                "stop" => Event::Finish(false, To::File(out)),
                "away" => Event::Away,
                "style" => Event::Style,
                "undo" => Event::Undo,
                _ => Event::Cancel,
            });
        });
    }
    let busy = || writer::pending() > 0 || pill::offline() || matches!(pill::said().as_str(), "listening" | "writing");
    thread::sleep(Duration::from_millis(300));
    while busy() && !audio::clip::OVER.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(20)); // you are speaking
    }
    if pill::said() == "listening" {
        let _ = keys.send(Event::Finish(false, To::File(out.clone())));
        thread::sleep(Duration::from_millis(300));
    }
    while busy() {
        thread::sleep(Duration::from_millis(20));
    }
    thread::sleep(Duration::from_millis(300)); // a cancelled recording is put away a moment later
    let text = std::fs::read_to_string(&out).unwrap_or_default();
    let _ = std::fs::write(&out, format!("PILL: {}\nWAITING: {}\nTEXT: {text}\n", pill::said(), tape::waiting().len()));
}

/// `--pill-demo`: every pill state in turn on the screen, for checking how it moves.
fn pill_demo() {
    pill::start();
    thread::sleep(Duration::from_millis(400));
    for (name, state, words, trouble) in pill::samples() {
        log(&format!("pill demo: {name}"));
        let talking = matches!(state, pill::State::Listening { .. });
        let turn = pill::show(state);
        pill::trouble(turn, trouble);
        let all: Vec<&str> = words.split(' ').collect();
        for i in 0..16 {
            let k = if talking { (i + 1).min(all.len()) } else { all.len() };
            pill::live(turn, &all[..k].join(" "));
            audio::LEVEL.store(if talking { [3000, 9000, 6000, 12000, 4000, 8000][i % 6] } else { 0 }, Ordering::Relaxed);
            thread::sleep(Duration::from_millis(120));
        }
    }
    log(&format!("pill demo done, {} MB", memory_mb()));
}

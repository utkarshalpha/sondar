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
mod styles;
mod tape;
mod tray;
mod util;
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
    Toggle(bool),
    Cancel,
    /// this recording stopped by itself
    Ended(u64, deepgram::Ended),
    Quit,
}

struct Session {
    /// the pill's number for it
    turn: u64,
    ctl: Arc<Ctl>,
    mic: audio::Mic,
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
    if has("--dashboard") {
        return dashboard::run(has("--measure"));
    }
    if has("--uninstall") {
        return install::uninstall();
    }
    if install::install_if_needed() {
        return; // the installed copy has started
    }
    if tray::already_running(has("--open")) {
        return; // one copy only; the running one opens the dashboard
    }
    let (tx, rx) = mpsc::channel::<Event>();
    hook::start(tx.clone());
    tray::start();
    if util::key("deepgram").is_empty() {
        tray::open_dashboard(); // first run: straight to Settings > Keys
    }
    pill::start();
    deepgram::keep_warm();
    tape::recover();
    writer::send_saved_ones();
    if has("--open") {
        tray::open_dashboard();
    }
    log(&format!("Sondar {} started, {} MB", env!("CARGO_PKG_VERSION"), memory_mb()));
    run(rx, tx, || To::Window(paste::target()));
}

/// The life of the app: one recording at a time, and whatever became of it goes to the writer.
/// `place`: where the words go, asked at the moment you finish.
fn run(events: Receiver<Event>, tx: Sender<Event>, place: impl Fn() -> To) {
    let writer = Writer::start();
    let mut session: Option<Session> = None;
    for ev in events {
        match (ev, session.take()) {
            (Event::Toggle(styled), None) => match begin(styled, &tx) {
                Ok(s) => session = Some(s),
                Err(m) => {
                    util::sound("error");
                    m.show();
                }
            },
            // Shift held when starting or when finishing: written in your style
            (Event::Toggle(styled), Some(mut s)) => {
                if styled && s.style.is_none() {
                    s.style = Some(styles::current());
                    log("style asked for at the finish");
                }
                finish(s, place(), &writer);
            }
            (Event::Ended(turn, why), Some(s)) if s.turn == turn => {
                log(&format!("stopped by itself: {why:?}"));
                finish(s, To::Pill(why), &writer);
            }
            (Event::Ended(..), s) => session = s, // it was already finished
            (Event::Cancel, Some(s)) => {
                util::sound("cancel");
                s.ctl.set(CANCEL);
                messages::cancelled("").show();
                microphone_off(s.mic);
            }
            (Event::Cancel, None) => pill::close_message(),
            (Event::Quit, s) => {
                if let Some(s) = s {
                    s.ctl.set(CANCEL);
                    let _ = s.heard.join();
                }
                let until = Instant::now() + Duration::from_secs(10);
                while writer::pending() > 0 && Instant::now() < until {
                    thread::sleep(Duration::from_millis(50));
                }
                log("quit");
                std::process::exit(0);
            }
        }
        hook::set_recording(session.is_some());
    }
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
        match e {
            audio::NoMic::Missing => messages::no_microphone(),
            audio::NoMic::Blocked => messages::microphone_blocked(),
            audio::NoMic::Busy => messages::microphone_busy(),
            audio::NoMic::Other(_) => messages::microphone_failed(),
        }
    })?;
    // the link opens while the microphone already records: nothing said in the first second is lost
    let ctl = Arc::new(Ctl::default());
    let heard = {
        let (ctl, style, tx) = (ctl.clone(), style.clone(), tx.clone());
        thread::spawn(move || {
            let ended = |why| {
                let _ = tx.send(Event::Ended(turn, why));
            };
            deepgram::listen(&key, tape::Tape::new(lang, style), sound, &ctl, turn, started, ended)
        })
    };
    log(&format!("listening ({lang}{})", if styled { ", style" } else { "" }));
    Ok(Session { turn, ctl, mic, heard, style })
}

fn finish(s: Session, to: To, writer: &Writer) {
    let stopped = Instant::now();
    util::sound("stop");
    s.ctl.set(FINISH);
    writer.add(Job { heard: s.heard, style: s.style, to, stopped });
    microphone_off(s.mic);
}

fn microphone_off(mic: audio::Mic) {
    drop(mic);
    audio::LEVEL.store(0, Ordering::Relaxed);
}

/// What you speak, from Settings: Deepgram's language code.
fn lang() -> &'static str {
    match util::load_json("settings.json")["speak"].as_str().unwrap_or("en") {
        "hinglish" => "hi",
        "mixed" => "multi",
        _ => "en",
    }
}

/// `--test <wav> [--style]`: the clip takes the microphone's place and goes the whole way a dictation goes, at speaking
/// speed; the text and what the pill says end up in native-test-out.txt. `--test saved`: sends the recordings that wait.
fn test(what: &str, styled: bool) {
    let out = util::home().join("native-test-out.txt");
    let _ = std::fs::remove_file(&out);
    tape::recover();
    if what == "saved" {
        let r = writer::send_saved();
        let _ = std::fs::write(&out, format!("{r:?}, {} waiting\nPILL: {}\n", tape::waiting().len(), pill::said()));
        return;
    }
    std::env::set_var("SONDAR_TEST_MIC", what);
    let (tx, rx) = mpsc::channel::<Event>();
    let (keys, place) = (tx.clone(), out.clone());
    thread::spawn(move || run(rx, tx, move || To::File(place.clone())));
    let _ = keys.send(Event::Toggle(styled));
    let busy = || writer::pending() > 0 || matches!(pill::said().as_str(), "listening" | "writing");
    thread::sleep(Duration::from_millis(300));
    while busy() && !audio::clip::OVER.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(20)); // you are speaking
    }
    if pill::said() == "listening" {
        let _ = keys.send(Event::Toggle(false));
        thread::sleep(Duration::from_millis(300));
    }
    while busy() {
        thread::sleep(Duration::from_millis(20));
    }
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

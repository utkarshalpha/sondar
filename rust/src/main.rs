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
mod paste;
mod pill;
mod polish;
mod styles;
mod tray;
mod util;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use util::{log, memory_mb};

pub enum Event {
    /// true: Ctrl+Shift+Win, written in your style; false: Ctrl+Win, Clean
    Toggle(bool),
    Cancel,
}

struct Session {
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    _mic: audio::Mic,
    worker: thread::JoinHandle<Option<deepgram::Outcome>>,
    lang: &'static str,
    styled: bool,
    started: Instant,
}

/// `sondar-native --test clip.wav`: the clip goes through the same Deepgram and Hinglish steps as the mic,
/// and the result is written to ~/.sondar/native-test-out.txt. For regression tests without speaking.
/// `--test <wav> --style`: the whole recording sent at once, then written in the style in use, as the app does.
fn test_style(path: &str) {
    let out = util::home().join("native-test-out.txt");
    let Ok(b) = std::fs::read(path) else { let _ = std::fs::write(&out, "ERROR cannot read clip"); return };
    let lang = lang();
    let key = util::key("deepgram");
    let heard = deepgram::transcribe_file(&key, lang, b.get(44..).unwrap_or(&[])).unwrap_or_default();
    let mode = styles::current();
    let t = Instant::now();
    let text = polish::rewrite(heard.trim(), lang, &mode);
    let _ = std::fs::write(&out, format!("STYLE {} | {} ms\n\n{}\n\n----- what Deepgram heard -----\n{}", styles::label(&mode), t.elapsed().as_millis(), text, heard.trim()));
}

fn test_clip(path: &str) {
    let out = util::home().join("native-test-out.txt");
    let write = |s: &str| {
        let _ = std::fs::write(&out, s);
    };
    let Ok(b) = std::fs::read(path) else { return write("ERROR cannot read clip") };
    let find = |tag: &[u8]| (12..b.len().saturating_sub(8)).find(|&i| &b[i..i + 4] == tag);
    let (Some(f), Some(d)) = (find(b"fmt "), find(b"data")) else { return write("ERROR not a wav") };
    let u16at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]) as usize;
    let (ch, rate) = (u16at(f + 10), u32::from_le_bytes([b[f + 12], b[f + 13], b[f + 14], b[f + 15]]) as f64);
    let pcm: Vec<f32> = b[d + 8..]
        .chunks_exact(2 * ch)
        .map(|fr| fr.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32).sum::<f32>() / ch as f32)
        .collect();
    let step = rate / 16000.0;
    let mono16: Vec<u8> = (0..((pcm.len() as f64 / step) as usize))
        .flat_map(|i| (pcm[(i as f64 * step) as usize] as i16).to_le_bytes())
        .collect();
    let key = crate::util::key("deepgram");
    let settings = util::load_json("settings.json");
    let lang = if settings["speak"] == "hinglish" { "hi" } else if settings["speak"] == "mixed" { "multi" } else { "en" };
    let (atx, arx) = mpsc::channel::<Vec<u8>>();
    let (stop, cancel) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
    let s2 = stop.clone();
    let t0 = Instant::now();
    let w = thread::spawn(move || deepgram::run(&key, lang, arx, s2, cancel, t0));
    for c in mono16.chunks(640) {
        let _ = atx.send(c.to_vec());
        thread::sleep(std::time::Duration::from_millis(20)); // real speaking speed, like the mic
    }
    let stopped = Instant::now();
    stop.store(true, Ordering::SeqCst);
    match w.join().ok().flatten() {
        Some(o) => {
            let p = Instant::now();
            let text = polish::cleanup(o.text.trim(), lang);
            let polish_ms = p.elapsed().as_millis();
            write(&format!("OK lang={lang} connect={}ms stop->pasted={}ms polish={polish_ms}ms\nRAW: {}\n{text}", o.connect_ms, stopped.elapsed().as_millis(), hinglish::hinglish(o.text.trim())));
        }
        None => write("ERROR no result (see native-log.txt)"),
    }
}

fn main() {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--focus-check") {
        // for testing: after 2 s, say whether the window in front has a text box to type into
        std::thread::sleep(std::time::Duration::from_secs(2));
        log(&format!("focus check: text box {}", paste::has_field()));
        return;
    }
    if let Some(i) = args.iter().position(|a| a == "--test") {
        if let Some(p) = args.get(i + 1) {
            if args.iter().any(|a| a == "--style") {
                return test_style(p);
            }
            return test_clip(p);
        }
    }
    if args.iter().any(|a| a == "--pill-demo") {
        return pill_demo();
    }
    if args.iter().any(|a| a == "--dashboard") {
        return dashboard::run(args.iter().any(|a| a == "--measure"));
    }
    let open = args.iter().any(|a| a == "--open");
    if tray::already_running(open) {
        return; // one copy only; the running one opens the dashboard
    }
    let (tx, rx) = mpsc::channel::<Event>();
    hook::start(tx);
    tray::start();
    if util::key("deepgram").is_empty() {
        tray::open_dashboard(); // first run: straight to Settings > Keys
    }
    pill::start();
    deepgram::keep_warm();
    send_unsent_when_online();
    if open {
        tray::open_dashboard();
    }
    log(&format!("native test build started, {} MB", memory_mb()));

    let mut session: Option<Session> = None;
    for ev in rx {
        match (ev, session.take()) {
            (Event::Toggle(styled), None) => match begin(styled) {
                Ok(s) => session = Some(s),
                Err(e) => {
                    log(&format!("could not start: {e}"));
                    util::sound("error");
                    if e.contains("key") {
                        pill::notice(pill::Icon::Err, "Add your Deepgram key in Settings", "", None, 4);
                    } else {
                        pill::notice(pill::Icon::Err, "No microphone found", "", None, 3);
                    }
                }
            },
            // Shift held when starting or when finishing: written in your style
            (Event::Toggle(styled), Some(mut s)) => {
                if styled && !s.styled {
                    s.styled = true;
                    log("style asked for at the finish");
                }
                finish(s)
            }
            (Event::Cancel, Some(s)) => {
                util::sound("cancel");
                s.cancel.store(true, Ordering::SeqCst);
                s.stop.store(true, Ordering::SeqCst);
                pill::show(pill::State::Cancelled);
                log("cancelled");
            }
            (Event::Cancel, None) => {}
        }
        hook::set_recording(session.is_some());
    }
}

fn begin(styled: bool) -> Result<Session, String> {
    let key = crate::util::key("deepgram");
    if key.is_empty() {
        return Err("no Deepgram key in Settings".into());
    }
    let lang = lang();
    let started = Instant::now();
    // the pill shows the moment you press, before the mic has opened
    let style = styled.then(|| styles::label(&styles::current()));
    pill::show(pill::State::Listening { style });
    let (audio_tx, audio_rx) = mpsc::channel::<Vec<u8>>();
    // the socket opens while the mic already records: nothing said in the first second is lost
    let mic = audio::Mic::start(audio_tx)?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let (s2, c2) = (stop.clone(), cancel.clone());
    let worker = thread::spawn(move || deepgram::run(&key, lang, audio_rx, s2, c2, started));
    log(&format!("listening ({lang}{})", if styled { ", style" } else { "" }));
    Ok(Session { stop, cancel, _mic: mic, worker, started, lang, styled })
}

fn finish(s: Session) {
    let stopped = Instant::now();
    util::sound("stop");
    paste::remember(); // if you clicked into another box while talking, that one
    s.stop.store(true, Ordering::SeqCst);
    drop(s._mic); // mic off at once
    crate::audio::LEVEL.store(0, Ordering::Relaxed);
    pill::show(pill::State::Writing { style: s.styled.then(|| styles::label(&styles::current())) });
    let out = s.worker.join().ok().flatten();
    let Some(out) = out else {
        log("no result");
        pill::show(pill::State::Hidden);
        return;
    };
    let mut saved: Option<std::path::PathBuf> = None;
    let mut text = out.text.trim().to_string();
    let spoke = out.audio.len() as f32 / 32000.0;
    // the live link broke, or came back empty although you spoke: send the whole recording again
    if out.broken || (text.is_empty() && spoke > 1.5 && audio::PEAK.load(Ordering::Relaxed) > 1500) {
        log(&format!("live result incomplete ({} chars for {spoke:.0}s): sending the whole recording", text.len()));
        let key = crate::util::key("deepgram");
        match deepgram::transcribe_file(&key, s.lang, &out.audio) {
            Some(t) if t.trim().chars().count() >= text.chars().count() => text = t.trim().to_string(),
            Some(_) => {}
            None => {
                // no internet: keep the recording so it is never lost
                let dir = util::home().join("unsent recordings");
                let _ = std::fs::create_dir_all(&dir);
                let (y, m, d, h, mi) = history::now();
                let f = dir.join(format!("{y}-{m:02}-{d:02} {h:02}.{mi:02}.wav"));
                let _ = std::fs::write(&f, deepgram::wav(&out.audio));
                log(&format!("no internet: recording kept in {}", f.display()));
                saved = Some(f);
            }
        }
    }
    let _ = std::fs::write(util::home().join("last recording.wav"), deepgram::wav(&out.audio));
    let heard = Instant::now();
    let text = if text.is_empty() {
        text
    } else if s.styled {
        let mode = styles::current();
        polish::rewrite(&text, s.lang, &mode)
    } else {
        polish::cleanup(&text, s.lang)
    };
    let polish_ms = heard.elapsed().as_millis();
    let got_final = stopped.elapsed().as_millis();
    if text.is_empty() {
        if spoke >= 1.0 || saved.is_some() {
            util::sound("error"); // no error sound for a quick tap by mistake
        }
        if let Some(f) = saved {
            pill::notice(pill::Icon::Err, "No internet", "saved", Some(("Retry", pill::Act::Retry(f.to_string_lossy().into()))), 20);
            return;
        }
        let peak = audio::PEAK.load(Ordering::Relaxed);
        log(&format!("nothing heard (mic peak {peak} of 32767)"));
        if spoke < 1.0 {
            pill::show(pill::State::Hidden); // a quick tap by mistake: just close
            return;
        }
        let hint = if peak < 1500 { "check your mic" } else { "try a bit closer" };
        pill::notice(pill::Icon::Warn, "Nothing heard", hint, None, 2);
        return;
    }
    let busy = polish::WHY.load(Ordering::Relaxed) != polish::OK;
    if paste::can_paste() && paste::has_field() && paste::deliver(&text) {
        let note = busy.then(|| "as spoken, clean-up unavailable".to_string());
        pill::show(pill::State::Pasted { words: text.split_whitespace().count(), note, style: s.styled.then(|| styles::label(&styles::current())) });
    } else {
        paste::copy(&text);
        log("nowhere to paste: showed the card");
        pill::show(pill::State::Card { title: "Copied".into(), text: text.clone() });
    }
    history::remember(&text);
    history::add_usage(stopped.duration_since(s.started).as_secs_f32());
    log(&format!(
        "spoke {:.1}s | connect {} ms | first words {} ms | stop->final {} ms | polish {} ms | stop->pasted {} ms | {} chars | {} MB",
        stopped.duration_since(s.started).as_secs_f32(),
        out.connect_ms,
        out.first_words_ms.map(|m| m.to_string()).unwrap_or("-".into()),
        got_final,
        polish_ms,
        stopped.elapsed().as_millis(),
        text.chars().count(),
        memory_mb()
    ));
}

/// What you speak, from Settings: Deepgram's language code.
fn lang() -> &'static str {
    match util::load_json("settings.json")["speak"].as_str().unwrap_or("en") {
        "hinglish" => "hi",
        "mixed" => "multi",
        _ => "en",
    }
}

/// The pill's Retry: a recording kept while offline goes out again; the text lands on the clipboard and the card.
pub fn retry_unsent(path: &str) {
    send_unsent(path, false);
}

/// Runs for the life of the app: recordings kept while offline go out by themselves once the internet is back.
/// Never while you are speaking; quiet when still offline.
fn send_unsent_when_online() {
    thread::spawn(|| loop {
        thread::sleep(std::time::Duration::from_secs(20));
        if hook::recording() || util::key("deepgram").is_empty() {
            continue;
        }
        let Ok(dir) = std::fs::read_dir(util::home().join("unsent recordings")) else { continue };
        let mut files: Vec<_> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
        files.sort();
        for f in files {
            if hook::recording() || !send_unsent(&f.to_string_lossy(), true) {
                break;
            }
        }
    });
}

/// Sends one kept recording. Quiet: no pill when still offline (the background retry). True when it went out.
fn send_unsent(path: &str, quiet: bool) -> bool {
    let Ok(b) = std::fs::read(path) else {
        if !quiet { pill::show(pill::State::Hidden); }
        return false;
    };
    let key = crate::util::key("deepgram");
    let lang = lang();
    match deepgram::transcribe_file(&key, lang, b.get(44..).unwrap_or(&[])) {
        Some(t) if !t.trim().is_empty() => {
            let text = polish::cleanup(t.trim(), lang);
            paste::copy(&text);
            history::remember(&text);
            let _ = std::fs::remove_file(path);
            log(if quiet { "unsent recording sent by itself, internet back" } else { "unsent recording sent" });
            pill::show(pill::State::Card { title: "Sent and copied".into(), text });
            true
        }
        Some(_) => {
            let _ = std::fs::remove_file(path);
            if !quiet { pill::notice(pill::Icon::Warn, "Nothing heard", "", None, 4); }
            true
        }
        None => {
            if !quiet { pill::notice(pill::Icon::Err, "Still offline", "saved", Some(("Retry", pill::Act::Retry(path.to_string()))), 20); }
            false
        }
    }
}

/// `--pill-demo`: every pill state in turn, 2 s each, for checking the look without speaking.
fn pill_demo() {
    use pill::{Act, Icon, State};
    pill::start();
    thread::sleep(std::time::Duration::from_millis(400));
    let words = "so kal ki meeting mein thoda late ho jaunga please text bhej dena before 5 baje aur Rahul ko bhi bata dena and also send the deck to the whole team by tonight";
    // like real speech: one word at a time, and the newest word is first a wrong guess, then corrected
    let talk = |n: usize| {
        let w: Vec<&str> = words.split(' ').collect();
        for i in 0..n {
            let k = (i / 2 + 1).min(w.len());
            let mut shown = w[..k].join(" ");
            if i % 2 == 0 && k < w.len() {
                shown.push_str(" uh");
            }
            pill::live(&shown);
            audio::LEVEL.store([3000, 9000, 6000, 12000, 4000, 8000][i % 6], Ordering::Relaxed);
            thread::sleep(std::time::Duration::from_millis(120));
        }
    };
    let wait = || thread::sleep(std::time::Duration::from_millis(2000));
    pill::show(State::Listening { style: None });
    talk(60);
    pill::show(State::Listening { style: Some("Formal".into()) });
    pill::live("please share the deck before friday");
    talk(0);
    wait();
    pill::show(State::Writing { style: Some("Prompt".into()) });
    pill::live("Kal ki meeting mein thoda late ho jaunga.");
    wait();
    pill::show(State::Pasted { words: 12, note: None, style: Some("Prompt".into()) });
    wait();
    pill::show(State::Card { title: "Copied".into(), text: "Kal ki meeting mein thoda late ho jaunga, please text bhej dena before 5 baje aur Rahul ko bhi bata dena.".into() });
    wait();
    pill::notice(Icon::Err, "No internet", "saved", Some(("Retry", Act::Retry(String::new()))), 20);
    wait();
    pill::show(State::Listening { style: None });
    pill::offline();
    wait();
    pill::notice(Icon::Warn, "Nothing heard", "check your mic", None, 4);
    wait();
    pill::notice(Icon::Err, "No microphone found", "", None, 3);
    wait();
    pill::show(State::Pasted { words: 30, note: Some("as spoken, clean-up unavailable".into()), style: None });
    wait();
    pill::show(State::Cancelled);
    wait();
    pill::notice(Icon::Err, "Add your Deepgram key in Settings", "", None, 4);
    wait();
    log(&format!("pill demo done, {} MB", memory_mb()));
}

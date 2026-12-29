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
    let heard = match deepgram::transcribe_any(lang, b.get(44..).unwrap_or(&[])) {
        Ok((t, backup)) => format!("{}{t}", if backup { "[backup speech] " } else { "" }),
        Err(e) => format!("[speech failed: {e:?}]"),
    };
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
    pill::hint(3); // "Click or Ctrl Win to talk", so you can see Sondar is on
    if open {
        tray::open_dashboard();
    }
    log(&format!("native test build started, {} MB", memory_mb()));
    recover();
    thread::spawn(send_saved_loop);

    let mut session: Option<Session> = None;
    for ev in rx {
        match (ev, session.take()) {
            (Event::Toggle(styled), None) => match begin(styled) {
                Ok(s) => session = Some(s),
                Err(e) => {
                    log(&format!("could not start: {e}"));
                    util::sound("error");
                    if e.contains("key") {
                        pill::notice(pill::Icon::Key, "Add your Deepgram key", "to start talking", Some(("Add key", pill::Act::Keys)), 8);
                    } else {
                        pill::notice(pill::Icon::MicOff, "No microphone", "plug one in or check Windows", Some(("Settings", pill::Act::MicSettings)), 8);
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
                let _ = s.worker.join();
                let _ = std::fs::remove_file(deepgram::Keep::path()); // cancelled: nothing to keep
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
    let (audio_tx, audio_rx) = mpsc::channel::<Vec<u8>>();
    // the socket opens while the mic already records: nothing said in the first second is lost
    let mic = audio::Mic::start(audio_tx)?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let (s2, c2) = (stop.clone(), cancel.clone());
    let worker = thread::spawn(move || deepgram::run(&key, lang, audio_rx, s2, c2, started));
    log(&format!("listening ({lang}{})", if styled { ", style" } else { "" }));
    let style = styled.then(|| styles::label(&styles::current()));
    pill::show(pill::State::Listening { style });
    Ok(Session { stop, cancel, _mic: mic, worker, started, lang, styled })
}

fn finish(s: Session) {
    let stopped = Instant::now();
    util::sound("stop");
    s.stop.store(true, Ordering::SeqCst);
    drop(s._mic); // mic off at once
    crate::audio::LEVEL.store(0, Ordering::Relaxed);
    pill::show(pill::State::Writing);
    let out = s.worker.join().ok().flatten();
    let Some(out) = out else {
        log("no result");
        let _ = std::fs::remove_file(deepgram::Keep::path());
        pill::show(pill::State::Hidden);
        return;
    };
    let mut saved: Option<std::path::PathBuf> = None;
    let mut backup_speech = false;
    let mut key_problem = false;
    let mut text = out.text.trim().to_string();
    let spoke = out.audio.len() as f32 / 32000.0;
    // the live link broke, or came back empty although you spoke: send the whole recording again
    if out.broken || (text.is_empty() && spoke > 1.5 && audio::PEAK.load(Ordering::Relaxed) > 1500) {
        log(&format!("live result incomplete ({} chars for {spoke:.0}s): sending the whole recording", text.len()));
        match deepgram::transcribe_any(s.lang, &out.audio) {
            Ok((t, backup)) if t.trim().chars().count() >= text.chars().count() => {
                text = t.trim().to_string();
                backup_speech = backup;
            }
            Ok(_) => {}
            Err(deepgram::Fail::Offline) => {
                // no internet: keep the recording so it is never lost; it is sent by itself when the internet is back
                let f = keep_unsent(&out.audio, "");
                log(&format!("no internet: recording kept in {}", f.display()));
                saved = Some(f);
            }
            Err(why) => {
                if text.is_empty() {
                    // the speech services refused or are down: keep it too, and say which key to look at
                    let f = keep_unsent(&out.audio, "");
                    key_problem = why == deepgram::Fail::Key;
                    saved = Some(f);
                }
            }
        }
    }
    let _ = std::fs::remove_file(deepgram::Keep::path()); // it is either used now or kept in unsent recordings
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
        util::sound("error");
        if let Some(f) = saved {
            let retry = Some(("Retry", pill::Act::Retry(f.to_string_lossy().into())));
            if key_problem {
                pill::notice(pill::Icon::Key, "Speech key not working", "recording saved", Some(("Fix", pill::Act::Keys)), 10);
            } else {
                pill::notice(pill::Icon::Cloud, "Saved offline", "sends when you're back online", retry, 20);
            }
            return;
        }
        let peak = audio::PEAK.load(Ordering::Relaxed);
        log(&format!("nothing heard (mic peak {peak} of 32767)"));
        let hint = if peak < 1500 { "check your mic" } else { "try a bit closer" };
        pill::notice(pill::Icon::Mic, "Nothing heard", hint, Some(("Settings", pill::Act::SoundSettings)), 6);
        return;
    }
    if paste::can_paste() && paste::deliver(&text) {
        pill::show(pill::State::Pasted { words: text.split_whitespace().count(), note: paste_note(backup_speech) });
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
/// The small line after "Pasted" when something was not as usual.
fn paste_note(backup_speech: bool) -> Option<String> {
    use std::sync::atomic::Ordering::Relaxed;
    static LIMIT_SAID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(-1);
    let day = history::now().2 as i64;
    match polish::WHY.load(Relaxed) {
        polish::KEY => Some("as spoken, Groq key not working".into()),
        polish::LIMIT => Some("as spoken, daily limit reached".into()),
        polish::NO_ANSWER => Some("as spoken, clean-up didn't respond".into()),
        _ if backup_speech => Some("with backup speech, Deepgram not reachable".into()),
        // the main model is full for today: said once a day, then quiet
        _ if polish::ON_BACKUP.load(Relaxed) && LIMIT_SAID.swap(day, Relaxed) != day => Some("daily limit reached, backup on".into()),
        _ => None,
    }
}

/// Puts a recording in "unsent recordings", to go out when the internet is back. `tag` marks recovered ones.
fn keep_unsent(pcm: &[u8], tag: &str) -> std::path::PathBuf {
    let dir = util::home().join("unsent recordings");
    let _ = std::fs::create_dir_all(&dir);
    let (y, m, d, h, mi) = history::now();
    let mut f = dir.join(format!("{y}-{m:02}-{d:02} {h:02}.{mi:02}{tag}.wav"));
    let mut n = 2;
    while f.exists() {
        f = dir.join(format!("{y}-{m:02}-{d:02} {h:02}.{mi:02}{tag} ({n}).wav"));
        n += 1;
    }
    let _ = std::fs::write(&f, deepgram::wav(pcm));
    f
}

/// After a crash: the recording that was being made goes into "unsent recordings".
fn recover() {
    let p = deepgram::Keep::path();
    if let Ok(pcm) = std::fs::read(&p) {
        if pcm.len() > 32000 {
            let f = keep_unsent(&pcm[..pcm.len() & !1], " recovered");
            log(&format!("recovered a recording from last time: {}", f.display()));
        }
        let _ = std::fs::remove_file(&p);
    }
}

/// Sends one kept recording. The text goes to the clipboard and History, never pasted into whatever is in front now.
fn send_saved(path: &str) -> Result<(), deepgram::Fail> {
    let b = std::fs::read(path).map_err(|_| deepgram::Fail::Other)?;
    let lang = lang();
    let (t, _) = deepgram::transcribe_any(lang, b.get(44..).unwrap_or(&[]))?;
    let _ = std::fs::remove_file(path);
    if t.trim().is_empty() {
        log("unsent recording was silent");
        return Ok(());
    }
    let text = polish::cleanup(t.trim(), lang);
    paste::copy(&text);
    history::remember(&text);
    log("unsent recording sent");
    let title = if path.contains(" recovered") { "Sent from last time" } else { "Recording sent" };
    pill::show(pill::State::Card { title: title.into(), text });
    Ok(())
}

/// The pill's Retry.
pub fn retry_unsent(path: &str) {
    match send_saved(path) {
        Ok(()) => {}
        Err(deepgram::Fail::Offline) => pill::notice(pill::Icon::Cloud, "Still offline", "sends when you're back online", Some(("Retry", pill::Act::Retry(path.to_string()))), 20),
        Err(_) => pill::notice(pill::Icon::Key, "Speech key not working", "recording saved", Some(("Fix", pill::Act::Keys)), 10),
    }
}

/// Every 15 s: if recordings are waiting and you are not talking, send the oldest. Quiet while offline.
fn send_saved_loop() {
    thread::sleep(std::time::Duration::from_secs(4));
    loop {
        let dir = util::home().join("unsent recordings");
        let mut files: Vec<_> = std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect()).unwrap_or_default();
        files.sort();
        if let Some(f) = files.first() {
            if !hook::recording() {
                match send_saved(&f.to_string_lossy()) {
                    Ok(()) => continue, // the next one, if any, right after
                    Err(e) => {
                        log(&format!("unsent recordings wait ({e:?})"));
                        if e != deepgram::Fail::Offline {
                            thread::sleep(std::time::Duration::from_secs(300)); // a key problem will not fix itself in 15 s
                        }
                    }
                }
            }
        }
        thread::sleep(std::time::Duration::from_secs(15));
    }
}

/// `--pill-demo`: every pill state in turn, 2 s each, for checking the look without speaking.
fn pill_demo() {
    use pill::{Act, Icon, State};
    pill::start();
    thread::sleep(std::time::Duration::from_millis(400));
    let words = "so kal ki meeting mein thoda late ho jaunga please text bhej dena before 5 baje aur Rahul ko bhi bata dena";
    let talk = |n: usize| {
        for i in 0..n {
            let w: Vec<&str> = words.split(' ').collect();
            pill::live(&w[..(i * 2 + 2).min(w.len())].join(" "));
            audio::LEVEL.store([3000, 9000, 6000, 12000, 4000, 8000][i % 6], Ordering::Relaxed);
            thread::sleep(std::time::Duration::from_millis(100));
        }
    };
    let wait = || thread::sleep(std::time::Duration::from_millis(2000));
    let n = |i: Icon, b: &str, d: &str, btn: Option<(&str, Act)>| pill::notice(i, b, d, btn, 30);
    // 0-2 s resting bar, 2-4 s the hint
    wait();
    pill::hint(2);
    wait();
    pill::show(State::Listening { style: None });
    talk(20);
    pill::show(State::Listening { style: Some("Formal".into()) });
    pill::live("please share the deck before friday");
    talk(0);
    wait();
    pill::show(State::Listening { style: None });
    pill::lost(true);
    wait();
    pill::show(State::Listening { style: None });
    pill::offline();
    wait();
    pill::show(State::Writing);
    pill::live("Kal ki meeting mein thoda late ho jaunga.");
    wait();
    pill::show(State::Pasted { words: 42, note: None });
    thread::sleep(std::time::Duration::from_millis(1200));
    pill::show(State::Pasted { words: 30, note: Some("as spoken, Groq key not working".into()) });
    wait();
    pill::show(State::Card { title: "Copied".into(), text: "x".into() });
    wait();
    pill::show(State::Cancelled);
    thread::sleep(std::time::Duration::from_millis(1000));
    n(Icon::Cloud, "Saved offline", "sends when you're back online", Some(("Retry", Act::Retry(String::new()))));
    wait();
    pill::show(State::Card { title: "Recording sent".into(), text: "x".into() });
    wait();
    pill::show(State::Pasted { words: 18, note: Some("daily limit reached, backup on".into()) });
    wait();
    n(Icon::Mic, "Nothing heard", "check your mic", Some(("Settings", Act::SoundSettings)));
    wait();
    n(Icon::MicOff, "No microphone", "plug one in or check Windows", Some(("Settings", Act::MicSettings)));
    wait();
    n(Icon::Key, "Speech key not working", "recording saved", Some(("Fix", Act::Keys)));
    wait();
    n(Icon::Key, "Add your Deepgram key", "to start talking", Some(("Add key", Act::Keys)));
    wait();
    pill::show(State::Pasted { words: 25, note: Some("with backup speech, Deepgram not reachable".into()) });
    wait();
    pill::show(State::Card { title: "Sent from last time".into(), text: "x".into() });
    wait();
    log(&format!("pill demo done, {} MB", memory_mb()));
}

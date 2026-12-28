//! Sondar, native build. Slice 1: hotkey -> microphone -> Deepgram live -> paste.
//! While the Python app is still installed this test build listens on Ctrl+Alt+Space
//! (press to start, press again to paste, Esc to cancel) so the two never clash.
#![windows_subsystem = "windows"]

mod audio;
mod deepgram;
mod hook;
mod paste;
mod util;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::Instant;

use util::{log, memory_mb};

pub enum Event {
    Toggle,
    Cancel,
}

struct Session {
    stop: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    _mic: audio::Mic,
    worker: thread::JoinHandle<Option<deepgram::Outcome>>,
    started: Instant,
}

fn main() {
    let (tx, rx) = mpsc::channel::<Event>();
    hook::start(tx);
    log(&format!("native test build started, {} MB", memory_mb()));

    let mut session: Option<Session> = None;
    for ev in rx {
        match (ev, session.take()) {
            (Event::Toggle, None) => match begin() {
                Ok(s) => session = Some(s),
                Err(e) => log(&format!("could not start: {e}")),
            },
            (Event::Toggle, Some(s)) => finish(s),
            (Event::Cancel, Some(s)) => {
                s.cancel.store(true, Ordering::SeqCst);
                s.stop.store(true, Ordering::SeqCst);
                log("cancelled");
            }
            (Event::Cancel, None) => {}
        }
        hook::set_recording(session.is_some());
    }
}

fn begin() -> Result<Session, String> {
    let keys = util::load_json("keys.json");
    let key = keys["deepgram"].as_str().unwrap_or("").trim().to_string();
    if key.is_empty() {
        return Err("no Deepgram key in Settings".into());
    }
    let settings = util::load_json("settings.json");
    let lang = match settings["speak"].as_str().unwrap_or("en") {
        "hinglish" => "hi",
        "mixed" => "multi",
        _ => "en",
    };
    let started = Instant::now();
    let (audio_tx, audio_rx) = mpsc::channel::<Vec<u8>>();
    // the socket opens while the mic already records: nothing said in the first second is lost
    let mic = audio::Mic::start(audio_tx)?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = Arc::new(AtomicBool::new(false));
    let (s2, c2) = (stop.clone(), cancel.clone());
    let worker = thread::spawn(move || deepgram::run(&key, lang, audio_rx, s2, c2, started));
    log(&format!("listening ({lang})"));
    Ok(Session { stop, cancel, _mic: mic, worker, started })
}

fn finish(s: Session) {
    let stopped = Instant::now();
    s.stop.store(true, Ordering::SeqCst);
    drop(s._mic); // mic off at once
    let out = s.worker.join().ok().flatten();
    let Some(out) = out else {
        log("no result");
        return;
    };
    let text = out.text.trim().to_string();
    let got_final = stopped.elapsed().as_millis();
    if text.is_empty() {
        log("nothing heard");
        return;
    }
    paste::deliver(&text);
    log(&format!(
        "spoke {:.1}s | connect {} ms | first words {} ms | stop->final {} ms | stop->pasted {} ms | {} chars | {} MB",
        stopped.duration_since(s.started).as_secs_f32(),
        out.connect_ms,
        out.first_words_ms.map(|m| m.to_string()).unwrap_or("-".into()),
        got_final,
        stopped.elapsed().as_millis(),
        text.chars().count(),
        memory_mb()
    ));
}

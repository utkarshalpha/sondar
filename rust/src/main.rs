//! Sondar, native build. Slice 1: hotkey -> microphone -> Deepgram live -> paste.
//! Ctrl+Win starts, Ctrl+Win again pastes, Esc cancels. Hindi comes out in English letters.
#![windows_subsystem = "windows"]

mod audio;
mod deepgram;
mod hinglish;
mod hook;
mod paste;
mod polish;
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
    lang: &'static str,
    started: Instant,
}

/// `sondar-native --test clip.wav`: the clip goes through the same Deepgram and Hinglish steps as the mic,
/// and the result is written to ~/.sondar/native-test-out.txt. For regression tests without speaking.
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
    let keys = util::load_json("keys.json");
    let key = keys["deepgram"].as_str().unwrap_or("").trim().to_string();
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
            return test_clip(p);
        }
    }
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
                util::sound("error");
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
    util::sound("tap");
    log(&format!("listening ({lang})"));
    Ok(Session { stop, cancel, _mic: mic, worker, started, lang })
}

fn finish(s: Session) {
    let stopped = Instant::now();
    util::sound("tap");
    s.stop.store(true, Ordering::SeqCst);
    drop(s._mic); // mic off at once
    let out = s.worker.join().ok().flatten();
    let Some(out) = out else {
        log("no result");
        return;
    };
    let text = out.text.trim().to_string();
    let heard = Instant::now();
    let text = if text.is_empty() { text } else { polish::cleanup(&text, s.lang) };
    let polish_ms = heard.elapsed().as_millis();
    let got_final = stopped.elapsed().as_millis();
    if text.is_empty() {
        util::sound("error");
        log(&format!("nothing heard (mic peak {} of 32767)", audio::PEAK.load(Ordering::Relaxed)));
        return;
    }
    paste::deliver(&text);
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

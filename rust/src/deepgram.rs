//! One Deepgram live session on one thread: audio goes out, words come back.
//! The socket is non-blocking over rustls, which keeps its own buffers, so a write that would block is never
//! sent twice (Windows' own TLS did that and scrambled the audio).
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::util::log;

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

pub struct Outcome {
    pub text: String,
    /// every bit of audio of the session (16 kHz mono 16-bit), kept even when the live link breaks
    pub audio: Vec<u8>,
    /// the live link broke at some point, so `text` may be missing words
    pub broken: bool,
    pub connect_ms: u128,
    pub first_words_ms: Option<u128>,
}

#[derive(Default)]
struct Stats {
    chunks: usize,
    bytes: usize,
    msgs: usize,
    results: usize,
    last_err: String,
}

fn url(lang: &str) -> String {
    format!(
        "wss://api.deepgram.com/v1/listen?model=nova-3&language={lang}&encoding=linear16&sample_rate=16000&channels=1\
         &punctuate=true&smart_format=true&interim_results=true&endpointing=300{}",
        keyterms(lang)
    )
}

/// Dictionary words as Deepgram key terms, so names are heard right. English only: other languages get
/// them in the clean-up step instead.
fn keyterms(lang: &str) -> String {
    if lang != "en" {
        return String::new();
    }
    let enc = |w: &str| w.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    crate::util::words().iter().take(50).map(|w| format!("&keyterm={}", enc(w))).collect()
}

fn tcp(ws: &Ws) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    }
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
}

/// Sends one frame; a full socket buffer is not an error, the frame waits in tungstenite's queue.
fn send(ws: &mut Ws, m: Message, st: &mut Stats) -> bool {
    match ws.send(m) {
        Ok(()) => true,
        Err(e) if would_block(&e) => true,
        Err(e) => {
            st.last_err = format!("send: {e}");
            false
        }
    }
}

/// Reads all that has arrived. Returns false once the socket is closed or broken.
fn drain(ws: &mut Ws, finals: &mut Vec<String>, first: &mut Option<u128>, t0: Instant, st: &mut Stats, lang: &str, end: &mut f64) -> bool {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                st.msgs += 1;
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
                if v["type"] != "Results" {
                    if v["type"] != "Metadata" {
                        log(&format!("deepgram says: {}", t.chars().take(200).collect::<String>()));
                    }
                    continue;
                }
                st.results += 1;
                let words = v["channel"]["alternatives"][0]["transcript"].as_str().unwrap_or("");
                if !words.is_empty() && first.is_none() {
                    *first = Some(t0.elapsed().as_millis());
                }
                let fin = v["is_final"].as_bool() == Some(true);
                if fin {
                    if !words.is_empty() {
                        finals.push(words.to_string());
                    }
                    *end = v["start"].as_f64().unwrap_or(0.0) + v["duration"].as_f64().unwrap_or(0.0);
                }
                // the pill shows only your last few words, still-changing ones included: a glance, not a page
                let mut shown: Vec<&str> = finals.iter().rev().take(2).map(|s| s.as_str()).collect();
                shown.reverse();
                if !fin && !words.is_empty() {
                    shown.push(words);
                }
                let all_words: Vec<&str> = shown.iter().flat_map(|s| s.split_whitespace()).collect();
                let line = all_words[all_words.len().saturating_sub(5)..].join(" ");
                crate::pill::live(&if lang == "hi" { crate::hinglish::hinglish(&line) } else { line });
            }
            Ok(Message::Close(c)) => {
                if let Some(c) = c {
                    if c.code != tungstenite::protocol::frame::coding::CloseCode::Normal {
                        st.last_err = format!("closed: {} {}", c.code, c.reason);
                    }
                }
                return false;
            }
            Ok(_) => st.msgs += 1,
            Err(e) if would_block(&e) => {
                let _ = ws.flush();
                return true;
            }
            Err(tungstenite::Error::ConnectionClosed) => return false,
            Err(e) => {
                st.last_err = format!("read: {e}");
                return false;
            }
        }
    }
}

/// Opens one live link, ready for non-blocking use.
fn open(key: &str, lang: &str) -> Result<Ws, String> {
    let mut req = url(lang).into_client_request().map_err(|e| e.to_string())?;
    req.headers_mut().insert("Authorization", format!("Token {key}").parse().map_err(|_| "bad key".to_string())?);
    let (ws, _) = tungstenite::connect(req).map_err(|e| e.to_string())?;
    if let Some(t) = tcp(&ws) {
        let _ = t.set_nodelay(true);
        let _ = t.set_nonblocking(true);
    }
    Ok(ws)
}

/// Every chunk also goes to a file as you speak, so a crash never loses what was said.
/// The next start finds it and sends it (see `recover` in main).
pub struct Keep(Option<std::io::BufWriter<std::fs::File>>, Instant);
impl Keep {
    pub fn path() -> std::path::PathBuf {
        crate::util::home().join("recording in progress.pcm")
    }
    fn new() -> Keep {
        Keep(std::fs::File::create(Keep::path()).ok().map(std::io::BufWriter::new), Instant::now())
    }
    fn push(&mut self, c: &[u8]) {
        use std::io::Write;
        if let Some(f) = self.0.as_mut() {
            let _ = f.write_all(c);
            if self.1.elapsed() > Duration::from_secs(2) {
                let _ = f.flush();
                self.1 = Instant::now();
            }
        }
    }
}

pub fn run(key: &str, lang: &str, audio: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, cancel: Arc<AtomicBool>, t0: Instant) -> Option<Outcome> {
    let mut all: Vec<u8> = Vec::new();
    let mut keep = Keep::new();
    let mut ws = match open(key, lang) {
        Ok(x) => x,
        Err(e) => {
            // no live link at all: keep recording anyway, the whole clip is sent once you stop.
            // A refused key is not "offline": the backup speech service takes it at the end.
            log(&format!("deepgram connect failed: {e}"));
            if !refused(&e) {
                crate::pill::offline();
            }
            while !stop.load(Ordering::SeqCst) {
                if let Ok(c) = audio.recv_timeout(Duration::from_millis(20)) { keep.push(&c); all.extend_from_slice(&c); }
            }
            while let Ok(c) = audio.try_recv() { keep.push(&c); all.extend_from_slice(&c); }
            if cancel.load(Ordering::SeqCst) { return None; }
            return Some(Outcome { text: String::new(), audio: all, broken: true, connect_ms: t0.elapsed().as_millis(), first_words_ms: None });
        }
    };
    let connect_ms = t0.elapsed().as_millis();
    let (mut finals, mut first, mut st) = (Vec::new(), None, Stats::default());
    let mut alive = true;
    // where this link's audio starts in the recording, and where Deepgram's last sure words end (seconds)
    let (mut base, mut end) = (0.0f64, 0.0f64);
    let mut next_try = Instant::now();
    let mut reconnects = 0;
    // test only: SONDAR_TEST_DROP=<seconds> cuts the live link once at that point, to check the reconnect
    let mut drop_at = std::env::var("SONDAR_TEST_DROP").ok().and_then(|s| s.parse::<f32>().ok());

    // while talking: keep every chunk, send it as it comes, read words in between.
    // If the link breaks, recording goes on: nothing you say is dropped.
    while !stop.load(Ordering::SeqCst) {
        match audio.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
                keep.push(&chunk);
                all.extend_from_slice(&chunk);
                if alive {
                    st.chunks += 1;
                    st.bytes += chunk.len();
                    alive = send(&mut ws, Message::Binary(chunk.into()), &mut st);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if alive && drop_at.is_some_and(|d| all.len() as f32 / 32000.0 >= d) {
            drop_at = None;
            let _ = ws.close(None);
            st.last_err = "test drop".into();
            alive = false;
            log("live link broke (test drop); still recording, reconnecting");
            crate::pill::lost(true);
            crate::util::sound("cancel");
        }
        if alive {
            alive = drain(&mut ws, &mut finals, &mut first, t0, &mut st, lang, &mut end);
            if !alive {
                log(&format!("live link broke after {:.1}s ({}); still recording, reconnecting", all.len() as f32 / 32000.0, st.last_err));
                crate::pill::lost(true);
                crate::util::sound("cancel"); // one low tap, once
            }
        }
        // link lost while you are still talking: open a new one and pick up from the last sure words,
        // so the live words carry on and nothing is said twice
        if !alive && Instant::now() >= next_try && reconnects < 20 {
            next_try = Instant::now() + Duration::from_secs(2);
            if let Ok(nw) = open(key, lang) {
                let _ = ws.close(None);
                ws = nw;
                reconnects += 1;
                base += end;
                end = 0.0;
                let from = ((base * 16000.0) as usize * 2).min(all.len());
                for c in all[from..].chunks(3200) {
                    st.bytes += c.len();
                    send(&mut ws, Message::Binary(c.to_vec().into()), &mut st);
                }
                st.last_err.clear();
                alive = true;
                crate::pill::lost(false);
                log(&format!("live link back (try {reconnects}), resent from {base:.1}s"));
            }
        }
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = ws.close(None);
        return None;
    }
    // stopped: send what is still queued, ask Deepgram to finish now, wait for the last words
    if alive {
        while let Ok(chunk) = audio.try_recv() {
            all.extend_from_slice(&chunk);
            st.chunks += 1;
            st.bytes += chunk.len();
            send(&mut ws, Message::Binary(chunk.into()), &mut st);
        }
        send(&mut ws, Message::Text(r#"{"type":"Finalize"}"#.into()), &mut st);
        send(&mut ws, Message::Text(r#"{"type":"CloseStream"}"#.into()), &mut st);
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && drain(&mut ws, &mut finals, &mut first, t0, &mut st, lang, &mut end) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    log(&format!(
        "session: sent {} chunks ({:.1}s of audio), got {} messages, {} results{}",
        st.chunks,
        st.bytes as f32 / 32000.0,
        st.msgs,
        st.results,
        if st.last_err.is_empty() { String::new() } else { format!(", problem: {}", st.last_err) }
    ));
    while let Ok(c) = audio.try_recv() { keep.push(&c); all.extend_from_slice(&c); }
    let broken = !alive || !st.last_err.is_empty();
    Some(Outcome { text: finals.join(" "), audio: all, broken, connect_ms, first_words_ms: first })
}

/// A 16 kHz mono 16-bit WAV file around raw audio.
pub fn wav(pcm: &[u8]) -> Vec<u8> {
    let mut w = Vec::with_capacity(44 + pcm.len());
    let n = pcm.len() as u32;
    w.extend_from_slice(b"RIFF"); w.extend_from_slice(&(36 + n).to_le_bytes()); w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes()); w.extend_from_slice(&1u16.to_le_bytes()); w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&16000u32.to_le_bytes()); w.extend_from_slice(&32000u32.to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes()); w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data"); w.extend_from_slice(&n.to_le_bytes()); w.extend_from_slice(pcm);
    w
}

/// Why sending a recording did not work.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fail {
    /// no internet
    Offline,
    /// the service refused the key (wrong, expired or out of credit)
    Key,
    /// anything else: the service is down or answered oddly
    Other,
}

/// A refused key, from a connect error: 401 wrong, 402 out of credit, 403 not allowed.
pub fn refused(e: &str) -> bool {
    ["401", "402", "403"].iter().any(|c| e.contains(c))
}

fn fail_of(e: &ureq::Error) -> Fail {
    match e {
        ureq::Error::Status(401..=403, _) => Fail::Key,
        ureq::Error::Status(..) => Fail::Other,
        ureq::Error::Transport(_) => Fail::Offline,
    }
}

/// The whole recording in one go (Deepgram's file transcription): used when the live link broke.
pub fn transcribe_file(key: &str, lang: &str, pcm: &[u8]) -> Result<String, Fail> {
    if key.is_empty() {
        return Err(Fail::Key);
    }
    let url = format!("https://api.deepgram.com/v1/listen?model=nova-3&language={lang}&punctuate=true&smart_format=true{}", keyterms(lang));
    let secs = 30 + pcm.len() as u64 / 32000 / 2; // generous: long clips take longer
    match ureq::post(&url).timeout(Duration::from_secs(secs)).set("Authorization", &format!("Token {key}")).set("Content-Type", "audio/wav").send_bytes(&wav(pcm)) {
        Ok(r) => {
            let v: serde_json::Value = r.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or(Fail::Other)?;
            Ok(v["results"]["channels"][0]["alternatives"][0]["transcript"].as_str().unwrap_or("").to_string())
        }
        Err(e) => {
            log(&format!("file transcription failed: {e}"));
            Err(fail_of(&e))
        }
    }
}

/// The backup speech service: Groq's Whisper, with the Groq key you already have.
pub fn transcribe_backup(lang: &str, pcm: &[u8]) -> Result<String, Fail> {
    let key = crate::util::key("groq");
    if key.is_empty() {
        return Err(Fail::Key);
    }
    let b = "----sondar-backup-7c2f";
    let mut body = Vec::new();
    let mut field = |name: &str, val: &str| {
        body.extend_from_slice(format!("--{b}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{val}\r\n").as_bytes());
    };
    field("model", "whisper-large-v3-turbo");
    field("response_format", "json");
    if lang == "en" || lang == "hi" {
        field("language", lang);
    }
    body.extend_from_slice(format!("--{b}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(&wav(pcm));
    body.extend_from_slice(format!("\r\n--{b}--\r\n").as_bytes());
    let secs = 30 + pcm.len() as u64 / 32000 / 2;
    match ureq::post("https://api.groq.com/openai/v1/audio/transcriptions")
        .timeout(Duration::from_secs(secs))
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", &format!("multipart/form-data; boundary={b}"))
        .send_bytes(&body)
    {
        Ok(r) => {
            let v: serde_json::Value = r.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or(Fail::Other)?;
            Ok(v["text"].as_str().unwrap_or("").trim().to_string())
        }
        Err(e) => {
            log(&format!("backup speech failed: {e}"));
            Err(fail_of(&e))
        }
    }
}

/// Deepgram first; if it refuses the key or is down (but the internet works), the backup service.
/// The bool says the backup was used.
pub fn transcribe_any(lang: &str, pcm: &[u8]) -> Result<(String, bool), Fail> {
    match transcribe_file(&crate::util::key("deepgram"), lang, pcm) {
        Ok(t) => Ok((t, false)),
        Err(Fail::Offline) => Err(Fail::Offline),
        Err(why) => {
            log(&format!("deepgram not usable ({why:?}): trying the backup speech service"));
            match transcribe_backup(lang, pcm) {
                Ok(t) => Ok((t, true)),
                Err(Fail::Offline) => Err(Fail::Offline),
                Err(_) => Err(why),
            }
        }
    }
}

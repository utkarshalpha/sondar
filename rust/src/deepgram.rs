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
fn drain(ws: &mut Ws, finals: &mut Vec<String>, first: &mut Option<u128>, t0: Instant, st: &mut Stats, lang: &str) -> bool {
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
                if fin && !words.is_empty() {
                    finals.push(words.to_string());
                }
                // the pill shows the last few sentences, still-changing words included
                let mut shown: Vec<&str> = finals.iter().rev().take(6).map(|s| s.as_str()).collect();
                shown.reverse();
                if !fin && !words.is_empty() {
                    shown.push(words);
                }
                let line = shown.join(" ");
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

pub fn run(key: &str, lang: &str, audio: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, cancel: Arc<AtomicBool>, t0: Instant) -> Option<Outcome> {
    let mut req = url(lang).into_client_request().ok()?;
    req.headers_mut().insert("Authorization", format!("Token {key}").parse().ok()?);
    let mut all: Vec<u8> = Vec::new();
    let (mut ws, _) = match tungstenite::connect(req) {
        Ok(x) => x,
        Err(e) => {
            // no live link at all: keep recording anyway, the whole clip is sent once you stop
            log(&format!("deepgram connect failed: {e}"));
            crate::pill::offline();
            while !stop.load(Ordering::SeqCst) {
                if let Ok(c) = audio.recv_timeout(Duration::from_millis(20)) { all.extend_from_slice(&c); }
            }
            while let Ok(c) = audio.try_recv() { all.extend_from_slice(&c); }
            if cancel.load(Ordering::SeqCst) { return None; }
            return Some(Outcome { text: String::new(), audio: all, broken: true, connect_ms: t0.elapsed().as_millis(), first_words_ms: None });
        }
    };
    let connect_ms = t0.elapsed().as_millis();
    if let Some(t) = tcp(&ws) {
        let _ = t.set_nodelay(true);
        let _ = t.set_nonblocking(true);
    }
    let (mut finals, mut first, mut st) = (Vec::new(), None, Stats::default());
    let mut alive = true;

    // while talking: keep every chunk, send it as it comes, read words in between.
    // If the link breaks, recording goes on: nothing you say is dropped.
    while !stop.load(Ordering::SeqCst) {
        match audio.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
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
        if alive {
            alive = drain(&mut ws, &mut finals, &mut first, t0, &mut st, lang);
            if !alive {
                log(&format!("live link broke after {:.1}s ({}); still recording", all.len() as f32 / 32000.0, st.last_err));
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
        while Instant::now() < until && drain(&mut ws, &mut finals, &mut first, t0, &mut st, lang) {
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
    while let Ok(c) = audio.try_recv() { all.extend_from_slice(&c); }
    let broken = !st.last_err.is_empty() || !alive && st.bytes + 32000 < all.len();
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

/// The whole recording in one go (Deepgram's file transcription): used when the live link broke.
pub fn transcribe_file(key: &str, lang: &str, pcm: &[u8]) -> Option<String> {
    let url = format!("https://api.deepgram.com/v1/listen?model=nova-3&language={lang}&punctuate=true&smart_format=true{}", keyterms(lang));
    let secs = 30 + pcm.len() as u64 / 32000 / 2; // generous: long clips take longer
    match ureq::post(&url).timeout(Duration::from_secs(secs)).set("Authorization", &format!("Token {key}")).set("Content-Type", "audio/wav").send_bytes(&wav(pcm)) {
        Ok(r) => {
            let v: serde_json::Value = serde_json::from_str(&r.into_string().ok()?).ok()?;
            Some(v["results"]["channels"][0]["alternatives"][0]["transcript"].as_str().unwrap_or("").to_string())
        }
        Err(e) => {
            log(&format!("file transcription failed: {e}"));
            None
        }
    }
}

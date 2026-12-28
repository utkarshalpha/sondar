//! One Deepgram live session on one thread: audio goes out, words come back.
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::util::log;

pub struct Outcome {
    pub text: String,
    pub connect_ms: u128,
    pub first_words_ms: Option<u128>,
}

fn url(lang: &str) -> String {
    format!(
        "wss://api.deepgram.com/v1/listen?model=nova-3&language={lang}&encoding=linear16&sample_rate=16000&channels=1\
         &punctuate=true&smart_format=true&interim_results=true&endpointing=300"
    )
}

fn set_timeout(ws: &WebSocket<MaybeTlsStream<TcpStream>>, d: Duration) {
    let tcp = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::NativeTls(s) => Some(s.get_ref()),
        _ => None,
    };
    if let Some(t) = tcp {
        let _ = t.set_read_timeout(Some(d));
        let _ = t.set_nodelay(true);
    }
}

/// Reads what has arrived, without waiting long. Returns false once the socket is closed.
fn drain(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, finals: &mut Vec<String>, first: &mut Option<u128>, t0: Instant) -> bool {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&t) else { continue };
                if v["type"] != "Results" {
                    continue;
                }
                let words = v["channel"]["alternatives"][0]["transcript"].as_str().unwrap_or("");
                if !words.is_empty() && first.is_none() {
                    *first = Some(t0.elapsed().as_millis());
                }
                if v["is_final"].as_bool() == Some(true) && !words.is_empty() {
                    finals.push(words.to_string());
                }
            }
            Ok(Message::Close(_)) => return false,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::TimedOut =>
            {
                return true
            }
            Err(_) => return false,
        }
    }
}

pub fn run(key: &str, lang: &str, audio: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, cancel: Arc<AtomicBool>, t0: Instant) -> Option<Outcome> {
    let mut req = url(lang).into_client_request().ok()?;
    req.headers_mut().insert("Authorization", format!("Token {key}").parse().ok()?);
    let (mut ws, _) = match tungstenite::connect(req) {
        Ok(x) => x,
        Err(e) => {
            log(&format!("deepgram connect failed: {e}"));
            return None;
        }
    };
    let connect_ms = t0.elapsed().as_millis();
    set_timeout(&ws, Duration::from_millis(5));
    let (mut finals, mut first) = (Vec::new(), None);

    // while talking: send each chunk as it comes, read words in between
    while !stop.load(Ordering::SeqCst) {
        match audio.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
                if ws.send(Message::Binary(chunk.into())).is_err() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if !drain(&mut ws, &mut finals, &mut first, t0) {
            break;
        }
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = ws.close(None);
        return None;
    }
    // stopped: send what is still queued, ask Deepgram to finish now, wait for the last words
    while let Ok(chunk) = audio.try_recv() {
        let _ = ws.send(Message::Binary(chunk.into()));
    }
    let _ = ws.send(Message::Text(r#"{"type":"Finalize"}"#.into()));
    let _ = ws.send(Message::Text(r#"{"type":"CloseStream"}"#.into()));
    set_timeout(&ws, Duration::from_millis(50));
    let until = Instant::now() + Duration::from_secs(4);
    while Instant::now() < until && drain(&mut ws, &mut finals, &mut first, t0) {}
    Some(Outcome { text: finals.join(" "), connect_ms, first_words_ms: first })
}

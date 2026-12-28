//! One Deepgram live session on one thread: audio goes out, words come back.
//! The socket is non-blocking (tungstenite supports that over TLS); a read timeout is not used, because
//! a timed-out read in the middle of a TLS record leaves the connection broken on Windows.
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
         &punctuate=true&smart_format=true&interim_results=true&endpointing=300"
    )
}

fn tcp(ws: &Ws) -> Option<&TcpStream> {
    match ws.get_ref() {
        MaybeTlsStream::Plain(s) => Some(s),
        MaybeTlsStream::NativeTls(s) => Some(s.get_ref()),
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
fn drain(ws: &mut Ws, finals: &mut Vec<String>, first: &mut Option<u128>, t0: Instant, st: &mut Stats) -> bool {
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
                if v["is_final"].as_bool() == Some(true) && !words.is_empty() {
                    finals.push(words.to_string());
                }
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
    let (mut ws, _) = match tungstenite::connect(req) {
        Ok(x) => x,
        Err(e) => {
            log(&format!("deepgram connect failed: {e}"));
            return None;
        }
    };
    let connect_ms = t0.elapsed().as_millis();
    if let Some(t) = tcp(&ws) {
        let _ = t.set_nodelay(true);
        let _ = t.set_nonblocking(true);
    }
    let (mut finals, mut first, mut st) = (Vec::new(), None, Stats::default());
    let mut alive = true;

    // while talking: send each chunk as it comes, read words in between
    while alive && !stop.load(Ordering::SeqCst) {
        match audio.recv_timeout(Duration::from_millis(20)) {
            Ok(chunk) => {
                st.chunks += 1;
                st.bytes += chunk.len();
                alive = send(&mut ws, Message::Binary(chunk.into()), &mut st);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        alive = alive && drain(&mut ws, &mut finals, &mut first, t0, &mut st);
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = ws.close(None);
        return None;
    }
    // stopped: send what is still queued, ask Deepgram to finish now, wait for the last words
    if alive {
        while let Ok(chunk) = audio.try_recv() {
            st.chunks += 1;
            st.bytes += chunk.len();
            send(&mut ws, Message::Binary(chunk.into()), &mut st);
        }
        send(&mut ws, Message::Text(r#"{"type":"Finalize"}"#.into()), &mut st);
        send(&mut ws, Message::Text(r#"{"type":"CloseStream"}"#.into()), &mut st);
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until && drain(&mut ws, &mut finals, &mut first, t0, &mut st) {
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
    Some(Outcome { text: finals.join(" "), connect_ms, first_words_ms: first })
}

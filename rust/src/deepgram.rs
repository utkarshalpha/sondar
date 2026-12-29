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
         &punctuate=true&smart_format=true&interim_results=true&endpointing=300&diarize=true{}",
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

/// One finished piece of speech: Deepgram's text, and each word with who said it.
pub struct Part {
    text: String,
    words: Vec<(String, i64)>,
}

fn part(text: &str, words: &serde_json::Value) -> Part {
    let words = words.as_array().map(|a| a.iter().map(|w| {
        (w["punctuated_word"].as_str().or(w["word"].as_str()).unwrap_or("").to_string(), w["speaker"].as_i64().unwrap_or(0))
    }).collect()).unwrap_or_default();
    Part { text: text.to_string(), words }
}

/// Everything said, by you only: when a second voice in the room (or on a call) is clearly not the main one,
/// its words are left out. Two people talking about equally: both kept, nothing is lost by a wrong guess.
fn join(parts: &[Part], note: bool) -> String {
    let mut count = std::collections::HashMap::new();
    for (_, s) in parts.iter().flat_map(|p| p.words.iter()) {
        *count.entry(*s).or_insert(0usize) += 1;
    }
    let total: usize = count.values().sum();
    let (main, most) = count.iter().max_by_key(|(_, n)| **n).map(|(s, n)| (*s, *n)).unwrap_or((0, 0));
    if note {
        let mut seen: Vec<_> = count.iter().map(|(s, n)| format!("voice {s}: {n} words")).collect();
        seen.sort();
        log(&format!("voices heard: {}", if seen.is_empty() { "no speaker info".into() } else { seen.join(", ") }));
    }
    let only_me = crate::util::load_json("settings.json")["my_voice_only"].as_bool().unwrap_or(true);
    if !only_me || count.len() < 2 || total < 8 || most * 10 < total * 6 {
        return parts.iter().map(|p| p.text.as_str()).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    }
    let mine: Vec<&str> = parts.iter().flat_map(|p| p.words.iter()).filter(|(_, s)| *s == main).map(|(w, _)| w.as_str()).collect();
    if note && mine.len() < total {
        log(&format!("another voice left out: kept {} of {} words", mine.len(), total));
    }
    mine.join(" ")
}

/// Reads all that has arrived. Returns false once the socket is closed or broken.
fn drain(ws: &mut Ws, finals: &mut Vec<Part>, first: &mut Option<u128>, t0: Instant, st: &mut Stats, lang: &str, end: &mut f64) -> bool {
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
                        finals.push(part(words, &v["channel"]["alternatives"][0]["words"]));
                    }
                    *end = v["start"].as_f64().unwrap_or(0.0) + v["duration"].as_f64().unwrap_or(0.0);
                }
                // the pill shows about five words: send it only the last few, so a long dictation never slows it down
                let mut line = join(finals, false);
                if !fin && !words.is_empty() {
                    line.push(' ');
                    line.push_str(words);
                }
                let all: Vec<&str> = line.split_whitespace().collect();
                let tail = all[all.len().saturating_sub(16)..].join(" ");
                crate::pill::live(&if lang == "hi" { crate::hinglish::hinglish(&tail) } else { tail });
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

/// Runs for the life of the app: looks Deepgram up every 30 s while someone used the PC in the last 10 minutes,
/// so a press never waits on finding the server (that cost up to 0.5 s). A ready connection was tried and dropped:
/// Deepgram closes an idle one within 5 to 10 s.
pub fn keep_warm() {
    std::thread::spawn(|| loop {
        let used = unsafe {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
            let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            GetLastInputInfo(&mut li) != 0 && windows_sys::Win32::System::SystemInformation::GetTickCount().wrapping_sub(li.dwTime) < 600_000
        };
        if used {
            use std::net::ToSocketAddrs;
            let _ = ("api.deepgram.com", 443).to_socket_addrs();
        }
        std::thread::sleep(Duration::from_secs(30));
    });
}

/// Opens one live link, ready for non-blocking use.
fn open(key: &str, lang: &str) -> Result<Ws, String> {
    let req = || -> Result<tungstenite::handshake::client::Request, String> {
        let mut req = url(lang).into_client_request().map_err(|e| e.to_string())?;
        req.headers_mut().insert("Authorization", format!("Token {key}").parse().map_err(|_| "bad key".to_string())?);
        Ok(req)
    };
    // never wait forever on a silent network: 5 s to reach Deepgram, 8 s for the handshake
    use std::net::ToSocketAddrs;
    let addrs: Vec<_> = ("api.deepgram.com", 443).to_socket_addrs().map_err(|e| e.to_string())?.collect();
    let sock = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(5)).ok()).ok_or("could not reach Deepgram")?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(8)));
    let ws = tungstenite::client_tls(req()?, sock).map_err(|e| e.to_string())?.0;
    if let Some(t) = tcp(&ws) {
        let _ = t.set_read_timeout(None);
        let _ = t.set_write_timeout(None);
    }
    if let Some(t) = tcp(&ws) {
        let _ = t.set_nodelay(true);
        let _ = t.set_nonblocking(true);
    }
    Ok(ws)
}

pub fn run(key: &str, lang: &str, audio: Receiver<Vec<u8>>, stop: Arc<AtomicBool>, cancel: Arc<AtomicBool>, t0: Instant) -> Option<Outcome> {
    let mut all: Vec<u8> = Vec::new();
    let mut ws = match open(key, lang) {
        Ok(x) => x,
        Err(e) => {
            // no live link at all: keep recording anyway, the whole clip is sent once you stop
            log(&format!("deepgram connect failed: {e}"));
            crate::pill::offline(true);
            while !stop.load(Ordering::SeqCst) {
                if let Ok(c) = audio.recv_timeout(Duration::from_millis(20)) { all.extend_from_slice(&c); }
            }
            while let Ok(c) = audio.try_recv() { all.extend_from_slice(&c); }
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
                all.extend_from_slice(&chunk);
                if alive {
                    st.chunks += 1;
                    st.bytes += chunk.len();
                    alive = send(&mut ws, Message::Binary(chunk.into()), &mut st);
                    if !alive {
                        log(&format!("live link broke after {:.1}s ({}); still recording, reconnecting", all.len() as f32 / 32000.0, st.last_err));
                    }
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
        }
        if alive {
            alive = drain(&mut ws, &mut finals, &mut first, t0, &mut st, lang, &mut end);
            if !alive {
                log(&format!("live link broke after {:.1}s ({}); still recording, reconnecting", all.len() as f32 / 32000.0, st.last_err));
            }
        }
        if !alive {
            crate::pill::offline(true);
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
                crate::pill::offline(false);
                log(&format!("live link back (try {reconnects}), resent from {base:.1}s"));
            }
        }
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = ws.close(None);
        // Esc is pressed by mistake too (it also stops other apps): what was heard stays in History
        let said = join(&finals, false);
        let said = if lang == "hi" { crate::hinglish::hinglish(&said) } else { said };
        let n = said.split_whitespace().count();
        if n >= 3 {
            crate::history::remember(&said);
            log(&format!("cancelled: kept {n} words in History"));
        }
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
    while let Ok(c) = audio.try_recv() { all.extend_from_slice(&c); }
    // a link that broke even once may have missed words around the break: the whole recording goes out again
    let broken = !alive || !st.last_err.is_empty() || reconnects > 0;
    Some(Outcome { text: join(&finals, true), audio: all, broken, connect_ms, first_words_ms: first })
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
    let url = format!("https://api.deepgram.com/v1/listen?model=nova-3&language={lang}&punctuate=true&smart_format=true&diarize=true{}", keyterms(lang));
    let secs = 30 + pcm.len() as u64 / 32000 / 2; // generous: long clips take longer
    match ureq::post(&url).timeout(Duration::from_secs(secs)).set("Authorization", &format!("Token {key}")).set("Content-Type", "audio/wav").send_bytes(&wav(pcm)) {
        Ok(r) => {
            let v: serde_json::Value = serde_json::from_str(&r.into_string().ok()?).ok()?;
            let alt = &v["results"]["channels"][0]["alternatives"][0];
            Some(join(&[part(alt["transcript"].as_str().unwrap_or(""), &alt["words"])], true))
        }
        Err(e) => {
            log(&format!("file transcription failed: {e}"));
            None
        }
    }
}

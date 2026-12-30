//! The link to Deepgram: sound goes out while you talk, words come back.
//!
//! The recording on disk (tape.rs) is the truth and the link only ever reads from it. So a slow start, a normal dictation
//! and a broken connection are one and the same: send from the place up to which the words are sure. The words count as
//! complete only when Deepgram has confirmed as many seconds as there are on the tape; otherwise the whole recording
//! goes out again (writer.rs).
//!
//! The socket never blocks. rustls keeps its own buffers, so a write that has to wait is never sent twice.
use std::collections::HashMap;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{HandshakeError, Message, WebSocket};
use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};

use crate::audio::Mic;
use crate::tape::{Tape, BYTES_PER_SECOND};
use crate::util::log;
use crate::Event;

type Secure = rustls::StreamOwned<rustls::ClientConnection, TcpStream>;
type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// The same service at two places, for the same key and the same price. From India Europe is almost twice as close.
const PLACES: [&str; 2] = ["api.deepgram.com", "api.eu.deepgram.com"];
/// No sign of life for this long: the link is dead, even if Windows has not noticed.
const SILENT: Duration = Duration::from_secs(8);
/// Silent for this long: is there any internet at all? And no answer to that either until SILENT: there is none.
const DOUBT: Duration = Duration::from_secs(3);
/// The internet is gone for longer than this: then you are busy with something else, and the microphone must not come on
/// by itself any more. What you have said is written as soon as that is possible.
const PATIENCE: Duration = Duration::from_secs(300);
/// A tenth of a second: how close to the end of the tape counts as all of it.
const TAIL: usize = BYTES_PER_SECOND / 10;

/// Why the words are not here (yet).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// no internet
    Offline,
    /// the internet is there, Deepgram does not answer
    Down,
    Key,
    Credit,
    /// too many requests at once
    Limit,
    /// it will not take this recording, now or later
    Refused,
}

impl Trouble {
    fn of(status: u16) -> Trouble {
        match status {
            401 | 403 => Trouble::Key,
            402 => Trouble::Credit,
            408 | 429 => Trouble::Limit,
            400..=499 => Trouble::Refused,
            _ => Trouble::Down,
        }
    }

    /// Trying again by itself can help.
    pub fn passes(self) -> bool {
        matches!(self, Trouble::Offline | Trouble::Down | Trouble::Limit)
    }

    /// What the pill says about it while you speak. Without internet the recording has paused, otherwise it goes on.
    pub fn while_recording(self) -> &'static str {
        match self {
            Trouble::Offline => crate::pill::WAITS,
            Trouble::Key => "Key refused, still recording",
            Trouble::Credit => "Credit used up, still recording",
            _ => "Deepgram isn't answering, still recording",
        }
    }
}

// ------------------------------------------------------------------ what is asked for

/// `lang`: "hi" (Hinglish) or "en".
/// mip_opt_out: Deepgram keeps recordings to train its models unless every request says no.
fn options(lang: &str) -> String {
    format!("model=nova-3&language={lang}&punctuate=true&smart_format=true&diarize=true&mip_opt_out=true{}", keyterms(&crate::util::words()))
}

/// How many Dictionary words go along, counted from the first. Deepgram takes 500 pieces of words and refuses the whole
/// dictation above that. A piece has at least one byte, so this many bytes always fit.
pub fn heard(words: &[String]) -> usize {
    let mut room = 450;
    let fits = |w: &&String| {
        let yes = w.len() <= room;
        room = room.saturating_sub(w.len());
        yes
    };
    words.iter().take(50).take_while(fits).count()
}

/// Dictionary words as Deepgram key terms, so names are heard right. The clean-up step gets all of them as well.
fn keyterms(words: &[String]) -> String {
    let enc = |w: &str| w.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    words[..heard(words)].iter().map(|w| format!("&keyterm={}", enc(w))).collect()
}

// ------------------------------------------------------------------ connecting

/// Shared by every request: the list of trusted certificates is loaded once.
pub fn tls() -> Arc<rustls::ClientConfig> {
    static T: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    T.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        Arc::new(rustls::ClientConfig::builder().with_root_certificates(roots).with_no_client_auth())
    })
    .clone()
}

static NEAR: AtomicUsize = AtomicUsize::new(0);

/// The nearer place; after a failed try the other one.
fn place(tries: usize) -> &'static str {
    PLACES[(NEAR.load(Ordering::Relaxed) + tries) % PLACES.len()]
}

/// Knocks at both three times and remembers who opens sooner. Nothing is sent. False: nobody did, no internet.
fn find_near() -> bool {
    let knocks = PLACES.map(|host| {
        std::thread::spawn(move || {
            let _ = (host, 443).to_socket_addrs(); // looked up before, so only the way there counts
            let knock = |_| {
                let t = Instant::now();
                reach(host).map(|_| t.elapsed().as_millis())
            };
            (0..3).filter_map(knock).min()
        })
    });
    let took = knocks.map(|k| k.join().ok().flatten());
    let near = (0..PLACES.len()).filter(|i| took[*i].is_some()).min_by_key(|i| took[*i]);
    if let Some(i) = near {
        if NEAR.swap(i, Ordering::Relaxed) != i {
            log(&format!("deepgram: {} is nearer ({took:?} ms)", PLACES[i]));
        }
    }
    near.is_some()
}

/// The first address that answers. A server has several, of the old and the new kind (IPv4, IPv6), and on some networks
/// one kind leads nowhere: the next is tried after a quarter of a second instead of after the first has given up.
fn reach(host: &str) -> Option<TcpStream> {
    if pretend_offline() {
        return None;
    }
    let all: Vec<SocketAddr> = (host, 443).to_socket_addrs().ok()?.collect();
    let first_kind = all.first()?.is_ipv6();
    let (a, b): (Vec<_>, Vec<_>) = all.into_iter().partition(|x| x.is_ipv6() == first_kind);
    let mut order = Vec::new();
    for i in 0..3 {
        order.extend(a.get(i).into_iter().chain(b.get(i)).copied());
    }
    let (tx, rx) = channel();
    let won = Arc::new(AtomicBool::new(false));
    for (i, addr) in order.into_iter().enumerate() {
        let (tx, won) = (tx.clone(), won.clone());
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250 * i as u64));
            if !won.load(Ordering::Relaxed) {
                if let Ok(s) = TcpStream::connect_timeout(&addr, Duration::from_secs(5)) {
                    won.store(true, Ordering::Relaxed);
                    let _ = tx.send(s);
                }
            }
        });
    }
    drop(tx);
    rx.recv().ok() // the first one; nothing at all once every try has given up
}

/// A secure line to the server, with nothing asked yet.
fn secure(host: &str) -> Result<Secure, Trouble> {
    let sock = reach(host).ok_or(Trouble::Offline)?;
    let _ = sock.set_nodelay(true);
    let _ = sock.set_read_timeout(Some(Duration::from_secs(8)));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(8)));
    let name = rustls::pki_types::ServerName::try_from(host.to_string()).map_err(|_| Trouble::Down)?;
    let mut s = Secure::new(rustls::ClientConnection::new(tls(), name).map_err(|_| Trouble::Down)?, sock);
    while s.conn.is_handshaking() {
        if let Err(e) = s.conn.complete_io(&mut s.sock) {
            log(&format!("deepgram: no secure line ({:?})", e.kind()));
            return Err(Trouble::Down);
        }
    }
    Ok(s)
}

/// Starts a live session on a secure line.
fn begin(line: Secure, host: &str, key: &str, lang: &str) -> Result<Ws, Trouble> {
    let url = format!("wss://{host}/v1/listen?{}&encoding=linear16&sample_rate=16000&channels=1&interim_results=true&endpointing=300", options(lang));
    let mut req = url.into_client_request().map_err(|_| Trouble::Refused)?;
    req.headers_mut().insert("Authorization", format!("Token {key}").parse().map_err(|_| Trouble::Key)?);
    match tungstenite::client(req, MaybeTlsStream::Rustls(line)) {
        Ok((ws, _)) => {
            if let MaybeTlsStream::Rustls(s) = ws.get_ref() {
                let _ = s.get_ref().set_nonblocking(true);
            }
            Ok(ws)
        }
        Err(HandshakeError::Failure(tungstenite::Error::Http(r))) => {
            let why = r.headers().get("dg-error").and_then(|v| v.to_str().ok()).unwrap_or("");
            log(&format!("deepgram said no: {} {}", r.status().as_u16(), why.chars().take(120).collect::<String>()));
            Err(Trouble::of(r.status().as_u16()))
        }
        Err(_) => Err(Trouble::Down),
    }
}

/// Is there a way to Deepgram at all? A secure line is opened and closed again, and nothing is sent. (A plain knock would
/// not do: in a hotel or on a train the network itself answers for everybody until you have signed in.)
pub fn reachable() -> bool {
    !pretend_offline() && PLACES.iter().any(|host| secure(host).is_ok())
}

/// For tests: SONDAR_TEST_OFFLINE=<seconds>, no internet for that long after the start; or "4-20", from then till then.
fn pretend_offline() -> bool {
    static T: OnceLock<(Instant, [f32; 2])> = OnceLock::new();
    let (t0, [from, till]) = T.get_or_init(|| {
        let what = std::env::var("SONDAR_TEST_OFFLINE").unwrap_or_default();
        let (from, till) = what.split_once('-').unwrap_or(("0", &what));
        (Instant::now(), [from, till].map(|s| s.parse().unwrap_or(0.0)))
    });
    (*from..*till).contains(&t0.elapsed().as_secs_f32())
}

/// A secure line opened ahead of time. Nothing is sent on it until you press.
struct Ready {
    line: Secure,
    host: &'static str,
    since: Instant,
}

static READY: Mutex<Option<Ready>> = Mutex::new(None);
/// Deepgram hangs up on a silent line after a minute (in Europe; in America after ten seconds).
const KEEPS: Duration = Duration::from_secs(50);
/// the last dictation, or the start of the app
static USED: Mutex<Option<Instant>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// A live session, as soon as possible: on the line kept ready, if there is one. When nothing has come back for a while, a
/// new line is tried beside it, then another at the other place, and so on: the first to answer is taken.
fn connect(key: &str, lang: &'static str, tries: usize) -> Result<Ws, Trouble> {
    if pretend_offline() {
        return Err(Trouble::Offline);
    }
    *lock(&USED) = Some(Instant::now());
    let ready = lock(&READY).take().filter(|r| r.since.elapsed() < KEEPS);
    let kept = ready.is_some();
    let (tx, rx) = channel();
    let go = |line: Option<Secure>, host: &'static str, n: usize| {
        let (tx, key) = (tx.clone(), key.to_string());
        std::thread::spawn(move || {
            // for tests: SONDAR_TEST_DEAD=1, the first line is closed; SONDAR_TEST_SILENT=2, the first two never answer
            let test = |name: &str| std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(0usize);
            if n < test("SONDAR_TEST_DEAD") {
                line.as_ref().map(|l| l.sock.shutdown(std::net::Shutdown::Both));
            }
            if n < test("SONDAR_TEST_SILENT") {
                std::thread::sleep(Duration::from_secs(20));
            }
            let _ = tx.send((host, line.map_or_else(|| secure(host), Ok).and_then(|l| begin(l, host, &key, lang))));
        });
    };
    match ready {
        Some(r) => go(Some(r.line), r.host, 0),
        None => go(None, place(tries), 0),
    }
    let mut patience = Duration::from_millis(if kept { 700 } else { 2500 });
    let (mut tried, mut open, mut why) = (1, 1, Trouble::Offline);
    while open > 0 {
        let next = match rx.recv_timeout(patience) {
            Ok((_, Ok(ws))) => return Ok(ws),
            Ok((host, Err(t))) => {
                (open, why) = (open - 1, t);
                match t.passes() {
                    true => (kept && tried == 1).then(|| place(tries)), // the kept line had been cut
                    false if host == PLACES[0] => return Err(t),
                    false => Some(PLACES[0]), // your key was checked there: only that place can refuse it
                }
            }
            Err(_) => (tried < 4).then(|| place(tries + tried - usize::from(kept))),
        };
        if let Some(host) = next {
            go(None, host, tried);
            (tried, open) = (tried + 1, open + 1);
        }
        patience = Duration::from_millis(2500);
    }
    Err(why)
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
}

// ------------------------------------------------------------------ the words

/// One finished piece of speech: Deepgram's text, and each word with who said it.
struct Part {
    text: String,
    words: Vec<(String, i64)>,
}

fn part(alt: &serde_json::Value) -> Part {
    let words = alt["words"].as_array().map(|a| {
        a.iter().map(|w| (w["punctuated_word"].as_str().or(w["word"].as_str()).unwrap_or("").to_string(), w["speaker"].as_i64().unwrap_or(0))).collect()
    });
    Part { text: alt["transcript"].as_str().unwrap_or("").to_string(), words: words.unwrap_or_default() }
}

/// What was said, and what another voice in the room said (left out of the text).
#[derive(Default, Debug, PartialEq)]
pub struct Words {
    pub text: String,
    pub others: String,
}

/// The voice that leads clearly: two thirds of at least eight words. Then the others are left out of the text; they go
/// into the History entry and the pill says so, so a wrong guess never costs you your own words.
fn main_voice(parts: &[Part]) -> Option<i64> {
    let mut count: HashMap<i64, usize> = HashMap::new();
    for (_, who) in parts.iter().flat_map(|p| &p.words) {
        *count.entry(*who).or_default() += 1;
    }
    let total: usize = count.values().sum();
    let (who, most) = count.iter().max_by_key(|(_, n)| **n)?;
    (count.len() > 1 && total >= 8 && most * 3 >= total * 2).then_some(*who)
}

fn join(parts: &[Part], only: Option<i64>) -> Words {
    let line = |v: Vec<&str>| v.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
    let Some(me) = only else { return Words { text: line(parts.iter().map(|p| p.text.as_str()).collect()), others: String::new() } };
    let of = |mine: bool| line(parts.iter().flat_map(|p| &p.words).filter(|(_, who)| (*who == me) == mine).map(|(w, _)| w.as_str()).collect());
    Words { text: of(true), others: of(false) }
}

fn my_voice_only() -> bool {
    crate::util::load_json("settings.json")["my_voice_only"].as_bool().unwrap_or(true)
}

/// Asks on the side whether anything can be reached. The answer comes into the number: 1 yes, 2 no.
fn look_around() -> Arc<AtomicU8> {
    let found = Arc::new(AtomicU8::new(0));
    let tell = found.clone();
    std::thread::spawn(move || tell.store(if reach(place(0)).is_some() { 1 } else { 2 }, Ordering::SeqCst));
    found
}

// ------------------------------------------------------------------ one dictation's link

enum Wire {
    Opening(Receiver<Result<Ws, Trouble>>),
    Up(Box<Ws>),
    /// the next try
    Down(Instant),
    /// key or credit: trying again would not help
    GaveUp,
}

/// What broke the link: the reason for you, and for the log.
type Broken = (Trouble, String);

/// Deepgram answers on a beat: first after one second of sound, then once every second. It knows a word when it has heard
/// about half a second of voice. So the sound waits until your voice begins and goes out with some silence ahead of it, just
/// so much that the beat falls half a second into your first word. Sent as it comes, the word would wait for the beat, up to
/// a second. This gives the length of that silence. None: not yet.
fn on_the_beat(tape: &Tape) -> Option<usize> {
    let now = tape.len();
    let beat = match tape.voice {
        Some(from) => now.max(from + BYTES_PER_SECOND / 2),
        None if now >= BYTES_PER_SECOND * 3 / 2 => now, // not a word so far, or a microphone too soft to tell
        None => return None,
    };
    Some(beat.next_multiple_of(BYTES_PER_SECOND) - beat)
}

/// That silence, softer than any room. With plain zeros the first answer came back empty now and then.
fn hush(bytes: usize) -> Vec<u8> {
    let mut x = 0x2545_F491u32;
    let mut soft = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x % 17) as i16 - 8
    };
    (0..bytes / 2).flat_map(|_| soft().to_le_bytes()).collect()
}

struct Link {
    key: String,
    lang: &'static str,
    /// the pill's number for this recording
    turn: u64,
    t0: Instant,
    wire: Wire,
    /// where on the tape this link began, and how far it has been sent
    base: usize,
    sent: usize,
    /// the silence sent ahead of the first sound; none yet: the sound still waits for its moment
    lead: Option<usize>,
    /// you have stopped: nothing waits any more
    over: bool,
    /// up to here on the tape the words are final
    sure: usize,
    parts: Vec<Part>,
    /// the words after `sure`, still changing
    guess: String,
    /// how many links it took
    links: u32,
    fails: u32,
    /// the internet is gone, and the recording has paused
    lost: bool,
    /// Deepgram has gone silent: is there any internet?
    doubt: Option<Arc<AtomicU8>>,
    /// there is none
    gone: bool,
    alive: Instant,
    pinged: Instant,
    /// the socket takes no more for now
    full: bool,
    /// Deepgram's own count at the end of this link, in seconds
    heard: Option<f64>,
    closed: bool,
    only_me: bool,
    words_at: Instant,
    connect_ms: Option<u128>,
    first_ms: Option<u128>,
    results: usize,
    /// for tests: SONDAR_TEST_DROP=<seconds>, the link is cut once at that point
    cut: Option<f32>,
}

impl Link {
    fn new(key: &str, lang: &'static str, turn: u64, t0: Instant) -> Link {
        let now = Instant::now();
        Link {
            key: key.into(),
            lang,
            turn,
            t0,
            wire: Wire::Down(now), // the first turn dials
            base: 0,
            sent: 0,
            lead: None,
            over: false,
            sure: 0,
            parts: Vec::new(),
            guess: String::new(),
            links: 0,
            fails: 0,
            lost: false,
            doubt: None,
            gone: false,
            alive: now,
            pinged: now,
            full: false,
            heard: None,
            closed: false,
            only_me: my_voice_only(),
            words_at: now,
            connect_ms: None,
            first_ms: None,
            results: 0,
            cut: std::env::var("SONDAR_TEST_DROP").ok().and_then(|s| s.parse().ok()),
        }
    }

    fn dial(&mut self) {
        let (tx, rx) = channel();
        // after a break the nearer place again: it catches up at once (America works through what was missed at little more
        // than speaking speed, so your last words would come seconds late)
        let (key, lang, tries) = (self.key.clone(), self.lang, self.fails.saturating_sub(1) as usize);
        std::thread::spawn(move || {
            let _ = tx.send(connect(&key, lang, tries));
        });
        self.wire = Wire::Opening(rx);
    }

    fn broke(&mut self, (t, why): Broken) {
        self.fails += 1;
        let (was, gone) = (self.lost, std::mem::take(&mut self.gone));
        // a new try comes first, at once: if that works you never notice
        self.lost = match t {
            Trouble::Offline => was || gone || self.fails > 1,
            Trouble::Down => was, // the way out is only half back
            _ => false,
        };
        if !(was && self.lost) {
            let now = if self.lost { "the recording pauses" } else { "still recording" };
            log(&format!("live link: {why} at {:.1} s of sound ({t:?}); {now}", self.sent as f32 / BYTES_PER_SECOND as f32));
        }
        if self.lost || t != Trouble::Offline {
            crate::pill::trouble(self.turn, Some(if self.lost { crate::pill::WAITS } else { t.while_recording() }));
        }
        self.guess.clear();
        self.wire = if t.passes() || (t == Trouble::Refused && self.fails < 3) {
            // at once the first time, then every 1, 2, 4, 5, 5 ... seconds; every second while you wait for it
            let wait = match self.fails {
                _ if self.lost => 1000,
                1 if self.links > 0 => 0,
                1 if t == Trouble::Offline => 300,
                n => (500u64 << n.min(4)).min(5000),
            };
            Wire::Down(Instant::now() + Duration::from_millis(wait))
        } else {
            Wire::GaveUp
        };
    }

    /// One turn: connect, send what is new on the tape, read what came back.
    fn work(&mut self, tape: &mut Tape) {
        match &mut self.wire {
            Wire::Opening(rx) => match rx.try_recv() {
                Ok(Ok(ws)) => {
                    self.links += 1;
                    self.connect_ms.get_or_insert(self.t0.elapsed().as_millis());
                    if self.links > 1 || self.fails > 0 {
                        log(&format!("live link is up, going on from {:.1} s", self.sure as f32 / BYTES_PER_SECOND as f32));
                    }
                    (self.base, self.sent, self.fails) = (self.sure, self.sure, 0);
                    (self.full, self.closed, self.heard, self.alive) = (false, false, None, Instant::now());
                    self.lead = (self.links > 1).then_some(0);
                    self.wire = Wire::Up(Box::new(ws));
                    if self.over || !self.lost {
                        self.lost = false;
                        crate::pill::trouble(self.turn, None);
                    } // else the microphone comes first, see `listen`
                }
                Ok(Err(t)) => self.broke((t, "no connection".into())),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.broke((Trouble::Down, "no connection".into())),
            },
            Wire::Down(again) if Instant::now() >= *again => self.dial(),
            Wire::Up(_) => {
                if let Err(why) = self.send(tape).and_then(|_| self.read()) {
                    self.broke(why);
                }
            }
            _ => {}
        }
    }

    fn send(&mut self, tape: &mut Tape) -> Result<(), Broken> {
        let Wire::Up(ws) = &mut self.wire else { return Ok(()) };
        if pretend_offline() {
            return Ok(());
        }
        if self.cut.is_some_and(|s| self.sent as f32 >= s * BYTES_PER_SECOND as f32) {
            self.cut = None;
            return Err((Trouble::Offline, "cut for a test".into()));
        }
        if self.full {
            match ws.flush() {
                Ok(()) => self.full = false,
                Err(e) if would_block(&e) => return Ok(()),
                Err(e) => return Err((Trouble::Offline, format!("sending failed, {e}"))),
            }
        }
        if self.lead.is_none() {
            let Some(quiet) = on_the_beat(tape).or(self.over.then_some(0)) else { return Ok(()) };
            self.lead = Some(quiet);
            self.full = quiet > 0 && say(ws, Message::Binary(hush(quiet)))?;
        }
        // at most one second of sound per turn: after a break the tape catches up quickly without filling the memory
        let end = tape.len().min(self.sent + BYTES_PER_SECOND);
        while self.sent < end && !self.full {
            let piece = tape.read(self.sent, 3200.min(end - self.sent));
            if piece.is_empty() {
                return Err((Trouble::Refused, "the recording could not be read".into()));
            }
            self.sent += piece.len();
            self.full = say(ws, Message::Binary(piece))?;
        }
        Ok(())
    }

    fn read(&mut self) -> Result<(), Broken> {
        loop {
            let Wire::Up(ws) = &mut self.wire else { return Ok(()) };
            if pretend_offline() {
                break;
            }
            match ws.read() {
                Ok(Message::Text(t)) => {
                    self.alive = Instant::now();
                    self.hear(&t);
                }
                Ok(Message::Close(Some(c))) if !matches!(c.code, CloseCode::Normal | CloseCode::Status) => {
                    return Err((Trouble::Down, format!("closed, {} {}", c.code, c.reason)));
                }
                Ok(Message::Close(_)) | Err(tungstenite::Error::ConnectionClosed) => {
                    self.closed = true;
                    return Ok(());
                }
                Ok(_) => self.alive = Instant::now(),
                Err(e) if would_block(&e) => break,
                Err(e) => return Err((Trouble::Offline, format!("reading failed, {e}"))),
            }
        }
        let quiet = self.alive.elapsed();
        if quiet > DOUBT {
            let found = self.doubt.get_or_insert_with(look_around).load(Ordering::SeqCst);
            self.gone = found == 2 || (found == 0 && quiet > SILENT);
            if self.gone || quiet > SILENT {
                return Err((Trouble::Offline, "no answer".into()));
            }
        } else {
            self.doubt = None;
        }
        if quiet > Duration::from_secs(2) && self.pinged.elapsed() > Duration::from_secs(2) {
            self.pinged = Instant::now();
            if let Wire::Up(ws) = &mut self.wire {
                self.full |= say(ws, Message::Ping(Vec::new()))?;
            }
        }
        Ok(())
    }

    fn hear(&mut self, t: &str) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(t) else { return };
        match v["type"].as_str() {
            Some("Results") => {}
            Some("Metadata") => {
                self.heard = v["duration"].as_f64();
                return;
            }
            other => return log(&format!("deepgram sent {}", other.unwrap_or("something unknown").chars().take(40).collect::<String>())),
        }
        self.results += 1;
        let alt = &v["channel"]["alternatives"][0];
        let words = alt["transcript"].as_str().unwrap_or("");
        if !words.is_empty() {
            self.words_at = Instant::now();
            self.first_ms.get_or_insert(self.t0.elapsed().as_millis());
        }
        if v["is_final"].as_bool() == Some(true) {
            if !words.is_empty() {
                self.parts.push(part(alt));
            }
            self.guess.clear();
            let secs = v["start"].as_f64().unwrap_or(0.0) + v["duration"].as_f64().unwrap_or(0.0);
            self.sure = self.sure.max(self.at(secs).min(self.sent));
        } else {
            self.guess = words.to_string();
        }
        // the pill has room for about five words: it gets the last few, so a long dictation never slows it down
        let from = self.parts.len().saturating_sub(4);
        let line = format!("{} {}", join(&self.parts[from..], self.voice()).text, self.guess);
        let all: Vec<&str> = line.split_whitespace().collect();
        crate::pill::live(self.turn, &crate::polish::roman(&all[all.len().saturating_sub(16)..].join(" ")));
    }

    /// Whose words count. After a break Deepgram numbers the voices anew, so then everybody's do.
    fn voice(&self) -> Option<i64> {
        if self.only_me && self.links < 2 {
            main_voice(&self.parts)
        } else {
            None
        }
    }

    /// Asks for the last words, now.
    fn ask_to_finish(&mut self) {
        if let Wire::Up(ws) = &mut self.wire {
            for m in [r#"{"type":"Finalize"}"#, r#"{"type":"CloseStream"}"#] {
                match say(ws, Message::Text(m.into())) {
                    Ok(full) => self.full |= full,
                    Err(e) => return self.broke(e),
                }
            }
        }
    }

    /// How much of the tape Deepgram has heard to the end, its words final.
    fn confirmed(&self) -> usize {
        self.sure.max(self.heard.map_or(0, |secs| self.at(secs)))
    }

    /// Where on the tape a moment on Deepgram's clock is.
    fn at(&self, secs: f64) -> usize {
        self.base + ((secs * 16_000.0) as usize * 2).saturating_sub(self.lead.unwrap_or(0))
    }
}

/// Sends one message. True: the socket is full, the message waits in line and goes out with the next flush.
fn say(ws: &mut Ws, m: Message) -> Result<bool, Broken> {
    match ws.send(m) {
        Ok(()) => Ok(false),
        Err(e) if would_block(&e) => Ok(true),
        Err(e) => Err((Trouble::Offline, format!("sending failed, {e}"))),
    }
}

// ------------------------------------------------------------------ a dictation from start to end

/// What you want from a running dictation.
#[derive(Default)]
pub struct Ctl(AtomicU8);
pub const FINISH: u8 = 1;
pub const CANCEL: u8 = 2;

impl Ctl {
    pub fn set(&self, what: u8) {
        self.0.store(what, Ordering::SeqCst);
    }
    fn get(&self) -> u8 {
        self.0.load(Ordering::SeqCst)
    }
}

/// The recording stopped by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ended {
    /// unplugged, or it went silent for good
    MicLost,
    /// nobody has said a word for three minutes
    Quiet,
    /// an hour
    TooLong,
    /// the PC was locked or went to sleep
    Away,
}

pub struct Heard {
    pub tape: Tape,
    pub words: Words,
    /// Deepgram has confirmed every second of it
    pub complete: bool,
    pub connect_ms: Option<u128>,
    pub first_ms: Option<u128>,
}

/// You touch no key while you speak: the screen must not go dark and lock on you. (It ends with this thread.)
fn stay_awake(yes: bool) {
    let what = if yes { ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED } else { 0 };
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | what) };
}

/// Records and listens until you finish. `turn`: the pill's number for this recording. None: nothing to write (cancelled,
/// or a tap by mistake).
///
/// When the internet goes, it beeps and pauses, with the microphone off: what you have said until then is on the tape. When
/// it is back, the microphone comes on again and you go on, in the same recording.
pub fn listen(key: &str, mut tape: Tape, mut sound: Receiver<Vec<u8>>, ctl: &Ctl, turn: u64, t0: Instant, tell: impl Fn(Event)) -> Option<Heard> {
    let ended = |why| tell(Event::Ended(turn, why));
    stay_awake(true);
    let mut link = Link::new(key, tape.lang, turn, t0);
    let mut last_sound = Instant::now();
    let mut paused: Option<Instant> = None;
    // the microphone that was switched on after a pause, and when; the first one belongs to main.rs
    let mut mic: Option<Mic> = None;
    let mut back: Option<Instant> = None;
    while ctl.get() == 0 {
        if let Some(since) = paused {
            if link.lost && !matches!(link.wire, Wire::Up(_)) {
                if since.elapsed() > PATIENCE {
                    ended(Ended::Quiet);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
                link.work(&mut tape);
                continue;
            }
            let (tx, rx) = channel();
            match Mic::resume(tx) {
                Ok(on) => (mic, sound) = (Some(on), rx),
                Err(why) => {
                    log(&format!("the microphone did not come on again: {why:?}"));
                    ended(Ended::MicLost);
                    break;
                }
            }
            log(&format!("the internet is back after {:.1} s, going on", since.elapsed().as_secs_f32()));
            stay_awake(true);
            (link.lost, paused, last_sound, link.words_at) = (false, None, Instant::now(), Instant::now());
            if let Wire::Up(_) = link.wire {
                crate::pill::trouble(turn, Some(crate::pill::BACK));
                back = Some(Instant::now());
            }
        }
        match sound.recv_timeout(Duration::from_millis(20)) {
            Ok(piece) => {
                tape.push(&piece);
                while let Ok(more) = sound.try_recv() {
                    tape.push(&more);
                }
                last_sound = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) if last_sound.elapsed() < Duration::from_secs(5) => {}
            Err(_) => {
                if ctl.get() == 0 {
                    ended(Ended::MicLost);
                }
                break;
            }
        }
        link.work(&mut tape);
        if link.lost {
            while let Ok(piece) = sound.try_recv() {
                tape.push(&piece); // up to the beep everything counts
            }
            tell(Event::Paused(turn));
            if mic.take().is_some() {
                crate::audio::LEVEL.store(0, Ordering::Relaxed);
            }
            crate::util::sound("error");
            stay_awake(false);
            (paused, back) = (Some(Instant::now()), None);
            continue;
        }
        if back.is_some_and(|t| t.elapsed() > Duration::from_millis(1200)) {
            back = None;
            if let Wire::Up(_) = link.wire {
                crate::pill::trouble(turn, None);
            }
        }
        if !matches!(link.wire, Wire::Up(_)) && crate::audio::LEVEL.load(Ordering::Relaxed) > 1500 {
            link.words_at = Instant::now(); // no link to tell words from noise: any sound counts as you talking
        }
        if link.words_at.elapsed() > Duration::from_secs(180) {
            ended(Ended::Quiet);
            break;
        }
        if tape.seconds() > 3600.0 {
            ended(Ended::TooLong);
            break;
        }
    }
    if mic.take().is_some() {
        crate::audio::LEVEL.store(0, Ordering::Relaxed);
    }
    if ctl.get() == CANCEL {
        cancelled(tape, &link);
        return None;
    }
    // the microphone is closing: the last bit it heard still counts
    let until = Instant::now() + Duration::from_millis(400);
    while let Ok(piece) = sound.recv_timeout(until.saturating_duration_since(Instant::now())) {
        tape.push(&piece);
    }
    if tape.seconds() < 0.5 {
        tape.discard(); // a tap by mistake
        return None;
    }
    link.over = true;
    if let (true, Wire::Up(_)) = (link.lost, &link.wire) {
        link.lost = false; // it came back in the moment you stopped
        crate::pill::trouble(turn, None);
    }
    let left = (tape.len() - link.sent.min(tape.len())) / BYTES_PER_SECOND;
    let until = Instant::now() + Duration::from_millis(6000 + left as u64 * 50);
    let mut asked = false;
    while Instant::now() < until && !matches!(link.wire, Wire::Down(_) | Wire::GaveUp) {
        link.work(&mut tape);
        if !asked && matches!(link.wire, Wire::Up(_)) && link.sent == tape.len() && !link.full {
            asked = true;
            link.ask_to_finish();
        }
        if asked && (link.confirmed() + TAIL >= tape.len() || link.closed) {
            break;
        }
        std::thread::sleep(Duration::from_millis(4));
    }
    if let Wire::Up(ws) = &mut link.wire {
        let _ = ws.close(None);
    }
    let words = join(&link.parts, link.voice());
    log(&format!(
        "session: {:.1} s of sound, {:.1} s confirmed, {} results, {} link(s){}",
        tape.seconds(),
        link.confirmed() as f32 / BYTES_PER_SECOND as f32,
        link.results,
        link.links,
        if words.others.is_empty() { String::new() } else { format!(", {} words of another voice left out", words.others.split_whitespace().count()) }
    ));
    Some(Heard { complete: link.confirmed() + TAIL >= tape.len(), tape, words, connect_ms: link.connect_ms, first_ms: link.first_ms })
}

/// Esc, or the keys turned out to be another program's shortcut. Both happen by mistake too (Esc also stops other
/// programs), so what was heard stays in History, and a longer recording made without internet is kept.
fn cancelled(tape: Tape, link: &Link) {
    let said = crate::polish::roman(format!("{} {}", join(&link.parts, None).text, link.guess).trim());
    if said.split_whitespace().count() >= 3 {
        log("cancelled, the words are in History");
        crate::history::remember(&said, "", "cancelled");
        tape.discard();
        crate::pill::report(crate::messages::cancelled(said));
    } else if link.links == 0 && tape.seconds() > 5.0 && tape.peak > 1500 {
        log("cancelled without internet");
        tape.keep(); // it goes out later, and then the pill offers its words
    } else {
        log("cancelled");
        tape.discard();
    }
}

/// A whole recording in one go: when the live link did not hear all of it, and for recordings kept from before. If one
/// place cannot take it, the other one is asked.
pub fn transcribe(key: &str, tape: &mut Tape) -> Result<Words, Trouble> {
    let mut why = Trouble::Offline;
    for host in [place(0), place(1)] {
        match whole(host, key, tape) {
            Err(t) => why = if why == Trouble::Offline { t } else { why },
            words => return words,
        }
    }
    Err(why)
}

/// The secure line of `whole`. A server that says nothing while it is being set up is given up after eight seconds; the
/// long patience is only for a recording that is on its way.
struct Quick(Arc<rustls::ClientConfig>);

impl ureq::TlsConnector for Quick {
    fn connect(&self, name: &str, line: Box<dyn ureq::ReadWrite>) -> Result<Box<dyn ureq::ReadWrite>, ureq::Error> {
        let patience = line.socket().and_then(|s| s.read_timeout().ok()).flatten();
        if let Some(s) = line.socket() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(8)));
        }
        let line = self.0.connect(name, line)?;
        if let Some(s) = line.socket() {
            let _ = s.set_read_timeout(patience);
        }
        Ok(line)
    }
}

fn whole(host: &str, key: &str, tape: &mut Tape) -> Result<Words, Trouble> {
    if pretend_offline() {
        return Err(Trouble::Offline);
    }
    let (lang, secs) = (tape.lang, tape.seconds() as u64);
    let (size, body) = tape.wav().map_err(|_| Trouble::Refused)?;
    // no limit on the whole: an hour of sound over a slow line takes what it takes, only a standstill ends it
    let web = ureq::AgentBuilder::new()
        .tls_connector(Arc::new(Quick(tls())))
        .timeout_connect(Duration::from_secs(8))
        .timeout_write(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(30 + secs / 10))
        .build();
    let sent = web
        .post(&format!("https://{host}/v1/listen?{}", options(lang)))
        .set("Authorization", &format!("Token {key}"))
        .set("Content-Type", "audio/wav")
        .set("Content-Length", &size.to_string())
        .send(body);
    match sent {
        Ok(r) => {
            let v: serde_json::Value = r.into_string().ok().and_then(|s| serde_json::from_str(&s).ok()).ok_or(Trouble::Down)?;
            let parts = [part(&v["results"]["channels"][0]["alternatives"][0])];
            Ok(join(&parts, if my_voice_only() { main_voice(&parts) } else { None }))
        }
        Err(ureq::Error::Status(code, _)) => {
            log(&format!("deepgram would not take the recording: {code}"));
            Err(Trouble::of(code))
        }
        Err(ureq::Error::Transport(e)) => {
            log(&format!("the recording could not be sent: {:?}", e.kind())); // never the address: it holds your Dictionary words
            Err(if matches!(e.kind(), ureq::ErrorKind::Dns | ureq::ErrorKind::ConnectionFailed) { Trouble::Offline } else { Trouble::Down })
        }
    }
}

/// Runs for the life of the app, so that a press never waits. While someone uses the PC, it knows which of Deepgram's places
/// is nearer and has its address at hand. For 20 minutes after a dictation it also keeps a line to it ready. (Not in
/// America, where a silent line is cut after ten seconds: who is sent there is close and has a new one in no time.)
pub fn keep_warm() {
    *lock(&USED) = Some(Instant::now());
    std::thread::spawn(|| {
        let mut checked: Option<Instant> = None;
        loop {
            let mut pause = 10;
            if crate::util::idle_secs() < 600 {
                if checked.is_none_or(|t| t.elapsed() > Duration::from_secs(1800)) {
                    checked = find_near().then(Instant::now);
                }
                let host = place(0);
                let dictating = lock(&USED).is_some_and(|t| t.elapsed() < Duration::from_secs(1200));
                let old = lock(&READY).as_ref().is_none_or(|r| r.since.elapsed() + Duration::from_secs(12) > KEEPS);
                if host == PLACES[1] && dictating && old {
                    match secure(host) {
                        Ok(line) => *lock(&READY) = Some(Ready { line, host, since: Instant::now() }),
                        Err(_) => pause = 60,
                    }
                } else {
                    let _ = (host, 443).to_socket_addrs();
                }
            }
            std::thread::sleep(Duration::from_secs(pause));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// More words than Deepgram takes would stop every dictation. (It once did, with fifty long names.)
    #[test]
    fn the_dictionary_never_stops_a_dictation() {
        let many = |n: usize, w: &str| vec![w.to_string(); n];
        assert_eq!((heard(&[]), heard(&many(3, "Shimla")), heard(&many(400, "Git"))), (0, 3, 50));
        assert_eq!((heard(&many(50, &"x".repeat(60))), heard(&many(50, &"\u{0928}".repeat(60)))), (7, 2));
        assert_eq!(keyterms(&["Shimla Hills".into(), "C++".into()]), "&keyterm=Shimla%20Hills&keyterm=C%2B%2B");
        assert_eq!(keyterms(&many(400, &"y".repeat(45))).matches("&keyterm=").count(), 10);
    }

    /// One broken link is nobody's business, the next try comes at once. Only when that finds no internet does the
    /// recording pause, and it stays paused until a link is up, or it is clear that the internet is not the trouble.
    #[test]
    fn it_pauses_only_when_the_internet_is_really_gone() {
        let link = || Link::new("", "en", 0, Instant::now());
        let no = |t: Trouble| (t, "for a test".to_string());
        let mut l = link();
        l.links = 1;
        l.broke(no(Trouble::Offline));
        assert!(!l.lost && matches!(l.wire, Wire::Down(at) if at <= Instant::now()));
        l.broke(no(Trouble::Offline));
        assert!(l.lost);
        l.broke(no(Trouble::Down)); // a hotel's network answers for everybody until you have signed in
        assert!(l.lost && matches!(l.wire, Wire::Down(at) if at <= Instant::now() + Duration::from_secs(1)));
        l.broke(no(Trouble::Key));
        assert!(!l.lost && matches!(l.wire, Wire::GaveUp));
        let mut l = link();
        l.gone = true; // Deepgram silent, and nothing else to be reached
        l.broke(no(Trouble::Offline));
        assert!(l.lost && !l.gone);
        let mut l = link();
        for _ in 0..3 {
            l.broke(no(Trouble::Down)); // Deepgram's own trouble: you go on speaking
        }
        assert!(!l.lost);
    }

    fn said(words: &[(&str, i64)]) -> Vec<Part> {
        vec![Part { text: words.iter().map(|w| w.0).collect::<Vec<_>>().join(" "), words: words.iter().map(|(w, s)| (w.to_string(), *s)).collect() }]
    }

    #[test]
    fn another_voice_is_left_out_only_when_yours_clearly_leads() {
        let me: Vec<(&str, i64)> = "please send the report to the client by noon today".split(' ').map(|w| (w, 1)).collect();
        let mut two = me.clone();
        two.extend([("tea", 0), ("anyone", 0)]);
        let p = said(&two);
        let w = join(&p, main_voice(&p));
        assert_eq!((w.text.as_str(), w.others.as_str()), ("please send the report to the client by noon today", "tea anyone"));
        // two people talking about as much: both stay
        two.extend([("yes", 0), ("two", 0), ("cups", 0), ("please", 0)]);
        assert_eq!(main_voice(&said(&two)), None);
        // one voice, or a few words only: nothing is touched
        assert_eq!(main_voice(&said(&me)), None);
        assert_eq!(main_voice(&said(&[("ok", 0), ("fine", 1)])), None);
    }

    #[test]
    fn deepgrams_answers_mean_what_the_pill_says() {
        assert_eq!([401, 403, 402, 429, 400, 503].map(Trouble::of), [Trouble::Key, Trouble::Key, Trouble::Credit, Trouble::Limit, Trouble::Refused, Trouble::Down]);
        assert!(Trouble::Offline.passes() && !Trouble::Key.passes() && !Trouble::Credit.passes());
    }

    /// The sound goes out as soon as the voice is noticed; with the silence ahead of it, a second is full half a second in.
    #[test]
    fn the_first_word_meets_the_beat() {
        std::env::set_var("SONDAR_HOME", std::env::temp_dir().join(format!("beat{}", std::process::id())));
        let piece = |loud: i16| (0..320).flat_map(|i| (if i % 2 == 0 { loud } else { -loud }).to_le_bytes()).collect::<Vec<u8>>();
        let when = |quiet: usize, voice: i16| {
            let mut t = Tape::new("en", None);
            let r = (0..200).find_map(|i| {
                t.push(&piece(if i < quiet { 20 } else { voice }));
                on_the_beat(&t).map(|lead| (t.len() / 640 * 20, lead / 32))
            });
            t.discard();
            r.unwrap()
        };
        assert_eq!(when(10, 3000), (280, 300)); // voice after 0.2 s: the beat is wanted at 0.7 s, so 0.3 s of silence
        assert_eq!(when(40, 3000), (880, 700)); // after 0.8 s: at 1.3 s
        assert_eq!(when(200, 0), (1500, 500)); // nobody speaks: after a second and a half all the same
        assert_eq!(hush(9600).len(), 9600);
    }

    /// The bookkeeping of a broken link: the next one starts where the words were sure, nothing twice, nothing missing.
    #[test]
    fn a_new_link_goes_on_where_the_words_were_sure() {
        let mut l = Link::new("", "en", 0, Instant::now());
        l.sent = 10 * BYTES_PER_SECOND;
        let results = |start: f64, dur: f64, fin: bool, t: &str| {
            serde_json::json!({"type": "Results", "start": start, "duration": dur, "is_final": fin, "channel": {"alternatives": [{"transcript": t, "words": []}]}}).to_string()
        };
        l.lead = Some(BYTES_PER_SECOND / 4 * 2);
        let lead = 0.5; // on Deepgram's clock the silence comes first
        l.hear(&results(0.0, lead + 4.5, true, "first part"));
        l.hear(&results(lead + 4.5, 3.0, false, "second"));
        assert_eq!((l.confirmed(), l.guess.as_str()), (144_000, "second"));
        l.broke((Trouble::Offline, "test".into()));
        assert!(l.guess.is_empty() && matches!(l.wire, Wire::Down(_)));
        (l.base, l.links, l.lead) = (l.sure, 2, Some(0)); // and is back: no silence this time
        l.hear(&results(0.0, 5.5, true, "second part"));
        assert_eq!(l.confirmed(), 10 * BYTES_PER_SECOND);
        assert_eq!(join(&l.parts, l.voice()).text, "first part second part");
        // a refused key is not tried again and again
        l.broke((Trouble::Key, "test".into()));
        assert!(matches!(l.wire, Wire::GaveUp));
    }
}

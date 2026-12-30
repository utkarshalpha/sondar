//! What happens after you stop: the last words come in, they are cleaned up and put where you were typing. One dictation
//! after the other, in the order you spoke, on a thread of its own, so you can start the next one at once.
//! Recordings that could not be written then (no internet, a refused key) go out from here later.
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::deepgram::{self, Ended, Heard, Trouble};
use crate::pill::{self, Msg, State};
use crate::polish::{self, roman};
use crate::tape::{self, Tape};
use crate::util::{key, log, memory_mb};
use crate::{history, messages, paste, styles};

/// After this long you may be somewhere else: then nothing is pasted without you.
const LATE: Duration = Duration::from_secs(8);

/// Where the words go.
pub enum To {
    Window(paste::Target),
    /// it stopped by itself, nobody is waiting at a text box: the pill offers them
    Pill(Ended),
    /// for tests: a file instead of a text box
    File(PathBuf),
}

pub struct Job {
    pub heard: JoinHandle<Option<Heard>>,
    /// the style asked for, as styles.rs names it
    pub style: Option<String>,
    pub to: To,
    pub stopped: Instant,
}

static PENDING: AtomicUsize = AtomicUsize::new(0);

/// Dictations being written right now.
pub fn pending() -> usize {
    PENDING.load(Ordering::SeqCst)
}

pub struct Writer(Sender<Job>);

impl Writer {
    pub fn start() -> Writer {
        let (tx, rx) = channel::<Job>();
        thread::spawn(move || {
            for job in rx {
                let told = write(job);
                PENDING.fetch_sub(1, Ordering::SeqCst);
                match told {
                    Some(m) => pill::report(m),
                    None => pill::nothing_more(),
                }
            }
        });
        Writer(tx)
    }

    pub fn add(&self, job: Job) {
        PENDING.fetch_add(1, Ordering::SeqCst);
        pill::show(State::Writing { style: job.style.as_deref().map(styles::label) });
        let _ = self.0.send(job);
    }
}

/// Writes one dictation. Returns what to tell you.
fn write(job: Job) -> Option<Msg> {
    let mut h = job.heard.join().ok().flatten()?;
    h.tape.style = job.style.clone(); // it may have been asked for only at the end
    let secs = h.tape.seconds();
    if !h.complete || (h.words.text.is_empty() && secs > 1.5 && h.tape.peak > 1500) {
        let size = |w: &deepgram::Words| w.text.len() + w.others.len();
        log(&format!("the live words may be incomplete ({} letters for {secs:.0} s): the whole recording goes out", size(&h.words)));
        match whole(&mut h.tape, job.stopped) {
            Ok(w) if size(&w) >= size(&h.words) => h.words = w,
            Ok(_) => {}
            Err(_) if secs < 1.0 => {
                h.tape.discard();
                return None;
            }
            Err(_) if gave_up(job.stopped) => {
                let kept = h.tape.keep();
                wake(false);
                return (!kept).then(|| messages::not_sent(Trouble::Offline, false));
            }
            Err(why) => {
                // a part of it would look like all of it: nothing is pasted, the whole text comes later
                let kept = h.tape.keep();
                wake(false);
                crate::util::sound("error");
                return Some(messages::not_sent(why, kept));
            }
        }
    }
    let heard_in = job.stopped.elapsed().as_millis();
    if h.words.text.trim().is_empty() {
        log(&format!("nothing heard ({secs:.1} s, loudest {} of 32767)", h.tape.peak));
        if secs < 1.0 {
            h.tape.discard();
        } else {
            h.tape.done();
        }
        return match job.to {
            To::Pill(why) => messages::ended(why, String::new()),
            _ => None, // you said nothing, so there is nothing to say about it
        };
    }
    wake(true); // the internet is there: recordings that wait can go out

    let polishing = Instant::now();
    let w = polish::write(h.words.text.trim(), h.tape.lang, job.style.as_deref());
    let polish_ms = polishing.elapsed().as_millis();
    let others = !h.words.others.is_empty();
    let raw = if job.style.is_some() { roman(&h.words.text) } else { String::new() };
    let note = if others { format!("another voice left out: {}", roman(&h.words.others)) } else { String::new() };
    history::remember(&w.text, &raw, &note); // before anything else can go wrong

    let again = told_already(w.how, w.text.split_whitespace().count());
    let pasted = || Some(messages::pasted(w.how, job.style.as_deref().map(styles::label), again));
    let told = match &job.to {
        To::Window(_) if gave_up(job.stopped) => Some(messages::ready(w.text.clone())), // you did not want to wait for it
        To::Window(t) if job.stopped.elapsed() > LATE && !paste::still_there(*t) => Some(messages::ready(w.text.clone())),
        To::Window(t) => match paste::put(&w.text, *t) {
            paste::Put::Pasted => pasted(),
            paste::Put::Copied => Some(messages::on_clipboard()),
            paste::Put::Failed => Some(messages::copy_failed()),
        },
        To::Pill(why) => messages::ended(*why, w.text.clone()),
        To::File(p) => {
            let _ = std::fs::write(p, &w.text);
            pasted()
        }
    };
    history::add_usage(secs, w.text.split_whitespace().count());
    let ms = |m: Option<u128>| m.map(|m| m.to_string()).unwrap_or("-".into());
    log(&format!(
        "spoke {secs:.1}s | connect {} ms | first words {} ms | stop->final {heard_in} ms | polish {polish_ms} ms, {:?} | stop->pasted {} ms | {} chars | {} MB",
        ms(h.connect_ms),
        ms(h.first_ms),
        w.how,
        job.stopped.elapsed().as_millis(),
        w.text.chars().count(),
        memory_mb()
    ));
    h.tape.done();
    told
}

/// The whole recording in one go. Without internet it waits, with the pill open, and goes on by itself as soon as the
/// internet is back. Only Esc or the pill's X ends that.
fn whole(tape: &mut Tape, stopped: Instant) -> Result<deepgram::Words, Trouble> {
    let told = pill::offline(); // it was gone while you spoke: there was a beep, and the pill has said so
    let (mut offline, mut first) = (told, true);
    loop {
        if offline && tape.seconds() >= 1.0 {
            wait_for_internet(stopped, std::mem::take(&mut first), told)?;
        }
        match deepgram::transcribe(&key("deepgram"), tape) {
            // cut off half way it looks like a server that does not answer
            Err(why) if tape.seconds() >= 1.0 && (why == Trouble::Offline || (why == Trouble::Down && !deepgram::reachable())) => offline = true,
            done => return done,
        }
    }
}

/// Err: you have closed the pill.
fn wait_for_internet(stopped: Instant, first: bool, told: bool) -> Result<(), Trouble> {
    pill::waiting(true);
    if first {
        log("no internet: the pill stays open and waits for it");
        if !told {
            crate::util::sound("error");
        }
    } else {
        thread::sleep(Duration::from_secs(1)); // it came and went
    }
    let since = Instant::now();
    let left = loop {
        if gave_up(stopped) {
            break true;
        }
        if deepgram::reachable() {
            break false;
        }
        thread::sleep(Duration::from_secs(if since.elapsed().as_secs() < 60 { 1 } else { 4 }));
    };
    pill::waiting(false);
    log(&format!("{} after {:.0} s", if left { "the pill was closed" } else { "the internet is back" }, since.elapsed().as_secs_f32()));
    if left { Err(Trouble::Offline) } else { Ok(()) }
}

/// When you closed the pill while it waited: that goes for everything you had said until then.
static GAVE_UP: Mutex<Option<Instant>> = Mutex::new(None);

pub fn give_up() {
    *GAVE_UP.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
}

fn gave_up(stopped: Instant) -> bool {
    GAVE_UP.lock().unwrap_or_else(|e| e.into_inner()).is_some_and(|at| at >= stopped)
}

/// The clean-up can be out for the rest of the day, when its limit is used up: the pill gives the reason once, until it
/// has worked again. A word or two often do not go to it, so they prove nothing.
fn told_already(how: polish::How, words: usize) -> bool {
    static LAST: Mutex<Option<polish::Why>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = match how {
        polish::How::Failed(why) => Some(why),
        _ if words > 2 => None,
        _ => return false,
    };
    std::mem::replace(&mut *last, now) == now && now.is_some()
}

// ------------------------------------------------------------------ recordings kept from before

/// true: a dictation has just gone through, so the internet and the key are fine. false: a recording was kept.
static WAKE: Mutex<Option<Sender<bool>>> = Mutex::new(None);

fn wake(fine: bool) {
    if let Some(tx) = &*WAKE.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = tx.send(fine);
    }
}

fn keys_changed_at() -> Option<std::time::SystemTime> {
    std::fs::metadata(crate::util::home().join("keys.json")).and_then(|m| m.modified()).ok()
}

/// Runs for the life of the app, asleep while nothing waits. Otherwise it tries again after 20 s, then after twice as
/// long each time (15 min at most), and at once when a dictation goes through or a key is changed. Never while you speak.
pub fn send_saved_ones() {
    let (tx, rx) = channel();
    *WAKE.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    thread::spawn(move || {
        let mut wait = 10;
        loop {
            while tape::waiting().is_empty() {
                wait = 20;
                if rx.recv().is_err() {
                    return;
                }
            }
            let (until, keys) = (Instant::now() + Duration::from_secs(wait), keys_changed_at());
            while Instant::now() < until && keys_changed_at() == keys {
                if rx.recv_timeout(Duration::from_secs(5)) == Ok(true) {
                    break;
                }
            }
            wait = match send_saved() {
                Err(why) if !why.passes() => 900, // key or credit: a new key wakes it up
                Ok(()) if busy() => 20,
                _ => (wait * 2).min(900),
            };
        }
    });
}

fn busy() -> bool {
    crate::hook::recording() || pending() > 0
}

/// Every recording that waits, oldest first. Stops at the first one that cannot go out now.
pub fn send_saved() -> Result<(), Trouble> {
    for path in tape::waiting() {
        let k = key("deepgram");
        if busy() || k.is_empty() {
            return Ok(());
        }
        let Some(mut t) = Tape::open(&path) else { continue };
        if t.seconds() < 1.0 {
            t.discard();
            continue;
        }
        match deepgram::transcribe(&k, &mut t) {
            Ok(heard) if heard.text.trim().is_empty() => {
                log("a saved recording has no words in it: moved to \"set aside\"");
                t.set_aside();
            }
            Ok(heard) => {
                let w = polish::write(heard.text.trim(), t.lang, t.style.as_deref());
                let raw = if t.style.is_some() { roman(&heard.text) } else { String::new() };
                history::remember(&w.text, &raw, "from a saved recording");
                history::add_usage(t.seconds(), w.text.split_whitespace().count());
                log(&format!("a saved recording of {:.0} s is written", t.seconds()));
                t.discard();
                pill::report(messages::saved_recording_ready(w.text));
            }
            Err(Trouble::Refused) => t.set_aside(),
            Err(why) => return Err(why),
        }
    }
    Ok(())
}

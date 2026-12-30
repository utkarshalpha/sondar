//! The recording of one dictation. It is written to disk while you speak: nothing is lost if Sondar or the PC goes down,
//! and an hour of talking costs no memory.
//!
//! `unsent recordings\<when> <language> <style>.part` while it is in use. When its words are pasted it becomes
//! `last recording.wav`. When they could not be fetched it is kept there as `.wav`, and goes out again by itself.
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::util::{home, log};

/// 16 kHz, one channel, 16 bit
pub const BYTES_PER_SECOND: usize = 32_000;
const HEAD: usize = 44;

pub struct Tape {
    file: Option<File>,
    path: PathBuf,
    /// "2026-12-30 04.22.10.123"
    when: String,
    /// used only when the disk will not take it
    memory: Vec<u8>,
    len: usize,
    /// the loudest sample, 0 to 32767: tells a silent microphone from speech that was not understood
    pub peak: u16,
    /// where the voice began, once there is one
    pub voice: Option<usize>,
    /// the quietest piece so far, and for how many bytes it has been a lot louder than that
    quiet: u16,
    louder: usize,
    /// what was spoken (Deepgram's language code) and the style asked for: the recording may go out hours later
    pub lang: &'static str,
    pub style: Option<String>,
}

pub fn unsent() -> PathBuf {
    home().join("unsent recordings")
}

/// The first 44 bytes of a WAV file with this much sound.
fn head(len: usize) -> [u8; HEAD] {
    let mut h = *b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\0\0\0\0";
    h[4..8].copy_from_slice(&(len as u32 + 36).to_le_bytes());
    h[40..44].copy_from_slice(&(len as u32).to_le_bytes());
    h
}

/// A style of your own can be called anything; a file cannot.
fn safe(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn unsafe_(s: &str) -> Option<String> {
    let (mut out, mut b) = (Vec::new(), s.bytes());
    while let Some(c) = b.next() {
        out.push(if c == b'%' { u8::from_str_radix(std::str::from_utf8(&[b.next()?, b.next()?]).ok()?, 16).ok()? } else { c });
    }
    String::from_utf8(out).ok()
}

fn now() -> String {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    format!("{}-{:02}-{:02} {:02}.{:02}.{:02}.{:03}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds)
}

fn name(when: &str, lang: &str, style: &Option<String>, kind: &str) -> String {
    format!("{when} {lang} {}.{kind}", safe(style.as_deref().unwrap_or("clean")))
}

impl Tape {
    pub fn new(lang: &'static str, style: Option<String>) -> Tape {
        let _ = fs::create_dir_all(unsent());
        loop {
            let when = now();
            let path = unsent().join(name(&when, lang, &style, "part"));
            let file = File::options().read(true).write(true).create_new(true).open(&path).and_then(|mut f| f.write_all(&head(0)).map(|_| f));
            match &file {
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    std::thread::sleep(std::time::Duration::from_millis(1)); // two in the same moment: the next one
                    continue;
                }
                Err(e) => log(&format!("the disk would not take the recording ({e}): keeping it in memory")),
                Ok(_) => {}
            }
            return Tape { file: file.ok(), path, when, memory: Vec::new(), len: 0, peak: 0, voice: None, quiet: u16::MAX, louder: 0, lang, style };
        }
    }

    /// A recording kept from before. The language and style are in its name; one without them (from an older Sondar) is
    /// treated like something you say now.
    pub fn open(path: &Path) -> Option<Tape> {
        let name = path.file_stem()?.to_str()?.to_string();
        let when = name.split(' ').take(2).collect::<Vec<_>>().join(" ");
        let mut parts = name.split(' ').skip(2);
        let lang = parts.next().and_then(|l| ["hi", "en"].into_iter().find(|x| *x == l));
        let style = parts.next().and_then(unsafe_).filter(|s| s != "clean");
        let mut file = File::options().read(true).write(true).open(path).ok()?;
        let len = (file.metadata().ok()?.len() as usize).checked_sub(HEAD)? & !1;
        let (mut peak, mut buf) = (0, vec![0u8; 65536]);
        file.seek(SeekFrom::Start(HEAD as u64)).ok()?;
        while let Ok(n @ 1..) = file.read(&mut buf) {
            peak = peak.max(loudest(&buf[..n & !1]));
        }
        Some(Tape { file: Some(file), path: path.to_path_buf(), when, memory: Vec::new(), len, peak, voice: None, quiet: u16::MAX, louder: 0, lang: lang.unwrap_or_else(crate::lang), style })
    }

    pub fn push(&mut self, sound: &[u8]) {
        let loud = loudest(sound);
        self.peak = self.peak.max(loud);
        if self.voice.is_none() {
            self.listen_for_voice(loud, sound.len());
        }
        if let Some(f) = &mut self.file {
            if f.seek(SeekFrom::Start((HEAD + self.len) as u64)).and_then(|_| f.write_all(sound)).is_err() {
                // the disk is full: go on in memory with everything so far
                log("the disk is full: keeping the recording in memory");
                self.memory = self.read(0, self.len);
                self.file = None;
            }
        }
        if self.file.is_none() {
            self.memory.extend_from_slice(sound);
        }
        self.len += sound.len();
    }

    /// A voice: 80 ms at three times the quietest moment so far. The click of a key is shorter, a fan is always there.
    fn listen_for_voice(&mut self, loud: u16, bytes: usize) {
        self.louder = if loud > self.quiet.min(loud).saturating_mul(3).max(120) { self.louder + bytes } else { self.louder.saturating_sub(bytes) };
        self.quiet = self.quiet.min(loud);
        if self.louder >= 4 * 640 {
            self.voice = Some((self.len + bytes).saturating_sub(self.louder));
        }
    }

    /// Up to `max` bytes of sound from `from` on.
    pub fn read(&mut self, from: usize, max: usize) -> Vec<u8> {
        let n = max.min(self.len.saturating_sub(from));
        match &mut self.file {
            Some(f) => {
                let mut b = vec![0; n];
                match f.seek(SeekFrom::Start((HEAD + from) as u64)).and_then(|_| f.read_exact(&mut b)) {
                    Ok(()) => b,
                    Err(_) => Vec::new(),
                }
            }
            None => self.memory[from..from + n].to_vec(),
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn seconds(&self) -> f32 {
        self.len as f32 / BYTES_PER_SECOND as f32
    }

    /// The whole recording as a WAV file: its size, and something to read it from piece by piece.
    pub fn wav(&mut self) -> std::io::Result<(usize, Box<dyn Read + Send + '_>)> {
        let h = Cursor::new(head(self.len));
        let sound: Box<dyn Read + Send + '_> = match &mut self.file {
            Some(f) => {
                f.seek(SeekFrom::Start(HEAD as u64))?;
                Box::new(f.take(self.len as u64))
            }
            None => Box::new(Cursor::new(&self.memory)),
        };
        Ok((HEAD + self.len, Box::new(h.chain(sound))))
    }

    /// Closes the file as a proper WAV and gives it another name.
    fn finish_as(&mut self, to: &Path) -> bool {
        match self.file.take() {
            Some(mut f) => {
                let _ = f.seek(SeekFrom::Start(0)).and_then(|_| f.write_all(&head(self.len)));
                drop(f);
                fs::rename(&self.path, to).is_ok()
            }
            None => {
                let mut b = head(self.len).to_vec();
                b.extend_from_slice(&self.memory);
                let ok = fs::write(to, b).is_ok();
                let _ = fs::remove_file(&self.path);
                ok
            }
        }
    }

    /// Its words are out: it stays as `last recording.wav` until the next one. Where a player holds that file, this one
    /// goes: left behind, it would be found at the next start and written a second time.
    pub fn done(mut self) {
        if !self.finish_as(&home().join("last recording.wav")) {
            let _ = fs::remove_file(&self.path);
        }
    }

    /// Its words could not be fetched: it waits here and goes out by itself later. False if it could not be saved.
    pub fn keep(mut self) -> bool {
        let to = unsent().join(name(&self.when, self.lang, &self.style, "wav"));
        let ok = self.finish_as(&to);
        log(&format!("a recording of {:.0} s {}", self.seconds(), if ok { "is kept and goes out later" } else { "COULD NOT BE KEPT" }));
        ok
    }

    /// No words in it, or Deepgram will not take it: moved aside, where it stays for 30 days.
    pub fn set_aside(mut self) {
        let dir = unsent().join("set aside");
        let _ = fs::create_dir_all(&dir);
        self.finish_as(&dir.join(name(&self.when, self.lang, &self.style, "wav")));
    }

    /// A tap by mistake.
    pub fn discard(mut self) {
        self.file = None;
        let _ = fs::remove_file(&self.path);
    }
}

fn loudest(sound: &[u8]) -> u16 {
    sound.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]).unsigned_abs()).max().unwrap_or(0)
}

/// At the start: recordings still marked as in use are from a Sondar that was closed in the middle. They wait like the
/// others. What was set aside more than 30 days ago goes.
pub fn recover() {
    for f in fs::read_dir(unsent().join("set aside")).into_iter().flatten().flatten() {
        let old = f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age.as_secs() > 30 * 24 * 3600);
        if old && f.path().extension().is_some_and(|x| x == "wav") {
            let _ = fs::remove_file(f.path());
        }
    }
    let Ok(dir) = fs::read_dir(unsent()) else { return };
    for p in dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "part")) {
        match Tape::open(&p) {
            Some(t) if t.seconds() >= 1.0 => {
                log(&format!("found a recording of {:.0} s that was not finished", t.seconds()));
                t.keep();
            }
            Some(t) => t.discard(),
            None => {}
        }
    }
}

/// Recordings waiting to go out, oldest first.
pub fn waiting() -> Vec<PathBuf> {
    let Ok(dir) = fs::read_dir(unsent()) else { return Vec::new() };
    let mut v: Vec<PathBuf> = dir.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "wav")).collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_recording_survives_everything() {
        let dir = std::env::temp_dir().join(format!("tape{}", std::process::id()));
        std::env::set_var("SONDAR_HOME", &dir);
        let sound: Vec<u8> = (0..40_000i32).flat_map(|i| ((i % 3000) as i16).to_le_bytes()).collect();

        let mut t = Tape::new("hi", Some("u:My style / no. 1".into()));
        sound.chunks(640).for_each(|c| t.push(c));
        assert_eq!((t.len(), t.peak), (sound.len(), 2999));
        assert_eq!(t.read(64_000, 3200), sound[64_000..67_200]);
        assert_eq!(t.read(sound.len() - 10, 3200).len(), 10);
        let mut whole = Vec::new();
        let (n, mut r) = t.wav().unwrap();
        r.read_to_end(&mut whole).unwrap();
        drop(r);
        assert_eq!((n, &whole[44..]), (whole.len(), &sound[..]));
        t.push(&sound[..640]); // still at the end after reading
        assert_eq!(t.read(sound.len(), 640), sound[..640]);

        drop(t); // Sondar was closed in the middle
        recover();
        let w = waiting();
        assert_eq!(w.len(), 1);
        let mut t = Tape::open(&w[0]).unwrap();
        assert_eq!((t.lang, t.style.as_deref(), t.len(), t.peak), ("hi", Some("u:My style / no. 1"), sound.len() + 640, 2999));
        assert_eq!(t.read(0, 640), sound[..640]);
        t.style = Some("formal".into()); // asked for only at the end: a kept recording knows it
        assert!(t.keep());
        let w = waiting();
        assert!(w.len() == 1 && w[0].to_str().unwrap().ends_with(" hi formal.wav"));
        let t = Tape::open(&w[0]).unwrap();
        assert_eq!((t.style.as_deref(), t.len()), (Some("formal"), sound.len() + 640));
        t.done();
        let last = fs::read(dir.join("last recording.wav")).unwrap();
        assert_eq!(last[..44], head(sound.len() + 640));
        assert!(waiting().is_empty());

        // the last recording is open in a player: the next one is still over once its words are out
        let player = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("last recording.wav")).unwrap();
        let mut t = Tape::new("en", None);
        t.push(&sound);
        t.done();
        recover();
        assert!(waiting().is_empty());
        drop(player);

        // two in the same moment never overwrite each other
        let (mut a, mut b) = (Tape::new("en", None), Tape::new("en", None));
        a.push(&sound[..64_000]);
        b.push(&sound[..32_000]);
        assert!(a.keep() && b.keep());
        assert_eq!(waiting().len(), 2);
        std::env::remove_var("SONDAR_HOME");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn header_is_a_real_wav() {
        let h = head(100);
        assert_eq!(&h[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 16_000);
        assert_eq!(u32::from_le_bytes(h[28..32].try_into().unwrap()), 32_000);
        assert_eq!((h[20], h[22], h[32], h[34]), (1, 1, 2, 16));
    }
}

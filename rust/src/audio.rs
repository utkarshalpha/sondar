//! Microphone: whatever the device gives, out comes 16 kHz mono 16-bit, in 20 ms pieces.
//! When the microphone goes away (unplugged, switched off), its thread ends and the channel closes: that is the signal.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

/// The loudest sample of the latest 20 ms, 0 to 32767: the pill's bars.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);

/// Why there is no sound.
#[derive(Debug, PartialEq)]
pub enum NoMic {
    Missing,
    /// switched off for apps in Windows Settings > Privacy
    Blocked,
    /// another program has it for itself alone
    Busy,
    Other(String),
}

fn why(e: String) -> NoMic {
    // Windows' own error numbers, as cpal prints them
    let has = |a: &str, b: &str| e.contains(a) || e.contains(b);
    if has("0x80070005", "-2147024891") {
        NoMic::Blocked
    } else if has("0x8889000A", "-2004287478") {
        NoMic::Busy
    } else {
        NoMic::Other(e)
    }
}

/// Turns the device's rate into 16 kHz. Sounds too high for 16 kHz are filtered out first: a plain pick of every third
/// sample folds them back into the voice as noise. A slower device (8 kHz headsets) is drawn between its samples.
struct To16k {
    step: f64,
    at: f64,
    taps: Vec<f32>,
    past: Vec<f32>,
}

impl To16k {
    fn new(rate: f64) -> To16k {
        const N: usize = 63;
        let taps = if rate > 16_000.0 {
            let fc = 7_400.0 / rate; // a little under half of 16 kHz
            let t: Vec<f64> = (0..N)
                .map(|i| {
                    let x = i as f64 - (N - 1) as f64 / 2.0;
                    let sinc = if x == 0.0 { 2.0 * fc } else { (std::f64::consts::TAU * fc * x).sin() / (std::f64::consts::PI * x) };
                    sinc * (0.5 - 0.5 * (std::f64::consts::TAU * (i as f64 + 0.5) / N as f64).cos())
                })
                .collect();
            let sum: f64 = t.iter().sum();
            t.iter().map(|x| (x / sum) as f32).collect()
        } else {
            vec![1.0]
        };
        To16k { step: rate / 16_000.0, at: 0.0, taps, past: Vec::new() }
    }

    fn feed(&mut self, sound: &mut dyn Iterator<Item = f32>, mut out: impl FnMut(f32)) {
        self.past.extend(sound);
        let n = self.taps.len();
        let near = |i: usize| self.past[i..i + n].iter().zip(&self.taps).map(|(a, b)| a * b).sum::<f32>();
        while self.at as usize + n < self.past.len() {
            let (i, f) = (self.at as usize, self.at.fract() as f32);
            let a = near(i);
            out(if f < 1e-4 { a } else { a + (near(i + 1) - a) * f });
            self.at += self.step;
        }
        let used = (self.at as usize).min(self.past.len());
        self.past.drain(..used);
        self.at -= used as f64;
    }
}

/// The microphone, on until it is dropped.
pub struct Mic {
    _open: Box<dyn std::any::Any>,
}

impl Mic {
    pub fn start(tx: Sender<Vec<u8>>) -> Result<Mic, NoMic> {
        if let Some(clip) = clip::chosen() {
            return clip::play(clip, tx, 0);
        }
        Mic::open(tx)
    }

    /// On again after a pause, in the same recording.
    pub fn resume(tx: Sender<Vec<u8>>) -> Result<Mic, NoMic> {
        match clip::chosen() {
            Some(clip) => clip::play(clip, tx, clip::AT.load(Ordering::SeqCst)), // you go on where you had stopped
            None => Mic::open(tx),
        }
    }

    fn open(tx: Sender<Vec<u8>>) -> Result<Mic, NoMic> {
        let dev = cpal::default_host().default_input_device().ok_or(NoMic::Missing)?;
        let cfg = dev.default_input_config().map_err(|e| why(e.to_string()))?;
        crate::util::log(&format!("mic: {} Hz, {} ch, {:?}", cfg.sample_rate().0, cfg.channels(), cfg.sample_format()));
        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => open::<f32>(&dev, cfg, tx),
            cpal::SampleFormat::I16 => open::<i16>(&dev, cfg, tx),
            cpal::SampleFormat::I32 => open::<i32>(&dev, cfg, tx),
            f => return Err(NoMic::Other(format!("sound format {f:?}"))),
        }?;
        stream.play().map_err(|e| why(e.to_string()))?;
        Ok(Mic { _open: Box::new(stream) })
    }
}

/// Turns pieces of sound at the device's rate into 640-byte pieces for Deepgram, and keeps the pill's bars going.
fn sender(rate: f64, tx: Sender<Vec<u8>>) -> impl FnMut(&mut dyn Iterator<Item = f32>) {
    let mut to16k = To16k::new(rate);
    let mut out: Vec<u8> = Vec::with_capacity(640);
    let mut loud = 0u32;
    move |mono| {
        to16k.feed(mono, |s| {
            let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
            loud = loud.max(v.unsigned_abs() as u32);
            out.extend_from_slice(&v.to_le_bytes());
            if out.len() >= 640 {
                LEVEL.store(std::mem::take(&mut loud), Ordering::Relaxed);
                let _ = tx.send(std::mem::replace(&mut out, Vec::with_capacity(640)));
            }
        });
    }
}

fn open<T>(dev: &cpal::Device, cfg: cpal::SupportedStreamConfig, tx: Sender<Vec<u8>>) -> Result<cpal::Stream, NoMic>
where
    T: cpal::SizedSample,
    f32: cpal::FromSample<T>,
{
    let ch = cfg.channels() as usize;
    let mut send = sender(cfg.sample_rate().0 as f64, tx);
    dev.build_input_stream(
        &cfg.into(),
        move |d: &[T], _: &_| send(&mut d.chunks(ch).map(|f| f.iter().map(|&s| cpal::Sample::to_sample::<f32>(s)).sum::<f32>() / ch as f32)),
        |e| crate::util::log(&format!("mic error: {e}")),
        None,
    )
    .map_err(|e| why(e.to_string()))
}

/// For tests: a WAV file (16 bit) takes the microphone's place and plays at speaking speed, silence after it.
/// SONDAR_TEST_MIC=<file>, SONDAR_TEST_UNPLUG=<seconds>: the microphone is pulled out at that point.
pub mod clip {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    /// the clip has been spoken to its end
    pub static OVER: AtomicBool = AtomicBool::new(false);
    /// how much of it has been spoken, in hundredths of a second
    pub static AT: AtomicUsize = AtomicUsize::new(0);

    pub fn chosen() -> Option<String> {
        std::env::var("SONDAR_TEST_MIC").ok()
    }

    /// Its rate, and its sound in one channel.
    pub fn read(path: &str) -> Option<(f64, Vec<f32>)> {
        let b = std::fs::read(path).ok()?;
        let find = |tag: &[u8]| (12..b.len().saturating_sub(8)).find(|&i| &b[i..i + 4] == tag);
        let (f, d) = (find(b"fmt ")?, find(b"data")?);
        let ch = u16::from_le_bytes([b[f + 10], b[f + 11]]).max(1) as usize;
        let rate = u32::from_le_bytes(b[f + 12..f + 16].try_into().ok()?) as f64;
        let one = |fr: &[u8]| fr.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0).sum::<f32>() / ch as f32;
        Some((rate, b[d + 8..].chunks_exact(2 * ch).map(one).collect()))
    }

    struct Playing(Arc<AtomicBool>);
    impl Drop for Playing {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    pub fn play(path: String, tx: Sender<Vec<u8>>, from: usize) -> Result<Mic, NoMic> {
        let (rate, sound) = read(&path).ok_or(NoMic::Missing)?;
        let off = Arc::new(AtomicBool::new(false));
        let stop = off.clone();
        let unplug: f32 = std::env::var("SONDAR_TEST_UNPLUG").ok().and_then(|s| s.parse().ok()).unwrap_or(f32::MAX);
        OVER.store(false, Ordering::SeqCst);
        std::thread::spawn(move || {
            let mut send = sender(rate, tx);
            let (t0, step) = (Instant::now(), (rate / 100.0) as usize);
            for i in from.. {
                AT.store(i, Ordering::SeqCst);
                if stop.load(Ordering::SeqCst) || i as f32 / 100.0 >= unplug {
                    return;
                }
                if i * step >= sound.len() {
                    OVER.store(true, Ordering::SeqCst);
                }
                send(&mut (i * step..(i + 1) * step).map(|k| sound.get(k).copied().unwrap_or(0.0)));
                std::thread::sleep((t0 + Duration::from_millis(10 * ((i - from) as u64 + 1))).saturating_duration_since(Instant::now()));
            }
        });
        Ok(Mic { _open: Box::new(Playing(off)) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of a pure tone through the converter: what comes out.
    fn tone(rate: f64, hz: f64) -> Vec<f32> {
        let (mut c, mut v) = (To16k::new(rate), Vec::new());
        let all: Vec<f32> = (0..rate as usize).map(|i| (std::f64::consts::TAU * hz * i as f64 / rate).sin() as f32).collect();
        for piece in all.chunks(480) {
            c.feed(&mut piece.iter().copied(), |s| v.push(s));
        }
        v
    }

    #[test]
    fn every_device_comes_out_at_16_khz() {
        for rate in [8_000.0, 16_000.0, 44_100.0, 48_000.0, 96_000.0] {
            let v = tone(rate, 440.0);
            assert!((v.len() as i32 - 16_000).abs() < 40, "{rate}: {} samples", v.len());
            let turns = v.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count() as i32;
            assert!((turns - 880).abs() <= 4, "{rate}: {turns} turns, so the pitch is wrong");
            let loud = v[200..].iter().fold(0.0f32, |a, b| a.max(b.abs()));
            assert!((0.95..1.02).contains(&loud), "{rate}: loudness {loud}");
        }
    }

    #[test]
    fn sounds_too_high_do_not_fold_into_the_voice() {
        for rate in [44_100.0, 48_000.0] {
            let loud = tone(rate, 12_000.0)[200..].iter().fold(0.0f32, |a, b| a.max(b.abs()));
            assert!(loud < 0.02, "{rate}: {loud}");
        }
    }

    #[test]
    fn windows_reasons_are_told_apart() {
        assert_eq!(why("Access is denied. (0x80070005)".into()), NoMic::Blocked);
        assert_eq!(why("(0x8889000A)".into()), NoMic::Busy);
    }
}

//! Microphone: whatever the device gives, out comes 16 kHz mono 16-bit, in 20 ms chunks.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;

/// The loudest sample since the session began, 0..32767: tells a silent or wrong mic apart from bad speech.
pub static PEAK: AtomicU32 = AtomicU32::new(0);
/// The loudest sample of the latest 20 ms: the pill's level bars.
pub static LEVEL: AtomicU32 = AtomicU32::new(0);

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

pub struct Mic {
    _stream: cpal::Stream,
}

impl Mic {
    pub fn start(tx: Sender<Vec<u8>>) -> Result<Mic, String> {
        let host = cpal::default_host();
        let dev = host.default_input_device().ok_or("no microphone")?;
        let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
        PEAK.store(0, Ordering::Relaxed);
        crate::util::log(&format!("mic: {} ({} Hz, {} ch, {:?})", dev.name().unwrap_or_default(), cfg.sample_rate().0, cfg.channels(), cfg.sample_format()));
        let rate = cfg.sample_rate().0 as f64;
        let ch = cfg.channels() as usize;
        let step = rate / 16000.0;
        let mut pos = 0.0f64; // where the next 16 kHz sample falls, in device samples
        let mut out: Vec<u8> = Vec::with_capacity(640);
        let mut loud = 0u32;
        let mut push = move |mono: &mut dyn Iterator<Item = f32>| {
            for s in mono {
                pos -= 1.0;
                if pos <= 0.0 {
                    pos += step;
                    let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
                    PEAK.fetch_max(v.unsigned_abs() as u32, Ordering::Relaxed);
                    loud = loud.max(v.unsigned_abs() as u32);
                    out.extend_from_slice(&v.to_le_bytes());
                    if out.len() >= 640 {
                        LEVEL.store(std::mem::take(&mut loud), Ordering::Relaxed);
                        let _ = tx.send(std::mem::replace(&mut out, Vec::with_capacity(640)));
                    }
                }
            }
        };
        let err = |e| crate::util::log(&format!("mic error: {e}"));
        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => dev.build_input_stream(
                &cfg.into(),
                move |d: &[f32], _: &_| push(&mut d.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32)),
                err,
                None,
            ),
            cpal::SampleFormat::I16 => dev.build_input_stream(
                &cfg.into(),
                move |d: &[i16], _: &_| {
                    push(&mut d.chunks(ch).map(|f| f.iter().map(|&x| x as f32 / 32768.0).sum::<f32>() / ch as f32))
                },
                err,
                None,
            ),
            f => return Err(format!("mic format {f:?} not handled")),
        }
        .map_err(|e| e.to_string())?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(Mic { _stream: stream })
    }
}

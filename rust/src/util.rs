use std::io::Write;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    // tests point SONDAR_HOME at a copy, so they never touch your real settings
    if let Ok(h) = std::env::var("SONDAR_HOME") {
        return PathBuf::from(h);
    }
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join(".sondar")
}

pub fn load_json(name: &str) -> serde_json::Value {
    std::fs::read_to_string(home().join(name))
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok()) // a BOM from Notepad is fine
        .unwrap_or(serde_json::Value::Null)
}

/// Your Dictionary words (settings.json "words"): names and terms Sondar must spell your way.
pub fn words() -> Vec<String> {
    load_json("settings.json")["words"].as_array().map(|a| a.iter().filter_map(|w| w.as_str()).map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()).unwrap_or_default()
}

/// Writes one setting into settings.json, keeping the rest.
pub fn save_setting(key: &str, v: serde_json::Value) {
    let mut s = load_json("settings.json");
    if !s.is_object() {
        s = serde_json::json!({});
    }
    s[key] = v;
    if let Ok(t) = serde_json::to_string_pretty(&s) {
        let _ = std::fs::write(home().join("settings.json"), t);
    }
}

// ---- Keys: locked with Windows DPAPI, so only this Windows account on this PC can read them.
// keys.json holds "dpapi:<hex>" values; a copied file is useless on another PC or account.

fn dpapi(data: &[u8], lock: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN};
    let entropy = b"Sondar keys v1";
    let mut inp = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut ent = CRYPT_INTEGER_BLOB { cbData: entropy.len() as u32, pbData: entropy.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if lock {
            CryptProtectData(&mut inp, std::ptr::null(), &mut ent, std::ptr::null_mut(), std::ptr::null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&mut inp, std::ptr::null_mut(), &mut ent, std::ptr::null_mut(), std::ptr::null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        windows_sys::Win32::Foundation::LocalFree(out.pbData as _);
    }
    Some(v)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 { return None; }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// A saved key in plain text, or "" if none. Old plain-text keys are locked the first time they are read.
pub fn key(name: &str) -> String {
    let v = load_json("keys.json");
    let Some(raw) = v[name].as_str() else { return String::new() };
    if let Some(h) = raw.strip_prefix("dpapi:") {
        return unhex(h).and_then(|b| dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default();
    }
    let plain = raw.trim().to_string();
    if !plain.is_empty() {
        set_key(name, &plain);
    }
    plain
}

/// Locks and saves one key, keeping the others. Returns false if it could not be saved safely.
pub fn set_key(name: &str, k: &str) -> bool {
    let Some(locked) = dpapi(k.as_bytes(), true) else { return false };
    let mut v = load_json("keys.json");
    if !v.is_object() {
        v = serde_json::json!({});
    }
    v[name] = serde_json::json!(format!("dpapi:{}", hex(&locked)));
    let _ = std::fs::create_dir_all(home());
    let path = home().join("keys.json");
    let tmp = home().join("keys.json.tmp");
    let Ok(t) = serde_json::to_string_pretty(&v) else { return false };
    std::fs::write(&tmp, t).is_ok() && std::fs::rename(&tmp, &path).is_ok()
}

/// A key must look like one: 20 to 200 letters, digits, '_', '-' or '.'. Stops pasted junk or hidden line breaks.
pub fn key_shape_ok(k: &str) -> bool {
    (20..=200).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

pub fn log(msg: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let path = home().join("native-log.txt");
    // never grows past about 1 MB: the older half goes
    if std::fs::metadata(&path).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        if let Ok(t) = std::fs::read_to_string(&path) {
            let cut = t.len() / 2;
            let cut = t[cut..].find('\n').map(|i| cut + i + 1).unwrap_or(cut);
            let _ = std::fs::write(&path, &t[cut..]);
        }
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = writeln!(f, "{now} {msg}");
    }
}

/// Private memory of this process, in MB (what Task Manager calls "memory").
/// Private memory of another process, in MB (0 if it cannot be read).
pub fn process_mb(pid: u32) -> u64 {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() { return 0; }
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let ok = GetProcessMemoryInfo(h, &mut c as *mut _ as *mut _, c.cb) != 0;
        CloseHandle(h);
        if ok { (c.PrivateUsage / (1024 * 1024)) as u64 } else { 0 }
    }
}

pub fn memory_mb() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) != 0 {
            (c.PrivateUsage / (1024 * 1024)) as u64
        } else {
            0
        }
    }
}

/// Sondar's own short sounds, made in code (no sound files to lose or swap):
/// start = two notes going up, stop = two notes going down, cancel = one soft low note, error = two low notes.
fn tone(notes: &[(f32, f32)], vol: f32, decay: f32, bright: f32) -> Vec<u8> {
    const RATE: u32 = 48_000;
    let len = notes.iter().map(|(_, at)| at + decay * 5.0).fold(0.0f32, f32::max);
    let n = (len * RATE as f32) as usize;
    let mut pcm = vec![0f32; n];
    for &(f, at) in notes {
        let s0 = (at * RATE as f32) as usize;
        for i in 0..n.saturating_sub(s0) {
            let t = i as f32 / RATE as f32;
            let env = (t / 0.003).min(1.0) * (-t / decay).exp(); // quick attack, short fade: a tap, not a chime
            let w = std::f32::consts::TAU * f * t;
            pcm[s0 + i] += env * (w.sin() + bright * (2.0 * w).sin());
        }
    }
    let data: Vec<u8> = pcm.iter().flat_map(|v| (((v * vol).clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    let mut w = Vec::with_capacity(44 + data.len());
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes());
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(&data);
    w
}

static SOUNDS: std::sync::OnceLock<[Vec<u8>; 4]> = std::sync::OnceLock::new();

/// Plays "stop", "cancel" or "error" without waiting for it. Starting is silent: the pill already shows it.
pub fn sound(name: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    let all = SOUNDS.get_or_init(|| [
        Vec::new(),
        tone(&[(587.3, 0.0)], 0.20, 0.028, 0.10),               // stop: one soft tap (D5)
        tone(&[(392.0, 0.0)], 0.16, 0.028, 0.10),               // cancel: the same tap, lower
        tone(&[(311.1, 0.0), (311.1, 0.11)], 0.22, 0.04, 0.15), // error: two low taps
    ]);
    let i = match name { "start" => return, "stop" => 1, "cancel" => 2, _ => 3 };
    unsafe { PlaySoundW(all[i].as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

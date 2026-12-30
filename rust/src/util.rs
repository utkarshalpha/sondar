use std::io::Write;
use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    // tests point SONDAR_HOME at a copy, so they never touch your real settings
    if let Ok(h) = std::env::var("SONDAR_HOME") {
        return PathBuf::from(h);
    }
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join(".sondar")
}

/// Reads a file of Sondar's. Another part of Sondar, or a backup, may be using it this very moment: then it waits and
/// reads again.
pub fn read(name: &str) -> std::io::Result<Vec<u8>> {
    let mut tries = 0;
    loop {
        match std::fs::read(home().join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 5 => std::thread::sleep(std::time::Duration::from_millis(20)),
            done => return done,
        }
        tries += 1;
    }
}

fn read_json(name: &str) -> std::io::Result<serde_json::Value> {
    let b = read(name)?;
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b); // a BOM from Notepad is fine
    serde_json::from_slice(b).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

pub fn load_json(name: &str) -> serde_json::Value {
    read_json(name).unwrap_or(serde_json::Value::Null)
}

/// The file is there, but what is in it makes no sense.
pub fn damaged(name: &str) -> bool {
    matches!(read_json(name), Err(e) if e.kind() == std::io::ErrorKind::InvalidData)
}

/// A damaged file gets another name and stays: "settings (damaged 2026-12-30 21.05).json".
pub fn put_aside(name: &str) {
    let (stem, end) = name.rsplit_once('.').unwrap_or((name, "txt"));
    let (y, m, d, h, mi) = crate::history::now();
    let aside = format!("{stem} (damaged {y}-{m:02}-{d:02} {h:02}.{mi:02}).{end}");
    if std::fs::rename(home().join(name), home().join(&aside)).is_ok() {
        log(&format!("{name} was damaged: it is now {aside}"));
    }
}

/// Writes a file so that it is always either the old one or the new one, whole: never half of it, even if the power goes.
pub fn write_safely(path: &Path, data: &[u8]) -> bool {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = PathBuf::from(format!("{}.{}.tmp", path.display(), std::process::id()));
    // on the disk before it takes the old one's place: else a power cut can leave an empty file under the right name
    if std::fs::File::create(&tmp).and_then(|mut f| f.write_all(data).and_then(|_| f.sync_all())).is_ok() {
        for _ in 0..20 {
            if std::fs::rename(&tmp, path).is_ok() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(15)); // someone is reading the old one
        }
    }
    let _ = std::fs::remove_file(&tmp);
    log(&format!("could not write {}", path.display()));
    false
}

/// Your Dictionary words (settings.json "words"): names and terms Sondar must spell your way.
pub fn words() -> Vec<String> {
    load_json("settings.json")["words"].as_array().map(|a| a.iter().filter_map(|w| w.as_str()).map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect()).unwrap_or_default()
}

/// Changes a JSON file of Sondar's, keeping the rest of it. One that cannot be read right now is never written over;
/// a damaged one is put aside and a fresh one started.
pub fn change_json(name: &str, change: impl FnOnce(&mut serde_json::Value)) -> bool {
    let path = home().join(name);
    let mut v = match read_json(name) {
        Ok(v) if v.is_object() => v,
        Err(e) if e.kind() != std::io::ErrorKind::NotFound && e.kind() != std::io::ErrorKind::InvalidData => {
            log(&format!("{name} is busy ({e}): not changed"));
            return false;
        }
        _ => {
            put_aside(name); // if there is one
            serde_json::json!({})
        }
    };
    change(&mut v);
    serde_json::to_string_pretty(&v).is_ok_and(|t| write_safely(&path, t.as_bytes()))
}

/// Writes one setting into settings.json.
pub fn save_setting(key: &str, v: serde_json::Value) -> bool {
    change_json("settings.json", |s| s[key] = v)
}

/// Seconds since the keyboard or the mouse was last used.
pub fn idle_secs() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        match GetLastInputInfo(&mut li) {
            0 => 0,
            _ => GetTickCount().wrapping_sub(li.dwTime) as u64 / 1000,
        }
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

/// A saved key in plain text, or "" if none. Version 1 saved keys as plain text: all of those are locked the first time
/// one is read, also the ones for services that Sondar no longer uses.
pub fn key(name: &str) -> String {
    let v = load_json("keys.json");
    for (n, k) in v.as_object().into_iter().flatten() {
        if let Some(plain) = k.as_str().map(str::trim).filter(|k| !k.is_empty() && !k.starts_with("dpapi:")) {
            set_key(n, plain);
        }
    }
    let raw = v[name].as_str().unwrap_or("").trim();
    match raw.strip_prefix("dpapi:") {
        Some(h) => unhex(h).and_then(|b| dpapi(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
        None => raw.to_string(),
    }
}

/// Locks and saves one key, keeping the others. Returns false if it could not be saved safely.
pub fn set_key(name: &str, k: &str) -> bool {
    let Some(locked) = dpapi(k.as_bytes(), true) else { return false };
    change_json("keys.json", |v| v[name] = serde_json::json!(format!("dpapi:{}", hex(&locked))))
}

/// A key must look like one: 20 to 200 letters, digits, '_', '-' or '.'. Stops pasted junk or hidden line breaks.
pub fn key_shape_ok(k: &str) -> bool {
    (20..=200).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}

pub fn log(msg: &str) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let path = home().join("native-log.txt");
    // never grows past about 1 MB: the older half goes
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 1_000_000) {
        if let Ok(b) = std::fs::read(&path) {
            let _ = std::fs::write(&path, newer_half(&b));
        }
    }
    let open = || std::fs::OpenOptions::new().create(true).append(true).open(&path);
    let file = open().or_else(|_| {
        let _ = std::fs::create_dir_all(home()); // the very first start
        open()
    });
    if let Ok(mut f) = file {
        let _ = writeln!(f, "{now} {msg}");
    }
}

/// The second half of a log, from the start of a line. Works on bytes: a cut inside a letter must not matter.
fn newer_half(b: &[u8]) -> &[u8] {
    let half = &b[b.len() / 2..];
    half.iter().position(|&c| c == b'\n').map(|i| &half[i + 1..]).unwrap_or(half)
}

/// If Sondar ever crashes, the log says where.
pub fn log_crashes() {
    std::panic::set_hook(Box::new(|i| log(&format!("CRASHED, please report this: {i}"))));
}

/// Opens a web page, a folder or a page of Windows Settings.
pub fn open_link(what: &str) {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    unsafe { ShellExecuteW(std::ptr::null_mut(), w("open").as_ptr(), w(what).as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
}

/// Bytes as whole MB, rounded the way everybody rounds.
fn mb(bytes: usize) -> u64 {
    (bytes as u64 + (1 << 19)) >> 20
}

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
        if ok { mb(c.PrivateUsage) } else { 0 }
    }
}

/// Private memory of this process, in MB.
pub fn memory_mb() -> u64 {
    use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    unsafe {
        let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
        c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut _, c.cb) != 0 {
            mb(c.PrivateUsage)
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
    if std::env::var_os("SONDAR_HOME").is_some() {
        return; // a test: nobody asked for a noise
    }
    let all = SOUNDS.get_or_init(|| [
        Vec::new(),
        tone(&[(587.3, 0.0)], 0.20, 0.028, 0.10),               // stop: one soft tap (D5)
        tone(&[(392.0, 0.0)], 0.16, 0.028, 0.10),               // cancel: the same tap, lower
        tone(&[(311.1, 0.0), (311.1, 0.11)], 0.22, 0.04, 0.15), // error: two low taps
    ]);
    let i = match name { "start" => return, "stop" => 1, "cancel" => 2, _ => 3 };
    unsafe { PlaySoundW(all[i].as_ptr() as *const u16, std::ptr::null_mut(), SND_MEMORY | SND_ASYNC | SND_NODEFAULT) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_is_cut_between_lines_even_inside_a_letter() {
        for pad in 0..4 {
            let s = format!("{}कखग कखग\nsecond line\n", "x".repeat(20 + pad));
            assert_eq!(newer_half(s.as_bytes()), b"second line\n");
        }
        assert_eq!(newer_half(b"no line end"), b"ne end");
    }

    #[test]
    fn a_damaged_settings_file_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("t{}", std::process::id()));
        std::env::set_var("SONDAR_HOME", &dir);
        assert!(save_setting("a", serde_json::json!(1)) && save_setting("b", serde_json::json!(2)));
        assert_eq!(load_json("settings.json"), serde_json::json!({"a": 1, "b": 2}));
        std::fs::write(dir.join("settings.json"), "{\"a\": 1, \"b").unwrap();
        assert!(save_setting("c", serde_json::json!(3)));
        assert_eq!(load_json("settings.json"), serde_json::json!({"c": 3}));
        let aside = std::fs::read_dir(&dir).unwrap().flatten().find(|f| f.file_name().to_string_lossy().starts_with("settings (damaged 2")).unwrap();
        assert_eq!(std::fs::read_to_string(aside.path()).unwrap(), "{\"a\": 1, \"b");
        // held by another program: it is not changed, and nothing in it is lost
        use std::os::windows::fs::OpenOptionsExt;
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("settings.json")).unwrap();
        assert!(!save_setting("d", serde_json::json!(4)) && !damaged("settings.json"));
        drop(held);
        assert_eq!(load_json("settings.json"), serde_json::json!({"c": 3}));
        std::env::remove_var("SONDAR_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keys_from_version_1_are_all_locked() {
        if dpapi(b"test", true).is_none() {
            return println!("Windows locks nothing in this session: not tested");
        }
        let dir = std::env::temp_dir().join(format!("k{}", std::process::id()));
        std::env::set_var("SONDAR_HOME", &dir);
        assert!(write_safely(&dir.join("keys.json"), br#"{"deepgram": " invented-1 ", "speechmatics": "invented-2", "groq": ""}"#));
        assert_eq!((key("groq"), key("deepgram")), (String::new(), "invented-1".into()));
        let file = std::fs::read_to_string(dir.join("keys.json")).unwrap();
        assert!(!file.contains("invented"), "{file}");
        assert_eq!((key("deepgram"), key("speechmatics")), ("invented-1".into(), "invented-2".into()));
        std::env::remove_var("SONDAR_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }
}

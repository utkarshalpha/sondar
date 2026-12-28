use std::io::Write;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join(".sondar")
}

pub fn load_json(name: &str) -> serde_json::Value {
    std::fs::read_to_string(home().join(name))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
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

pub fn log(msg: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(home().join("native-log.txt"))
    {
        let _ = writeln!(f, "{now} {msg}");
    }
}

/// Private memory of this process, in MB (what Task Manager calls "memory").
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

/// Plays one of the app's sounds (tap.wav, error.wav in ~/.sondar) without waiting for it.
pub fn sound(name: &str) {
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let p = home().join(format!("{name}.wav"));
    let w: Vec<u16> = p.to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { PlaySoundW(w.as_ptr(), std::ptr::null_mut(), SND_FILENAME | SND_ASYNC | SND_NODEFAULT) };
}

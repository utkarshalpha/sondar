//! Dictation history: `recent dictations.txt`, newest first, entries split by a `---` line, each "28 Dec 2026, 17:12"
//! (and a note), then the text, then your own words when a style changed them. Also the monthly speaking seconds.
use std::io::ErrorKind;
use std::sync::Mutex;

use crate::util::{change_json, home, log, write_safely};

const SEP: &str = "\n\n---\n\n";
const HEARD: &str = "\n\nAs heard: ";
const KEEP: usize = 200;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub struct Entry {
    pub day: i64, // days since 1970-01-01, local
    pub time: String,
    pub text: String,
}

/// Entries the file would not take a moment ago (another program was reading it): they go in with the next one.
static LATER: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Local date and time now: (year, month, day, hour, minute).
pub fn now() -> (i32, u32, u32, u32, u32) {
    let t = unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        t
    };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32, t.wHour as u32, t.wMinute as u32)
}

pub fn days(y: i32, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468
}

/// `heard`: your own words, when a style changed them. `note`: something worth knowing later. Both may be empty.
pub fn remember(text: &str, heard: &str, note: &str) {
    let tidy = |s: &str| s.trim().replace("\n---\n", "\n- - -\n");
    let mut entry = tidy(text);
    if entry.is_empty() {
        return;
    }
    if !heard.trim().is_empty() && heard.trim() != entry {
        entry += &format!("{HEARD}{}", tidy(heard));
    }
    let (y, m, d, h, mi) = now();
    let note = if note.is_empty() { String::new() } else { format!("  ({})", note.replace('\n', " ")) };
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    later.insert(0, format!("{d:02} {} {y}, {h:02}:{mi:02}{note}\n{entry}", MONTHS[(m - 1) as usize]));
    let path = home().join("recent dictations.txt");
    let old = match std::fs::read_to_string(&path) {
        Ok(s) => s.replace("\r\n", "\n"),
        Err(e) if e.kind() == ErrorKind::NotFound => String::new(),
        Err(e) if e.kind() == ErrorKind::InvalidData => {
            let _ = std::fs::rename(&path, home().join("recent dictations (damaged).txt")); // put aside, never written over
            String::new()
        }
        Err(e) => return log(&format!("the history is busy ({e}): this one goes in with the next")),
    };
    let all: Vec<&str> = later.iter().map(String::as_str).chain(old.split(SEP).map(str::trim_end).filter(|e| !e.trim().is_empty())).take(KEEP).collect();
    if write_safely(&path, (all.join(SEP) + "\n").as_bytes()) {
        later.clear();
    }
}

pub fn add_usage(seconds: f32) {
    let (y, m, ..) = now();
    let month = format!("{y}-{m:02}");
    change_json("usage.json", |u| u[&month] = serde_json::json!(u[&month].as_f64().unwrap_or(0.0) + seconds as f64));
}

pub fn load() -> Vec<Entry> {
    let s = std::fs::read_to_string(home().join("recent dictations.txt")).unwrap_or_default().replace("\r\n", "\n");
    s.split(SEP)
        .filter_map(|e| {
            let (head, text) = e.trim().split_once('\n')?;
            // "28 Dec 2026, 17:12" (maybe followed by "  (note)")
            let mut p = head.split(|c| c == ' ' || c == ',').filter(|x| !x.is_empty());
            let d: u32 = p.next()?.parse().ok()?;
            let mon = p.next()?;
            let m = MONTHS.iter().position(|x| *x == mon)? as u32 + 1;
            let y: i32 = p.next()?.parse().ok()?;
            let time = p.next()?.to_string();
            let text = text.split(HEARD).next().unwrap_or("").trim().to_string();
            Some(Entry { day: days(y, m, d), time, text })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_come_back_as_they_went_in() {
        let dir = std::env::temp_dir().join(format!("h{}", std::process::id()));
        std::env::set_var("SONDAR_HOME", &dir);
        remember("first", "", "");
        remember("Could you please send it?\n\n- one\n---\n- two", "bhej do yaar", "another voice left out: tea anyone");
        remember("   ", "", "");
        let all = load();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].text, "Could you please send it?\n\n- one\n- - -\n- two"); // newest first, without your raw words
        assert_eq!((all[1].text.as_str(), all[1].time.len()), ("first", 5));
        let file = std::fs::read_to_string(dir.join("recent dictations.txt")).unwrap();
        assert!(file.contains("As heard: bhej do yaar") && file.contains("(another voice left out: tea anyone)"));
        for i in 0..KEEP + 5 {
            remember(&format!("number {i}"), "", "");
        }
        assert_eq!((load().len(), load()[0].text.as_str()), (KEEP, "number 204"));
        // a damaged file is put aside, not thrown away
        std::fs::write(dir.join("recent dictations.txt"), b"\xff\xfe old words").unwrap();
        remember("after", "", "");
        assert_eq!(load().len(), 1);
        assert!(dir.join("recent dictations (damaged).txt").exists());
        add_usage(30.0);
        add_usage(12.0);
        assert_eq!(crate::util::load_json("usage.json").as_object().unwrap().values().next().unwrap().as_f64(), Some(42.0));
        std::env::remove_var("SONDAR_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }
}

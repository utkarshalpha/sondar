//! Dictation history, in the same file and format the Python app used: `recent dictations.txt`, newest first,
//! entries split by a `---` line, each "28 Dec 2026, 17:12" then the text. Also the monthly speaking seconds.
use crate::util::{home, load_json};

const SEP: &str = "\n\n---\n\n";
const KEEP: usize = 200;
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub struct Entry {
    pub day: i64, // days since 1970-01-01, local
    pub time: String,
    pub text: String,
}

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

pub fn remember(text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    let path = home().join("recent dictations.txt");
    let old = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
    let (y, m, d, h, mi) = now();
    let head = format!("{d:02} {} {y}, {h:02}:{mi:02}", MONTHS[(m - 1) as usize]);
    let mut all = vec![format!("{head}\n{text}")];
    all.extend(old.split(SEP).filter(|e| !e.trim().is_empty()).take(KEEP - 1).map(|e| e.trim_end().to_string()));
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, all.join(SEP) + "\n").is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
}

pub fn add_usage(seconds: f32) {
    let (y, m, ..) = now();
    let month = format!("{y}-{m:02}");
    let mut u = load_json("usage.json");
    if !u.is_object() {
        u = serde_json::json!({});
    }
    u[&month] = serde_json::json!(u[&month].as_f64().unwrap_or(0.0) + seconds as f64);
    let _ = std::fs::write(home().join("usage.json"), u.to_string());
}

pub fn month_minutes() -> f64 {
    let (y, m, ..) = now();
    load_json("usage.json")[format!("{y}-{m:02}")].as_f64().unwrap_or(0.0) / 60.0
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
            Some(Entry { day: days(y, m, d), time, text: text.trim().to_string() })
        })
        .collect()
}

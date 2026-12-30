//! Dictation history: `recent dictations.txt`, newest first, entries split by a `---` line, each "28 Dec 2026, 17:12"
//! (and a note), then the text, then your own words when a style changed them. Also how long you spoke in each month and
//! how many words you said on each day: numbers only.
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::json;

use crate::util::{change_json, home, load_json, log, write_safely};

const FILE: &str = "recent dictations.txt";
const SEP: &str = "\n\n---\n\n";
const HEARD: &str = "\n\nAs heard: ";
const KEEP: usize = 200;
/// Days for which the number of words is kept.
const COUNTED: i64 = 40;
pub const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[derive(Clone, PartialEq)]
pub struct Entry {
    pub day: i64, // days since 1970-01-01, local
    pub time: String,
    pub text: String,
    /// "cancelled", "from a saved recording", "another voice left out: …", or nothing
    pub note: String,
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

/// The other way round: year, month and day of a day number.
pub fn date(day: i64) -> (i32, u32, u32) {
    let z = day + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((yoe + era * 400 + (m <= 2) as i64) as i32, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

/// Today as a day number.
pub fn today() -> i64 {
    let (y, m, d, ..) = now();
    days(y, m, d)
}

/// `heard`: your own words, when a style changed them. `note`: something worth knowing later. Both may be empty.
/// false: the file could not be written, and it goes in with the next one.
pub fn remember(text: &str, heard: &str, note: &str) -> bool {
    let (text, heard) = (text.trim(), heard.trim());
    if text.is_empty() {
        return true;
    }
    let mut entry = text.to_string();
    // the last "As heard" is always ours: so your own text may have such a line too
    if (!heard.is_empty() && heard != text) || text.contains(HEARD) {
        entry += &format!("{HEARD}{}", if heard.is_empty() { text } else { heard });
    }
    let (y, m, d, h, mi) = now();
    let note = if note.is_empty() { String::new() } else { format!("  ({})", note.replace('\n', " ")) };
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    later.insert(0, format!("{d:02} {} {y}, {h:02}:{mi:02}{note}\n{entry}", MONTHS[(m - 1) as usize]));
    save(&mut later)
}

/// Before Sondar ends: once more, if the file would not take something.
pub fn flush() {
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    if !later.is_empty() {
        save(&mut later);
    }
}

fn save(later: &mut Vec<String>) -> bool {
    let old = match read() {
        Ok(s) => s,
        Err(e) => {
            log(&format!("the history is busy ({e}): this one goes in with the next"));
            return false;
        }
    };
    let mut entries = split(&old);
    if entries.is_empty() {
        later.truncate(1); // you have deleted the history meanwhile: what waited was part of it
    } else if !entries.iter().any(|e| entry(e).is_some()) {
        crate::util::put_aside(FILE); // not a history any more
        entries.clear();
    }
    let all: Vec<&str> = later.iter().map(String::as_str).chain(entries).take(KEEP).collect();
    let saved = write_safely(&home().join(FILE), (all.join(SEP) + "\n").as_bytes());
    if saved {
        later.clear();
    }
    saved
}

/// The name of a day in usage.json: "2026-12-30". Its first part is the month's.
fn day_name(day: i64) -> String {
    let (y, m, d) = date(day);
    format!("{y}-{m:02}-{d:02}")
}

pub fn add_usage(seconds: f32, words: usize) {
    let (today, oldest) = (day_name(today()), day_name(today() - COUNTED));
    let month = &today[..today.len() - 3];
    change_json("usage.json", |u| {
        u[month] = json!(u[month].as_f64().unwrap_or(0.0) + seconds as f64);
        let days = &mut u["words"];
        if !days.is_object() {
            *days = json!({});
        }
        days[&today] = json!(days[&today].as_u64().unwrap_or(0) + words as u64);
        if let Some(d) = days.as_object_mut() {
            d.retain(|day, _| *day > oldest);
        }
    });
}

/// How many words you spoke on each of the last seven days, today last. The list below keeps 200 dictations, so on busy
/// days it knows less than the count; the count began later than the list, so it can be the other way round too.
pub fn week(list: &[Entry]) -> [usize; 7] {
    let (today, counted) = (today(), load_json("usage.json"));
    std::array::from_fn(|i| {
        let day = today - 6 + i as i64;
        let listed = list.iter().filter(|e| e.day == day).map(|e| e.text.split_whitespace().count()).sum();
        (counted["words"][day_name(day)].as_u64().unwrap_or(0) as usize).max(listed)
    })
}

/// Seconds you spoke this month.
pub fn this_month() -> f64 {
    load_json("usage.json")[&day_name(today())[..7]].as_f64().unwrap_or(0.0)
}

/// Deletes every dictation from this PC, the sound of the last one and the recordings that were set aside. Those that
/// still wait for the internet are not history: their words have not reached you yet. false: something is still there.
pub fn clear() -> bool {
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    later.clear();
    let ours = |n: &str| n == FILE || n == "last recording.wav" || n.starts_with("recent dictations (damaged") || (n.starts_with("recent dictations.txt.") && n.ends_with(".tmp"));
    let files = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path());
    let old = files(home()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(ours));
    let mut all = true;
    for path in old.chain(files(home().join("unsent recordings").join("set aside"))) {
        all &= delete(&path); // one that cannot go does not keep the others
    }
    all
}

fn delete(path: &Path) -> bool {
    for _ in 0..20 {
        match std::fs::remove_file(path) {
            Ok(()) => return true,
            Err(e) if e.kind() == ErrorKind::NotFound => return true,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(25)), // someone is reading it
        }
    }
    log(&format!("could not delete {}", path.display()));
    false
}

/// The file as text, empty when there is none. A letter that is broken becomes one odd sign, and costs you nothing else.
fn read() -> std::io::Result<String> {
    match crate::util::read(FILE) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').replace("\r\n", "\n")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

/// The entries: a new one begins where a line of dashes is followed by a date. Without the date it is your own text.
fn split(all: &str) -> Vec<&str> {
    let (mut out, mut start, mut from) = (Vec::new(), 0, 0);
    while let Some(at) = all[from..].find(SEP).map(|i| from + i) {
        let next = at + SEP.len();
        if head(all[next..].lines().next().unwrap_or("")).is_some() {
            out.push(all[start..at].trim_end());
            (start, from) = (next, next);
        } else {
            from = at + 1;
        }
    }
    out.push(all[start..].trim_end());
    out.retain(|e| !e.trim().is_empty());
    out
}

/// "28 Dec 2026, 17:12", maybe followed by "  (note)": the day, the time and the note.
fn head(line: &str) -> Option<(i64, String, String)> {
    let mut p = line.split([' ', ',']).filter(|x| !x.is_empty());
    let d: u32 = p.next()?.parse().ok()?;
    let mon = p.next()?;
    let m = MONTHS.iter().position(|x| *x == mon)? as u32 + 1;
    let y: i32 = p.next()?.parse().ok()?;
    let time = p.next()?.to_string();
    let note = line.split_once("  (").map(|(_, n)| n.trim_end()).map(|n| n.strip_suffix(')').unwrap_or(n).to_string()).unwrap_or_default();
    Some((days(y, m, d), time, note))
}

fn entry(e: &str) -> Option<Entry> {
    let (first, text) = e.trim().split_once('\n')?;
    let (day, time, note) = head(first)?;
    let text = text.rsplit_once(HEARD).map_or(text, |(text, _)| text).trim().to_string();
    Some(Entry { day, time, text, note })
}

/// Err: another program holds the file, and nobody can read it right now.
pub fn load() -> std::io::Result<Vec<Entry>> {
    Ok(split(&read()?).into_iter().filter_map(entry).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn entries_come_back_as_they_went_in() {
        let dir = std::env::temp_dir().join(format!("h{}", std::process::id()));
        std::env::set_var("SONDAR_HOME", &dir);
        assert!(remember("the oldest", "", ""));
        remember("first\n\n---", "", ""); // ends like the line between two entries
        remember("Could you please send it?\n\n---\n\n- one\n\nAs heard: at the office", "bhej do yaar", "another voice left out: tea anyone (cold)");
        remember("   ", "", "");
        let all = load().unwrap();
        assert_eq!((all.len(), all[2].text.as_str()), (3, "the oldest"));
        assert_eq!(all[0].text, "Could you please send it?\n\n---\n\n- one\n\nAs heard: at the office"); // newest first, without your raw words
        assert_eq!((all[1].text.as_str(), all[1].time.len(), all[1].note.as_str()), ("first\n\n---", 5, ""));
        assert_eq!((all[0].day, all[0].note.as_str()), (today(), "another voice left out: tea anyone (cold)"));
        let file = std::fs::read_to_string(dir.join("recent dictations.txt")).unwrap();
        assert!(file.contains("As heard: bhej do yaar") && file.contains("(another voice left out: tea anyone (cold))"));
        for i in 0..KEEP + 5 {
            remember(&format!("number {i}"), "", "");
        }
        let all = load().unwrap();
        assert_eq!((all.len(), all[0].text.as_str()), (KEEP, "number 204"));
        // one broken letter costs nothing else
        let file = dir.join("recent dictations.txt");
        let mut bytes = std::fs::read(&file).unwrap();
        let at = bytes.windows(10).position(|w| w == b"number 203").unwrap();
        bytes[at] = 0xff;
        std::fs::write(&file, bytes).unwrap();
        assert_eq!((load().unwrap().len(), load().unwrap()[1].text.as_str()), (KEEP, "\u{fffd}umber 203"));
        // held by another program: nothing is lost, it goes in with the next one
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
        assert!(load().is_err() && !remember("while it was held", "", ""));
        drop(held);
        remember("and the next", "", "");
        let all = load().unwrap();
        assert_eq!((all.len(), all[0].text.as_str(), all[1].text.as_str()), (KEEP, "and the next", "while it was held"));
        // a file that is no history any more is put aside, not thrown away
        let aside = || std::fs::read_dir(&dir).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with("recent dictations (damaged 2")).count();
        std::fs::write(&file, b"\xff\xfe old words").unwrap();
        remember("after", "", "");
        assert_eq!((load().unwrap().len(), aside()), (1, 1));
        // the count of a day goes on when the list is full, and days long ago are dropped
        std::fs::write(dir.join("usage.json"), r#"{"2026-01": 60.5, "words": {"2001-02-03": 7}}"#).unwrap();
        add_usage(30.0, 900);
        add_usage(12.0, 100);
        assert_eq!((this_month(), week(&load().unwrap())), (42.0, [0, 0, 0, 0, 0, 0, 1000]));
        remember(&"no ".repeat(2000), "", "cancelled"); // spoken all the same: it counts, together with the one word above
        assert_eq!(week(&load().unwrap())[6], 2001);
        let u = load_json("usage.json");
        assert_eq!((u["2026-01"].as_f64(), u["words"].as_object().unwrap().len()), (Some(60.5), 1));
        // cleared: words and sound are gone, a recording that waits is not
        std::fs::create_dir_all(dir.join("unsent recordings/set aside")).unwrap();
        for f in ["last recording.wav", "unsent recordings/a.wav", "unsent recordings/set aside/b.wav"] {
            std::fs::write(dir.join(f), "sound").unwrap();
        }
        let held = std::fs::OpenOptions::new().read(true).share_mode(0).open(dir.join("last recording.wav")).unwrap();
        assert!(!clear() && load().unwrap().is_empty() && !dir.join("unsent recordings/set aside/b.wav").exists()); // the rest is gone
        drop(held);
        assert!(clear() && clear());
        assert!(aside() == 0 && !dir.join("last recording.wav").exists() && dir.join("unsent recordings/a.wav").exists());
        std::env::remove_var("SONDAR_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn day_numbers_and_dates() {
        assert_eq!((date(0), date(days(2026, 12, 30))), ((1970, 1, 1), (2026, 12, 30)));
        for day in (0..40_000).step_by(7).chain(days(2028, 2, 27)..days(2028, 3, 3)) {
            let (y, m, d) = date(day);
            assert_eq!(days(y, m, d), day);
        }
    }
}

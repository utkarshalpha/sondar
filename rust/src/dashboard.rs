//! What the dashboard shows and does. It runs as its own process, only while it is open: closing it gives all of its
//! memory back. How it looks is in ui.rs, the window around it in window.rs.
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::json;
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};

use crate::history::{self, Entry};
use crate::ui::{App, Item, MyStyle, T};
use crate::window::{self, Frame, Ui, Win};
use crate::{install, styles, util};

pub const CLASS: &str = "SondarDashboard";
const PAGE: &str = "https://github.com/utkarshalpha/sondar";
// pages, as ui.rs counts them
pub const HISTORY: i32 = 1;
pub const SETTINGS: i32 = 4;
pub const USAGE: i32 = 5;

/// Opens the dashboard, or brings the open one to the front. Runs until it is closed. `measure`: it closes by itself, so
/// that its memory can be measured. `page`: the one to begin with.
pub fn run(measure: bool, page: Option<i32>) {
    if !window::only_one(CLASS, page) {
        return;
    }
    let Some((app, canvas)) = window::load(App::new) else { return };
    start(&app);
    if let Some(page) = page {
        app.invoke_open(page);
    }
    let frame = Frame { class: CLASS, title: "Sondar", size: (900.0, 620.0), smallest: Some((720.0, 460.0)) };
    let Some(win) = window::open(Ui::Main(app), canvas, frame) else { return };
    win.look_every_2s(look);
    if measure {
        win.close_after(12_000);
    }
    drop(win);
    window::run();
}

/// Draws the dashboard without showing it: `steps` as window.rs plays them, and "page 4". Pictures go into `out`.
pub fn shots(steps: &str, out: &Path) {
    window::PRETEND.set(Some(Default::default()));
    let Some((app, canvas)) = window::load(App::new) else { return };
    start(&app);
    let win = Win::new(Ui::Main(app.clone_strong()), canvas, None);
    win.ui.t().set_dark(true);
    let _ = std::fs::create_dir_all(out);
    window::play(&win, steps, out, |what, rest| match what {
        "page" => app.invoke_open(rest.parse().unwrap_or(0)),
        _ => println!("unknown step: {what} {rest}"),
    });
}

/// The page, for everything a button does.
fn page<R: Default>(f: impl FnOnce(&App) -> R) -> R {
    window::app().map(|a| f(&a)).unwrap_or_default()
}

fn start(app: &App) {
    app.set_logo(window::logo());
    app.set_version(env!("CARGO_PKG_VERSION").into());
    app.on_copy(|row| page(|a| a.get_history().row_data(row as usize).is_some_and(|it| window::copy(&it.text))));
    app.on_clear_history(|| {
        let all = history::clear();
        page(fill);
        all
    });
    app.on_pick_style(|mode| {
        saved(util::save_setting("mode", json!(mode.as_str())));
        page(show_styles);
    });
    app.on_save_style(|| page(save_style));
    app.on_delete_style(|name: SharedString| page(|a| delete_style(a, &name)));
    app.on_add_word(|| page(add_words));
    app.on_remove_word(|row| page(|a| remove_word(a, row as usize)));
    app.on_undo_word(|| page(undo_word));
    app.on_save_key(|which| page(|a| save_key(a, which == "deepgram")));
    app.on_set_text(|name: SharedString, value: SharedString| {
        saved(util::save_setting(&name, json!(value.as_str())));
        page(show_settings);
        page(show_styles); // what Formal is for depends on the language you speak
    });
    app.on_set_flag(|name: SharedString, on| {
        saved(if name == "with windows" { install::start_with_windows(on) } else { util::save_setting(&name, json!(on)) });
        page(show_settings);
    });
    app.on_set_glass(|level| {
        if saved(util::save_setting("glass", json!(level))) {
            page(|a| a.global::<T>().set_glass(level));
        }
    });
    app.on_go(|what| window::go(what.into()));
    app.on_copy_link(|| window::copy(PAGE));
    app.on_licences(licences);
    app.on_start_sondar(start_sondar);
    app.on_see_balance(|| page(see_balance));
    fill(app);
    if app.get_dg_saved().is_empty() {
        app.invoke_open(SETTINGS); // the first time: straight to the keys
    }
}

/// Nothing you change may be lost without a word.
fn saved(yes: bool) -> bool {
    page(|a| a.set_trouble(if yes { "" } else { "That could not be saved. Another program may be using the file. Try again." }.into()));
    yes
}

// ------------------------------------------------------------------ keeping it true

thread_local! {
    /// when Sondar's files were last written, and the day, as shown on the page
    static SHOWN: Cell<([Option<SystemTime>; 5], i64)> = const { Cell::new(([None; 5], 0)) };
    /// the newest dictation on the page
    static NEWEST: RefCell<Option<Entry>> = const { RefCell::new(None) };
}

fn state() -> ([Option<SystemTime>; 5], i64) {
    let written = |f| std::fs::metadata(util::home().join(f)).and_then(|m| m.modified()).ok();
    (["recent dictations.txt", "usage.json", "settings.json", "groq-usage.json", "keys.json"].map(written), history::today())
}

/// Every two seconds: you may have dictated something since.
fn look() {
    page(|a| if SHOWN.get() == state() { show_memory(a) } else { fill(a) });
}

/// Everything on every page, from Sondar's own files. What you are writing right now stays as it is.
fn fill(app: &App) {
    SHOWN.set(state());
    let damaged: Vec<_> = [("settings.json", "settings"), ("keys.json", "keys")].iter().filter(|(file, _)| util::damaged(file)).map(|(_, what)| *what).collect();
    app.set_damaged(match damaged.as_slice() {
        [] => String::new(),
        what => format!("The file with your {} is damaged, so Sondar starts fresh. The old file stays in {}.", what.join(" and "), util::home().display()),
    }.into());
    show_history(app);
    show_styles(app);
    show_words(app);
    show_settings(app);
    show_groq(app);
    show_memory(app);
}

/// A new list only when something in it is new: so the page stays where it is.
fn list<M: Clone + PartialEq + 'static>(now: ModelRc<M>, new: Vec<M>) -> ModelRc<M> {
    if now.iter().eq(new.iter().cloned()) {
        now
    } else {
        ModelRc::new(VecModel::from(new))
    }
}

// ------------------------------------------------------------------ history and this week

fn show_history(app: &App) {
    let all = history::load();
    app.set_history_held(all.is_err());
    let Ok(all) = all else {
        SHOWN.take(); // what is on the page stays, and in two seconds it looks again
        return;
    };
    app.set_waiting(crate::tape::waiting().len() as i32);
    let today = history::today();
    let newest = all.first().cloned();
    // rows you have opened stay open when new ones come in above them
    if let Some(moved) = NEWEST.replace(newest).and_then(|old| all.iter().position(|e| *e == old)) {
        let to = |row: i32| if row < 0 { row } else { row + moved as i32 };
        app.set_open_row(to(app.get_open_row()));
        app.set_copied_row(to(app.get_copied_row()));
        app.set_at_row(to(app.get_at_row()));
    } else {
        app.set_open_row(-1);
        app.set_copied_row(-1);
        app.set_at_row(0);
    }
    let items = all.iter().map(|e| {
        let start = beginning(&e.text);
        let long = start.is_some() || e.note.chars().count() > 80; // of a long note only the beginning shows
        Item { when: when(e, today).into(), long, short: start.unwrap_or_else(|| e.text.clone()).into(), text: e.text.as_str().into(), note: note(&e.note).into() }
    });
    app.set_history(list(app.get_history(), items.collect()));
    let one_line = |e: &Entry| e.text.split_whitespace().take(40).collect::<Vec<_>>().join(" ");
    let recent = all.iter().take(3).map(|e| Item { when: when(e, today).into(), short: one_line(e).into(), ..Default::default() });
    app.set_recent(list(app.get_recent(), recent.collect()));

    let week = history::week(&all);
    let (sum, top) = (week.iter().sum::<usize>(), week.iter().copied().max().unwrap_or(0).max(1));
    app.set_bars(list(app.get_bars(), week.iter().map(|&n| n as f32 / top as f32).collect()));
    app.set_bar_labels(list(app.get_bar_labels(), week.iter().map(|&n| brief(n).into()).collect()));
    let days = (0..7).map(|i| if i == 6 { "Today" } else { weekday(today - 6 + i) }.into());
    app.set_days(list(app.get_days(), days.collect()));
    app.set_week(format!("{} {}", grouped(sum), if sum == 1 { "word" } else { "words" }).into());
    app.set_week_words(grouped(sum).into());
    app.set_saved(typing_saved(sum).into());
    app.set_month(spoken(history::this_month()).into());
}

fn weekday(day: i64) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize] // day 0, 1 January 1970, was a Thursday
}

fn when(e: &Entry, today: i64) -> String {
    let (y, m, d) = history::date(e.day);
    match today - e.day {
        0 => e.time.clone(),
        1 => format!("Yesterday {}", e.time),
        2..=6 => format!("{} {}", weekday(e.day), e.time),
        _ if y == history::date(today).0 => format!("{d} {} {}", history::MONTHS[m as usize - 1], e.time),
        _ => format!("{d} {} {y}", history::MONTHS[m as usize - 1]),
    }
}

/// How the history file says it, in words for the page.
fn note(n: &str) -> String {
    match n {
        "cancelled" => "Cancelled, so it was not pasted.".into(),
        "from a saved recording" => "Written later, from a saved recording.".into(),
        n => n.chars().take(1).flat_map(char::to_uppercase).chain(n.chars().skip(1)).collect(),
    }
}

/// The first lines of a long dictation, cut after a whole word. None: it is short enough to show all of it.
fn beginning(t: &str) -> Option<String> {
    let lines = t.lines().take(4).collect::<Vec<_>>().join("\n");
    if t.chars().count() <= 230 && t.lines().count() <= 4 {
        return None;
    }
    let head: String = lines.chars().take(220).collect();
    let end = if head.len() == lines.len() { head.len() } else { head.rfind(char::is_whitespace).unwrap_or(head.len()) };
    Some(format!("{}…", head[..end].trim_end_matches([',', '.', ':', ' ', '\n'])))
}

/// 3214 -> "3,214"
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Over a bar: "", "412", "1.2k"
fn brief(n: usize) -> String {
    match n {
        0 => String::new(),
        1..=999 => n.to_string(),
        _ => format!("{:.1}k", n as f32 / 1000.0),
    }
}

fn hours(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// People type about 40 words a minute and speak about 150.
fn typing_saved(words: usize) -> String {
    match (words as f32 / 40.0 - words as f32 / 150.0).round() as u64 {
        0 => String::new(),
        m => format!("{} of typing saved", hours(m)),
    }
}

fn spoken(seconds: f64) -> String {
    if seconds > 0.0 && seconds < 60.0 { "Less than a minute".into() } else { hours((seconds / 60.0) as u64) }
}

// ------------------------------------------------------------------ styles

fn show_styles(app: &App) {
    let mode = styles::current();
    app.set_style_name(styles::label(&mode).into());
    app.set_style_note(styles::note(&mode).into());
    app.set_formal_for(styles::note("formal").into());
    app.set_prompt_for(styles::note("prompt").into());
    app.set_style_gone(styles::gone());
    app.set_mode(mode.into());
    let mine = styles::mine().into_iter().map(|(name, rules)| MyStyle { name: name.into(), rules: rules.into() });
    app.set_my_styles(list(app.get_my_styles(), mine.collect()));
}

/// Saves the style that is being written. A new one is used from now on; one you only correct is used if it was before.
/// false: something is not right yet, and the page says what.
fn save_style(app: &App) -> bool {
    let (name, rules, old) = (app.get_d_name(), app.get_d_rules(), app.get_editing());
    let (name, rules, old) = (name.trim(), rules.trim(), old.as_str());
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
    let problem = if name.is_empty() {
        "Give it a name.".into()
    } else if name.chars().count() > 30 {
        format!("The name has {} letters. Up to 30 fit.", name.chars().count())
    } else if ["formal", "prompt"].iter().any(|n| same(n, name)) {
        "Sondar uses this name itself. Pick another one.".into()
    } else if rules.is_empty() {
        "Say how it should sound.".into()
    } else if rules.chars().count() > 600 {
        format!("That is {} letters. Up to 600 fit.", rules.chars().count())
    } else {
        let mut taken = false;
        let saved = styles::change(|mine, mode| {
            taken = mine.iter().any(|(n, _)| same(n, name) && n != old);
            if taken {
                return;
            }
            match mine.iter_mut().find(|(n, _)| n == old) {
                Some(style) => *style = (name.into(), rules.into()),
                None => mine.push((name.into(), rules.into())),
            }
            if old.is_empty() || *mode == format!("u:{old}") {
                *mode = format!("u:{name}");
            }
        });
        match (taken, saved) {
            (true, _) => "You already have a style with this name.".into(),
            (_, true) => String::new(),
            _ => "It could not be saved. Try again.".into(),
        }
    };
    let good = problem.is_empty();
    if good {
        app.set_editing(name.into()); // so the keyboard goes to its Edit button
    }
    app.set_style_error(problem.into());
    show_styles(app);
    good
}

fn delete_style(app: &App, name: &str) {
    saved(styles::change(|mine, mode| {
        mine.retain(|(n, _)| n != name);
        if *mode == format!("u:{name}") {
            *mode = "formal".into();
        }
    }));
    show_styles(app);
}

// ------------------------------------------------------------------ dictionary

const WORD: usize = 60;

fn show_words(app: &App) {
    let words = util::words();
    let s = util::load_json("settings.json");
    let (english, cleans) = (s["speak"].as_str().unwrap_or("en") == "en", s["cleanup"].as_bool().unwrap_or(true));
    let groq = !util::key("groq").is_empty();
    // Deepgram takes them for English only, and 50 of them; the clean-up takes all of them
    app.set_word_note(match (words.len(), english, groq, cleans) {
        (0, ..) => "",
        (_, false, false, _) => "These words are not used right now. For Hindi and Hinglish they need a Groq key.",
        (_, false, true, false) => "These words only help in styles right now, because \"Clean up what I say\" is off.",
        (51.., true, false, _) | (51.., true, _, false) => "Without the clean-up only the first 50 words are used.",
        _ => "",
    }.into());
    app.set_words(list(app.get_words(), words.into_iter().map(SharedString::from).collect()));
}

/// Changes the words in the settings file itself, not a copy read before: so nothing that is in there can get lost.
fn change_words(f: impl FnOnce(&mut Vec<String>)) -> bool {
    util::change_json("settings.json", |s| {
        let mut words = s["words"].as_array().map(|a| a.iter().filter_map(|w| w.as_str()).map(String::from).collect()).unwrap_or_default();
        f(&mut words);
        s["words"] = json!(words);
    })
}

/// Adds what is in the box: one word, or several with commas between them.
fn add_words(app: &App) {
    let (mut added, mut problem) = (false, String::new());
    let draft = app.get_draft();
    let saved = change_words(|words| {
        for w in draft.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            if w.chars().count() > WORD {
                problem = format!("A word can have up to {WORD} letters.");
            } else if words.iter().any(|x| x.to_lowercase() == w.to_lowercase()) {
                problem = format!("{w} is already here.");
            } else {
                words.insert(0, w.into());
                added = true;
            }
        }
    });
    if !saved {
        (added, problem) = (false, "It could not be saved. Try again.".into());
    }
    if added {
        app.set_draft("".into());
    }
    app.set_removed("".into());
    app.set_word_msg(problem.into());
    show_words(app);
}

/// The list may have changed in the file: only the word you see is taken out.
fn remove_word(app: &App, row: usize) {
    let Some(word) = app.get_words().row_data(row) else { return };
    let mut at = None;
    let done = change_words(|words| {
        at = words.iter().position(|x| word == x.as_str());
        if let Some(at) = at {
            words.remove(at);
        }
    });
    if saved(done) {
        REMOVED.set(at.unwrap_or(0));
        app.set_removed(word);
    }
    app.set_word_msg("".into());
    show_words(app);
}

thread_local! {
    /// where the word stood that you have just removed
    static REMOVED: Cell<usize> = const { Cell::new(0) };
}

fn undo_word(app: &App) {
    let word = app.get_removed().to_string();
    let done = change_words(|words| {
        if !words.contains(&word) {
            words.insert(REMOVED.get().min(words.len()), word);
        }
    });
    if saved(done) {
        app.set_removed("".into());
    }
    show_words(app);
}

// ------------------------------------------------------------------ settings

fn show_settings(app: &App) {
    let s = util::load_json("settings.json");
    let on = |name: &str| s[name].as_bool().unwrap_or(true);
    let speak = s["speak"].as_str().filter(|v| matches!(*v, "hinglish" | "mixed")).unwrap_or("en");
    let saved = |name| masked(&util::key(name)).into();
    app.set_dg_saved(saved("deepgram"));
    app.set_groq_saved(saved("groq"));
    app.set_speechmatics(app.get_dg_saved().is_empty() && !util::key("speechmatics").is_empty()); // from version 1
    app.set_cleanup(on("cleanup"));
    app.set_only_me(on("my_voice_only"));
    app.set_pill_words(on("pill_words"));
    app.set_with_windows(install::starts_with_windows());
    app.set_speak(speak.into());
    app.set_speak_note(match (speak, app.get_groq_saved().is_empty(), on("cleanup")) {
        ("mixed", true, _) => "This needs a Groq key. Until then your words stay as you say them, in English letters.",
        ("mixed", _, false) => "This needs \"Clean up what I say\", which is off. Your words stay as you say them, in English letters.",
        _ => "",
    }.into());
    show_words(app); // the language decides what the words are good for
}

/// "gsk_••••••x7Q": enough to know which key it is, and no more.
fn masked(key: &str) -> String {
    let c: Vec<char> = key.chars().collect();
    match c.len() {
        0 => String::new(),
        1..=11 => "••••••".into(),
        n => format!("{}••••••{}", c[..4].iter().collect::<String>(), c[n - 3..].iter().collect::<String>()),
    }
}

/// Checks a key with its service and saves it. With an empty box it takes the key you have copied.
fn save_key(app: &App, deepgram: bool) {
    let draft = if deepgram { app.get_dg_draft() } else { app.get_groq_draft() };
    let typed = !draft.trim().is_empty();
    let key = if typed { draft.trim().to_string() } else { window::clipboard().unwrap_or_default().trim().to_string() };
    let problem = if key.is_empty() {
        "Copy your key first, then press Paste."
    } else if !util::key_shape_ok(&key) {
        "That doesn't look like a key. Copy only the key, nothing around it."
    } else if deepgram && key.starts_with("gsk_") {
        "This is a Groq key. It goes in the Groq box below."
    } else if !deepgram && !key.starts_with("gsk_") {
        "This is not a Groq key. Groq keys start with gsk_."
    } else {
        ""
    };
    if !problem.is_empty() {
        draft_is(app, deepgram, ""); // so the button pastes the next one
        return say(app, deepgram, false, problem);
    }
    say(app, deepgram, false, "");
    busy(app, deepgram, true);
    draft_is(app, deepgram, &key); // dots in the box: something did come
    thread::spawn(move || {
        let answer = check_key(deepgram, &key);
        window::later(move || page(|a| key_checked(a, deepgram, &key, answer)));
    });
}

fn key_checked(app: &App, deepgram: bool, key: &str, answer: Result<(), No>) {
    let (which, had) = if deepgram { ("deepgram", app.get_dg_saved()) } else { ("groq", app.get_groq_saved()) };
    busy(app, deepgram, false);
    if !had.is_empty() && app.get_replacing() != which {
        return; // you pressed Cancel meanwhile
    }
    match answer {
        Ok(()) => {}
        Err(No::Wrong(problem)) => {
            draft_is(app, deepgram, ""); // the button is "Paste" again: checking this one once more would not help
            return say(app, deepgram, false, &problem);
        }
        Err(No::Later(problem)) => return say(app, deepgram, false, &problem),
    }
    if !util::set_key(which, key) {
        return say(app, deepgram, false, "The key works, but it could not be saved. Try again.");
    }
    draft_is(app, deepgram, "");
    if window::clipboard().is_some_and(|c| c.trim() == key) {
        window::copy(""); // it does not have to lie there any longer
    }
    if !deepgram {
        let _ = std::fs::remove_file(util::home().join("groq-usage.json")); // that was the old key's
    }
    fill(app);
    let (here, open) = (app.get_page() == SETTINGS, app.get_replacing());
    app.set_replacing(if here { which } else { "" }.into());
    if here {
        app.invoke_back(); // the box closes, and the keyboard goes to its button
    }
    if open != which {
        app.set_replacing(open); // the other key's box stays as it was
    }
    say(app, deepgram, true, match (deepgram, app.get_running(), app.get_cleanup()) {
        (true, true, _) => "Saved, and it works. Press Ctrl + Win anywhere and talk.",
        (true, false, _) => "Saved, and it works.",
        (false, _, true) => "Saved, and it works. Clean-up and styles are ready.",
        (false, _, false) => "Saved, and it works. Styles are ready. Clean-up is off, you can switch it on below.",
    });
}

fn say(app: &App, deepgram: bool, good: bool, what: &str) {
    if deepgram {
        app.set_dg_ok(good);
        app.set_dg_msg(what.into());
    } else {
        app.set_groq_ok(good);
        app.set_groq_msg(what.into());
    }
}

fn busy(app: &App, deepgram: bool, yes: bool) {
    if deepgram { app.set_dg_busy(yes) } else { app.set_groq_busy(yes) }
}

fn draft_is(app: &App, deepgram: bool, text: &str) {
    if deepgram { app.set_dg_draft(text.into()) } else { app.set_groq_draft(text.into()) }
}

const WAIT: Duration = Duration::from_secs(8);

/// Why a key was not taken.
enum No {
    /// the key itself is wrong
    Wrong(String),
    /// nobody could say
    Later(String),
}

fn check_key(deepgram: bool, key: &str) -> Result<(), No> {
    let (service, url, scheme) =
        if deepgram { ("Deepgram", "https://api.deepgram.com/v1/projects", "Token") } else { ("Groq", "https://api.groq.com/openai/v1/models", "Bearer") };
    match ureq::get(url).timeout(WAIT).set("Authorization", &format!("{scheme} {key}")).call() {
        Ok(_) => Ok(()),
        Err(ureq::Error::Status(401 | 403, _)) => Err(No::Wrong(format!("{service} does not know this key. Copy the whole key again."))),
        Err(ureq::Error::Status(code, _)) => Err(No::Later(format!("{service} has a problem right now (it answered {code}). Try again in a minute."))),
        Err(_) => Err(No::Later(format!("{service} did not answer. Check your internet and try again."))),
    }
}

/// The licences of everything Sondar is built with, as a text file: whatever opens text files opens it.
fn licences() {
    let file = std::env::temp_dir().join("Sondar licences.txt");
    if std::fs::write(&file, include_str!("../assets/notices.txt")).is_ok() {
        window::go(file.display().to_string());
    }
}

// ------------------------------------------------------------------ usage

/// Today's uses, from the last answer Groq gave: asking for them would take one.
fn show_groq(app: &App) {
    let u = util::load_json("groq-usage.json");
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let age = now.saturating_sub(u["at"].as_u64().unwrap_or(0));
    let (text, when) = match (u["left"].as_i64(), u["limit"].as_i64()) {
        _ if util::key("groq").is_empty() => ("no key yet".into(), String::new()),
        (Some(left @ 0..), Some(limit @ 1..)) if age < 86_400 => {
            let what = if u["model"].as_str().unwrap_or("").contains("120b") {
                ". A clean-up or a style takes one use, sometimes more."
            } else {
                ", for Groq's second model. Sondar asks it when the first one cannot answer."
            };
            (format!("{} of {} daily uses left", grouped(left as usize), grouped(limit as usize)), as_of(age) + what)
        }
        _ => ("not used in the last 24 hours".into(), String::new()),
    };
    app.set_groq_left(text.into());
    app.set_groq_when(when.into());
}

/// The time it was `age` seconds ago, within the last day.
fn as_of(age: u64) -> String {
    let (.., h, m) = history::now();
    let at = (h * 60 + m) as i64 - (age / 60) as i64;
    let day = if at < 0 { "yesterday " } else { "" };
    let at = at.rem_euclid(24 * 60);
    format!("As of {day}{:02}:{:02}", at / 60, at % 60)
}

thread_local! {
    /// the key whose credit is on the page, and since when
    static ASKED: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
}

/// Asks Deepgram what is left on the account: only when you open this page, and at most once a minute.
fn see_balance(app: &App) {
    let key = util::key("deepgram");
    if key.is_empty() {
        app.set_balance("no key yet".into());
        app.set_balance_note("Add one in Settings.".into());
        return;
    }
    if ASKED.with_borrow(|a| a.as_ref().is_some_and(|(k, at)| *k == key && at.elapsed() < Duration::from_secs(60))) {
        return;
    }
    ASKED.set(Some((key.clone(), Instant::now())));
    app.set_balance("asking for your credit".into());
    app.set_balance_note("This can take a few seconds.".into());
    thread::spawn(move || {
        let answer = balance(&key);
        window::later(move || page(|a| {
            if ASKED.with_borrow(|now| now.as_ref().is_none_or(|(k, _)| *k != key)) {
                return; // there is another key by now
            }
            let (text, note) = answer.unwrap_or_else(|| {
                ASKED.take(); // the next time you come here it tries again
                ("the credit could not be read".into(), "Check your internet, then open this page again.")
            });
            a.set_balance(text.into());
            a.set_balance_note(if note.is_empty() { as_of(0) + "." } else { note.into() }.into());
        }));
    });
}

/// None: no answer. No second line: this was the credit a moment ago.
fn balance(key: &str) -> Option<(String, &'static str)> {
    let hidden = Some(("your key can't show the credit".into(), "You can see it on Deepgram's page."));
    let refused = |code| match code {
        401 => Some(("this key is refused".into(), "Put a new one in Settings.")),
        403 => hidden.clone(),
        _ => None,
    };
    let ask = |url: &str| match ureq::get(url).timeout(WAIT).set("Authorization", &format!("Token {key}")).call() {
        Ok(r) => Ok(r.into_string().ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!(null))),
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(_) => Err(0),
    };
    let projects: serde_json::Value = match ask("https://api.deepgram.com/v1/projects") {
        Ok(v) => v,
        Err(code) => return refused(code),
    };
    let Some(id) = projects["projects"][0]["project_id"].as_str() else { return hidden };
    let v = match ask(&format!("https://api.deepgram.com/v1/projects/{id}/balances")) {
        Ok(v) => v,
        Err(code) => return refused(code),
    };
    let all = v["balances"].as_array().map(Vec::as_slice).unwrap_or_default();
    let amount: f64 = all.iter().filter_map(|b| b["amount"].as_f64()).sum();
    Some(match all.first().map(|b| b["units"].as_str().unwrap_or("usd")) {
        None => ("no credit on this account".into(), "You can see your plan on Deepgram's page."),
        Some(unit) if unit.eq_ignore_ascii_case("usd") => (format!("${amount:.2} left"), ""),
        Some(unit) => (format!("{amount:.0} {unit} left"), ""),
    })
}

// ------------------------------------------------------------------ the part that waits for the shortcut

fn show_memory(app: &App) {
    let waiting = background();
    let mb = |n: u64| if n == 0 { SharedString::new() } else { format!("{n} MB").into() };
    app.set_running(waiting.is_some());
    app.set_ram(mb(waiting.map_or(0, util::process_mb)));
    app.set_own_ram(mb(util::memory_mb()));
}

/// The process that waits for the shortcut, found by its tray icon.
fn background() -> Option<u32> {
    let mut id = 0;
    unsafe {
        let tray = FindWindowW(crate::tray::wide(crate::tray::CLASS).as_ptr(), std::ptr::null());
        if !tray.is_null() {
            GetWindowThreadProcessId(tray, &mut id);
        }
    }
    (id != 0).then_some(id)
}

fn start_sondar() {
    if window::pretend(|p| p.opened.push("Sondar".into())).is_some() {
        return;
    }
    if let Ok(me) = std::env::current_exe() {
        let _ = std::process::Command::new(me).arg("--background").spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(day: i64, text: &str) -> Entry {
        Entry { day, time: "09:05".into(), text: text.into(), note: String::new() }
    }

    #[test]
    fn times_and_numbers_read_well() {
        let today = history::days(2027, 1, 3); // a Sunday
        let at = |day| when(&entry(day, ""), today);
        assert_eq!((at(today), at(today - 1), at(today - 2)), ("09:05".into(), "Yesterday 09:05".into(), "Fri 09:05".into()));
        assert_eq!((at(today - 6), at(today - 7)), ("Mon 09:05".into(), "27 Dec 2026".into()));
        assert_eq!(when(&entry(history::days(2027, 3, 1), ""), history::days(2027, 3, 20)), "1 Mar 09:05");
        assert_eq!((grouped(0), grouped(999), grouped(1000), grouped(1234567)), ("0".into(), "999".into(), "1,000".into(), "1,234,567".into()));
        assert_eq!((brief(0), brief(999), brief(1000), brief(12345)), ("".into(), "999".into(), "1.0k".into(), "12.3k".into()));
        assert_eq!((typing_saved(20), typing_saved(3214)), (String::new(), "59 min of typing saved".into()));
        assert_eq!((spoken(0.0), spoken(20.0), spoken(7200.0), spoken(36855.0)), ("0 min".into(), "Less than a minute".into(), "2 h".into(), "10 h 14 min".into()));
        assert_eq!(note("another voice left out: tea"), "Another voice left out: tea");
        assert_eq!((masked(""), masked("short"), masked("gsk_abcdefghijkx7Q")), ("".into(), "••••••".into(), "gsk_••••••x7Q".into()));
    }

    #[test]
    fn long_texts_are_cut_after_a_word() {
        assert_eq!(beginning(&"word ".repeat(46)), None);
        let cut = beginning(&"word, ".repeat(60)).unwrap();
        assert!(cut.ends_with("word…") && cut.chars().count() < 222, "{cut}");
        assert_eq!(beginning("Goal\n- one\n- two\n\nMore\n- three").unwrap(), "Goal\n- one\n- two…");
        assert!(beginning(&"ऊ".repeat(500)).unwrap().chars().count() == 221); // no space anywhere, and three bytes a letter
    }

    /// A dashboard on invented files, not on the screen.
    fn open(name: &str, files: &[(&str, &str)]) -> (App, std::rc::Rc<Win>, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        std::env::set_var("SONDAR_HOME", &dir);
        NEWEST.set(None);
        window::PRETEND.set(Some(Default::default()));
        let (app, canvas) = window::load(App::new).unwrap();
        start(&app);
        let win = Win::new(Ui::Main(app.clone_strong()), canvas, None);
        play(&win, "size 900 620 1");
        (app, win, dir)
    }

    fn play(win: &Win, steps: &str) {
        window::play(win, &steps.replace(';', "\n"), Path::new("."), |what, rest| match what {
            "page" => page(|a| a.invoke_open(rest.parse().unwrap())),
            _ => panic!("{what} {rest}"),
        });
    }

    fn setting(name: &str) -> serde_json::Value {
        util::load_json("settings.json")[name].clone()
    }

    #[test]
    fn everything_works_from_the_keyboard() {
        let key = r#"{"deepgram": "0123456789abcdef0123456789abcdef", "groq": "gsk_0123456789abcdefghij"}"#;
        let (app, win, dir) = open("keyboard", &[("keys.json", key), ("settings.json", r#"{"words": ["Shimla"]}"#)]);
        assert_eq!(app.get_page(), 0);
        // Tab walks through the pages at the left, Enter and Space press
        play(&win, "key tab;key tab;key enter");
        assert_eq!(app.get_page(), 1);
        play(&win, "key tab;key space");
        assert_eq!(app.get_page(), 2);
        play(&win, "key shift+tab;key shift+tab;key enter");
        assert_eq!(app.get_page(), 0);

        // the dictionary: letters, an emoji in its two halves, copy and paste, and Enter to add
        play(&win, "page 3;click 400 170;type Smile 😀;key enter");
        assert_eq!((app.get_draft().as_str(), setting("words")), ("", json!(["Smile 😀", "Shimla"])));
        play(&win, "type shimla;key enter");
        assert_eq!((app.get_draft().as_str(), app.get_word_msg().as_str()), ("shimla", "shimla is already here."));
        play(&win, "key ctrl+a;key ctrl+x");
        assert_eq!((app.get_draft().as_str(), window::clipboard().unwrap().as_str()), ("", "shimla"));
        play(&win, "clip Sondar, Kubernetes;key ctrl+v;key enter");
        assert_eq!(setting("words"), json!(["Kubernetes", "Sondar", "Smile 😀", "Shimla"]));

        // a style of your own: what is wrong is said
        play(&win, "page 2");
        app.invoke_pick_style("prompt".into());
        assert_eq!((setting("mode"), app.get_style_name().as_str()), (json!("prompt"), "Prompt"));
        // Home and Styles say the same about a style, and it follows the language you speak
        assert_eq!(app.get_style_note(), app.get_prompt_for());
        assert!(!app.get_formal_for().contains("Hindi"));
        app.invoke_set_text("speak".into(), "hinglish".into());
        assert!(app.get_formal_for().contains("Hindi"));
        app.set_making(true);
        app.set_d_name("Formal".into());
        assert!(!app.invoke_save_style() && app.get_style_error().contains("itself"));
        app.set_d_name("LinkedIn".into());
        app.set_d_rules("x".repeat(601).into());
        assert!(!app.invoke_save_style() && app.get_style_error().contains("601"));
        app.set_d_rules("Short and friendly.".into());
        assert!(app.invoke_save_style());
        assert_eq!((setting("mode"), app.get_my_styles().row_count()), (json!("u:LinkedIn"), 1));
        app.set_editing("".into()); // a second one with the same name
        app.set_d_name("linkedin".into());
        assert!(!app.invoke_save_style() && app.get_style_error().contains("already"));
        assert!(app.invoke_back() && !app.get_making());
        app.invoke_delete_style("LinkedIn".into());
        assert_eq!((setting("mode"), setting("styles")), (json!("formal"), json!([])));

        // links open after the click, and only once
        app.invoke_go(PAGE.into());
        assert_eq!(window::pretend(|p| p.opened.clone()).unwrap(), [PAGE]);
        end(dir);
    }

    #[test]
    fn esc_closes_one_thing_at_a_time() {
        let key = r#"{"deepgram": "0123456789abcdef0123456789abcdef", "groq": "gsk_0123456789abcdefghij"}"#;
        let (app, win, dir) = open("esc", &[("keys.json", key)]);
        let closed = || window::pretend(|p| p.closed).unwrap();
        let tabs = |n: usize| play(&win, &vec!["key tab"; n].join(";"));
        history::remember("one", "", "");
        look();

        // the question before the history is deleted: it starts on Cancel, and Esc is the same
        play(&win, "page 1");
        tabs(8);
        play(&win, "key enter");
        assert_eq!(app.get_asking(), "history");
        play(&win, "key esc");
        assert!(app.get_asking().is_empty() && !closed());
        play(&win, "key enter"); // the keyboard is back on the button
        assert_eq!(app.get_asking(), "history");
        play(&win, "key enter");
        assert!(app.get_asking().is_empty() && app.get_history().row_count() == 1);

        // a style: first out of the box you write in, then the form
        play(&win, "page 2");
        tabs(10);
        play(&win, "key enter;type LinkedIn");
        assert!(app.get_making() && app.get_d_name() == "LinkedIn");
        play(&win, "key esc");
        assert!(app.get_making());
        play(&win, "key esc");
        assert!(!app.get_making() && !closed());
        play(&win, "key enter"); // what you had begun is still there
        assert!(app.get_making() && app.get_d_name() == "LinkedIn");
        play(&win, "key tab;type Short and friendly.;key tab;key tab;key space");
        assert_eq!((app.get_making(), setting("mode")), (false, json!("u:LinkedIn")));
        play(&win, "key enter"); // on its Edit button
        assert!(app.get_making() && app.get_editing() == "LinkedIn");
        play(&win, "key esc;key esc;key tab;key enter");
        assert_eq!(app.get_asking(), "style LinkedIn");
        play(&win, "key tab;key enter");
        assert_eq!((setting("mode"), setting("styles")), (json!("formal"), json!([])));
        play(&win, "key enter"); // and then on "Create your own style", empty again: the last one was saved
        assert!(app.get_making() && app.get_d_name().is_empty() && app.get_d_rules().is_empty());

        // another key: Cancel while it is being checked means that it is not taken
        play(&win, "page 4");
        app.set_replacing("groq".into());
        key_checked(&app, false, "gsk_another0123456789", Err(No::Wrong("Groq does not know this key.".into())));
        assert_eq!((app.get_replacing().as_str(), app.get_groq_msg().as_str()), ("groq", "Groq does not know this key."));
        play(&win, "key esc;key esc"); // out of the box you write in, then the box itself
        assert!(app.get_replacing().is_empty() && !closed());
        key_checked(&app, false, "gsk_another0123456789", Ok(()));
        assert!(app.get_groq_saved().ends_with("hij"));

        play(&win, "key esc");
        assert!(closed());
        end(dir);
    }

    #[test]
    fn keys_are_checked_before_they_are_sent() {
        let (app, win, dir) = open("keys", &[]);
        assert_eq!((app.get_page(), app.get_welcome()), (SETTINGS, true)); // no key yet
        app.invoke_save_key("deepgram".into());
        assert_eq!(app.get_dg_msg(), "Copy your key first, then press Paste.");
        for (which, key, says) in [("deepgram", "gsk_0123456789abcdefghij", "Groq box"), ("groq", "0123456789abcdef0123456789", "gsk_"), ("groq", "two words here", "look like a key")] {
            play(&win, &format!("clip {key}"));
            app.invoke_save_key(which.into());
            let said = if which == "groq" { app.get_groq_msg() } else { app.get_dg_msg() };
            assert!(said.contains(says) && !app.get_dg_busy() && !app.get_groq_busy(), "{which}: {said}");
        }
        assert!(app.get_dg_saved().is_empty() && !dir.join("keys.json").exists());
        end(dir);
    }

    #[test]
    fn history_stays_in_place_while_you_dictate() {
        let (app, win, dir) = open("history", &[("keys.json", r#"{"deepgram": "0123456789abcdef0123456789abcdef"}"#)]);
        let long = "one two three four five ".repeat(20);
        for i in 0..60 {
            history::remember(&if i % 9 == 0 { long.clone() } else { format!("number {i}") }, "", if i == 58 { "cancelled" } else { "" });
        }
        look();
        play(&win, "page 1");
        assert_eq!((app.get_history().row_count(), app.get_recent().row_count()), (60, 3));
        assert_eq!(app.get_history().row_data(1).unwrap().note, "Cancelled, so it was not pasted.");
        // the arrow keys: to the end and back, Space opens a long one, Enter copies it
        app.set_open_row(5);
        history::remember("a new one", "", "");
        look();
        assert_eq!((app.get_history().row_count(), app.get_open_row()), (61, 6));
        assert!(app.invoke_copy(0) && window::clipboard().unwrap() == "a new one");
        app.invoke_clear_history();
        assert_eq!((app.get_history().row_count(), app.get_open_row()), (0, -1));
        end(dir);
    }

    /// What is drawn piece by piece must be the same as drawing all of it.
    #[test]
    fn small_changes_draw_the_whole_truth() {
        let key = r#"{"deepgram": "0123456789abcdef0123456789abcdef"}"#;
        let (app, win, dir) = open("pieces", &[("keys.json", key)]);
        for i in 0..30 {
            history::remember(&format!("number {i}"), "", "");
        }
        look();
        for steps in ["dark", "size 900 620 1.5", "move 90 60", "move 90 95", "click 90 95;wait 300", "wheel 500 400 -200;wait 300", "key tab;key tab", "size 720 460 1", "page 3;click 400 170",
            "type abc;wait 700", "page 4;wheel 500 300 -900;wait 400", "light;wait 200", "key tab;key tab;key tab;wait 200", "page 0;move 500 420;wait 200"] {
            play(&win, steps);
            let piece = win.pixels.borrow().clone();
            win.draw_all();
            let all = win.pixels.borrow();
            let wrong = piece.iter().zip(all.iter()).filter(|(a, b)| a != b).count();
            assert!(piece.len() == all.len() && wrong == 0, "{steps}: {wrong} of {} points are old", all.len());
        }
        drop(app);
        end(dir);
    }

    fn end(dir: std::path::PathBuf) {
        window::PRETEND.set(None);
        std::env::remove_var("SONDAR_HOME");
        let _ = std::fs::remove_dir_all(dir);
    }
}

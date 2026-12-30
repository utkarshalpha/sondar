//! The pill: a small black bar above the taskbar that says what Sondar is doing. Never takes focus.
//! Shapes come from a little maths and letters from plain Windows calls, so no drawing library is loaded.
//! A per-pixel-alpha layered window on its own thread; other threads call `show`, `live`, `trouble` and `report`.
//!
//! One set of rules for every state: 32 high, the same room left and right of what you see, one text size,
//! whole pixels only. A message that stays longer than a blink has an X with a ring that empties.
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::tray::wide;

// ------------------------------------------------------------------ what the pill shows

/// What a button on the pill does.
#[derive(Clone)]
pub enum Act {
    /// a page of Sondar's own window
    Open(i32),
    MicSettings,
    SoundSettings,
    Copy(String),
    Close,
    /// do not wait for the internet, see `leave`
    Leave,
}

#[derive(Clone)]
pub enum State {
    Hidden,
    /// `style`: the style it will be written in, shown in blue
    Listening { style: Option<String> },
    Writing { style: Option<String> },
    Say(Msg),
}

/// A message: what happened in white, what to do about it in grey, maybe a button, and how long it stays.
#[derive(Clone)]
pub struct Msg {
    text: String,
    more: String,
    style: Option<String>,
    problem: bool,
    button: Option<(&'static str, Act)>,
    secs: f32,
}

/// A message that leaves by itself after a second. The real ones are all in messages.rs.
pub fn say(text: &str, more: &str) -> Msg {
    Msg { text: text.into(), more: more.into(), style: None, problem: false, button: None, secs: 1.1 }
}

impl Msg {
    /// Something needs you: a red dot in front.
    pub fn problem(mut self) -> Msg {
        self.problem = true;
        self
    }
    pub fn style(mut self, s: Option<String>) -> Msg {
        self.style = s;
        self
    }
    pub fn button(mut self, label: &'static str, act: Act) -> Msg {
        self.button = Some((label, act));
        self
    }
    /// Stays this many seconds, with an X to close it sooner.
    pub fn stay(mut self, secs: f32) -> Msg {
        self.secs = secs;
        self
    }
    fn closable(&self) -> bool {
        self.secs >= 2.0
    }
    pub fn show(self) {
        self.note();
        show(State::Say(self));
    }
    /// For the log: which message, never your words or what you called a style.
    fn note(&self) {
        crate::util::log(&format!("pill: {}", self.text.split(", not in ").next().unwrap_or("")));
    }
    /// For tests: everything it says.
    pub fn line(&self) -> String {
        let style = self.style.as_deref().map(|s| format!(" <{s}>")).unwrap_or_default();
        let button = self.button.as_ref().map(|(b, _)| format!(" [{b}]")).unwrap_or_default();
        format!("{} | {}{style}{button}", self.text, self.more)
    }
}

struct Shared {
    state: State,
    live: String,
    /// the link is down: why, in a few words
    trouble: Option<&'static str>,
    /// what you have said cannot go out: there is no internet, and Sondar waits for it
    waiting: bool,
    /// counts the recordings: a late word of the last one must never show up in the next
    turn: u64,
    /// messages that wait until you have finished speaking, or are back
    next: Vec<Msg>,
    /// the PC is locked or asleep: nobody would see a message
    away: bool,
    since: Instant,
    serial: u64,
}

/// Beside "No internet". The recording has paused, or you have stopped and it cannot be written yet. The pill stays open
/// and goes on by itself when the internet is back.
pub const WAITS: &str = "waiting";
/// It is back: the microphone is on again and you can go on.
pub const BACK: &str = "Reconnected";

impl Shared {
    /// What is wrong, if the pill shows it. After you have stopped only the internet matters: nothing can be written then.
    fn wrong(&self) -> Option<&'static str> {
        match self.state {
            State::Writing { .. } => (self.waiting || self.trouble == Some(WAITS)).then_some(WAITS),
            _ => self.trouble,
        }
    }

    /// Esc closes a message with an X, and ends the wait for the internet. (While you record, Esc cancels: hook.rs.)
    fn for_esc(&self) {
        let yes = match &self.state {
            State::Say(m) => m.closable(),
            State::Writing { .. } => self.wrong().is_some(),
            _ => false,
        };
        MESSAGE.store(yes, Ordering::SeqCst);
    }

    /// Hidden means: the next message that waits, if there is one.
    fn set(&mut self, s: State) {
        self.state = match s {
            State::Say(m) if self.away => {
                self.next.extend(m.closable().then_some(m));
                State::Hidden
            }
            State::Hidden if !self.next.is_empty() && !self.away => State::Say(self.next.remove(0)),
            s => s,
        };
        self.since = Instant::now();
        self.serial += 1;
        self.for_esc();
    }
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static HWND_PILL: AtomicIsize = AtomicIsize::new(0);
/// Settings > Show words in the pill. Off: only the bars while you speak, "Writing" after.
static WORDS: AtomicBool = AtomicBool::new(true);
/// Something with an X is up: Esc closes it.
static MESSAGE: AtomicBool = AtomicBool::new(false);
const WM_PILL: u32 = WM_APP + 10;

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| Shared { state: State::Hidden, live: String::new(), trouble: None, waiting: false, turn: 0, next: Vec::new(), away: false, since: Instant::now(), serial: 0 });
    f(s)
}

/// Shows a state. Returns the number of the recording it belongs to: `live` and `trouble` want it back.
pub fn show(s: State) -> u64 {
    let new = matches!(s, State::Listening { .. });
    if new {
        // read once per recording: Settings runs as its own window and writes the file
        WORDS.store(crate::util::load_json("settings.json")["pill_words"].as_bool().unwrap_or(true), Ordering::Relaxed);
    }
    let turn = with(|sh| {
        if new {
            sh.live.clear();
            sh.trouble = None;
            sh.turn += 1;
        }
        sh.set(s);
        sh.turn
    });
    let h = HWND_PILL.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_PILL, 0, 0) };
    }
    turn
}

/// The words heard so far (the pill redraws them on its next frame).
pub fn live(turn: u64, t: &str) {
    with(|sh| if sh.turn == turn { sh.live = t.to_string() });
}

/// Shift came a moment after the other two keys: the name of your style appears.
pub fn style(turn: u64, name: String) {
    with(|sh| match &mut sh.state {
        State::Listening { style } if sh.turn == turn => *style = Some(name),
        _ => {}
    });
}

/// The recording is taken back without a word. The one before it may still be being written.
pub fn undo() {
    show(if crate::writer::pending() > 0 { State::Writing { style: None } } else { State::Hidden });
}

/// The PC is locked or asleep: what there is to say waits until you are back.
pub fn away(yes: bool) {
    let now = with(|sh| {
        sh.away = yes;
        sh.state.clone()
    });
    if matches!(now, State::Hidden | State::Say(_)) {
        show(now); // a message goes back in line, or the first one in line comes out
    }
}

/// The live link is down (why, in a few words) or back: the pill says so, recording goes on either way.
pub fn trouble(turn: u64, why: Option<&'static str>) {
    with(|sh| {
        if sh.turn == turn {
            sh.trouble = why;
            sh.for_esc();
        }
    });
}

/// There is no internet, and what you have said waits for it (true), or it does not wait any longer.
pub fn waiting(yes: bool) {
    with(|sh| {
        sh.waiting = yes;
        if !yes && !matches!(sh.state, State::Listening { .. }) {
            sh.trouble = None;
        }
        sh.for_esc();
    });
}

/// Does the pill say that it waits for the internet?
pub fn offline() -> bool {
    with(|sh| matches!(sh.state, State::Listening { .. } | State::Writing { .. }) && sh.wrong() == Some(WAITS))
}

/// The X while it waits. In the middle of a recording it is the same as Esc: cancelled. After you have stopped the pill
/// closes, and the recording goes out later by itself.
pub fn leave() {
    if with(|sh| matches!(sh.state, State::Listening { .. })) {
        crate::hook::idle();
        return crate::hook::send(crate::Event::Cancel);
    }
    crate::writer::give_up();
    waiting(false);
    show(State::Hidden);
}

/// What became of something you said. While you are speaking again, or the next one is still being written, a plain
/// "Pasted" would only be in the way; anything you may want to act on waits until there is room.
pub fn report(m: Msg) {
    let busy = crate::writer::pending() > 0 || with(|sh| matches!(sh.state, State::Listening { .. }));
    if !busy {
        m.show();
    } else if m.closable() {
        m.note();
        with(|sh| {
            sh.next.retain(|x| x.text != m.text); // the same thing twice helps nobody
            sh.next.push(m);
        });
    }
}

/// A dictation came to nothing (a tap by mistake): the pill closes, unless it already shows something else.
pub fn nothing_more() {
    if crate::writer::pending() == 0 && with(|sh| matches!(sh.state, State::Writing { .. })) {
        show(State::Hidden);
    }
}

/// For tests: what the pill says now, and what waits behind it.
pub fn said() -> String {
    with(|sh| {
        let now = match &sh.state {
            State::Hidden => "hidden".to_string(),
            State::Listening { .. } | State::Writing { .. } if sh.wrong() == Some(WAITS) => format!("No internet | {WAITS}"),
            State::Listening { .. } => "listening".into(),
            State::Writing { .. } => "writing".into(),
            State::Say(m) => m.line(),
        };
        std::iter::once(now).chain(sh.next.iter().map(Msg::line)).collect::<Vec<_>>().join("\nthen: ")
    })
}

/// Is a message with an X showing? Then Esc closes it.
pub fn message_open() -> bool {
    MESSAGE.load(Ordering::SeqCst)
}

pub fn close_message() {
    if offline() {
        leave();
    } else if message_open() {
        show(State::Hidden);
    }
}

// ------------------------------------------------------------------ colours and sizes (at 100% screen scale)

// solid ink in light and dark alike, so the desktop never shows through; Sondar blue only where something is alive
const BG: u32 = 0xFF111216;
const EDGE: u32 = 0x1AFFFFFF;
const INK: u32 = 0xFFFFFFFF;
const DIM: u32 = 0x8CFFFFFF;
const BLUE: u32 = 0xFF4C8DFF;
const RED: u32 = 0xFFE5484D;
const GHOST: u32 = 0x1FFFFFFF;

const HIGH: f32 = 32.0;
/// the blank left and right of what you see
const ROOM: f32 = 14.0;
/// how wide your words may get: about five of them
const WORDS_W: f32 = 165.0;
// No shadow: on a light window the black pill stands out by itself, on a dark one its thin light edge does it, and a
// shadow's see-through pixels would swallow clicks meant for your app.

fn alpha(c: u32, a: f32) -> u32 {
    (((c >> 24) as f32 * a.clamp(0.0, 1.0)).round() as u32) << 24 | (c & 0x00FF_FFFF)
}

// ------------------------------------------------------------------ drawing: a picture, shapes, letters

#[derive(Clone, Copy, Default)]
struct Area {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Area {
    fn has(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// A picture in memory that Windows can draw into too. Starts empty.
struct Sheet {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    px: *mut u32,
    w: i32,
    h: i32,
}

impl Sheet {
    fn new(w: i32, h: i32) -> Option<Sheet> {
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h; // top row first
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits = std::ptr::null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            if bmp.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bmp);
            Some(Sheet { dc, bmp, old, px: bits as *mut u32, w, h })
        }
    }
    fn px(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.px, (self.w * self.h) as usize) }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

/// The letters at one screen scale. The same Windows font measures and draws them, so a width is always what you
/// see. (The old drawing library said up to a whole letter too much: that was the blank at the end of the pill.)
struct Fonts {
    scale: f32,
    /// One pixel of the same kind as the pill's sheets. On any other kind Windows spaces the letters differently: measured
    /// there, long lines came out too short and lost half of their last letter.
    ruler: Sheet,
    old: HGDIOBJ,
    regular: HFONT,
    semibold: HFONT,
    /// from the middle of the pill down to the line the letters stand on
    base: f32,
}

impl Fonts {
    fn new(scale: f32) -> Option<Fonts> {
        let ruler = Sheet::new(1, 1)?;
        let size = (13.0 * scale).round();
        // 6 = ClearType with its natural letter spacing; `text` turns its colours into plain smoothing
        let font = |face: &str, weight: i32| unsafe { CreateFontW(-(size as i32), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 6, 0, wide(face).as_ptr()) };
        let (regular, semibold) = (font("Segoe UI", 400), font("Segoe UI Semibold", 600));
        let old = unsafe { SelectObject(ruler.dc, regular) };
        Some(Fonts { scale, ruler, old, regular, semibold, base: (size * 0.35).round() })
    }
    fn width(&self, s: &str, bold: bool) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut z = SIZE { cx: 0, cy: 0 };
        unsafe {
            SelectObject(self.ruler.dc, if bold { self.semibold } else { self.regular });
            GetTextExtentPoint32W(self.ruler.dc, w.as_ptr(), w.len() as i32, &mut z);
        }
        z.cx as f32
    }
    /// `s`, cut short with … when it is wider than `max`.
    fn fit(&self, s: &str, max: f32) -> String {
        if self.width(s, false) <= max {
            return s.to_string();
        }
        let mut t: Vec<char> = s.chars().collect();
        while t.pop().is_some() && self.width(&format!("{}…", t.iter().collect::<String>()), false) > max {}
        format!("{}…", t.iter().collect::<String>().trim_end())
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.ruler.dc, self.old);
            DeleteObject(self.regular);
            DeleteObject(self.semibold);
        }
    }
}

/// Lays a colour over one pixel, `cover` of it (0 to 1). Pixels hold colour already mixed with alpha, as Windows wants.
fn mix(px: &mut u32, color: u32, cover: f32) {
    let a = ((color >> 24) as f32 * cover.clamp(0.0, 1.0) + 0.5) as u32;
    if a == 0 {
        return;
    }
    let d = *px;
    let ch = |sh: u32, c: u32| ((c * a + (d >> sh & 255) * (255 - a) + 127) / 255) << sh;
    *px = ch(24, 255) | ch(16, color >> 16 & 255) | ch(8, color >> 8 & 255) | ch(0, color & 255);
}

fn len(x: f32, y: f32) -> f32 {
    (x * x + y * y).sqrt()
}

/// How far a point is from the edge of a box with round corners; below 0 is inside.
fn box_edge(x: f32, y: f32, b: Area, r: f32) -> f32 {
    let (qx, qy) = ((x - b.x - b.w / 2.0).abs() - b.w / 2.0 + r, (y - b.y - b.h / 2.0).abs() - b.h / 2.0 + r);
    len(qx.max(0.0), qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// How far a point is from a line between two points.
fn line_edge(x: f32, y: f32, (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    len(x - ax - t * dx, y - ay - t * dy)
}

/// How far a point is from a ring around 0,0 that starts at the top and goes `part` of the way round (0 to 1).
fn ring_edge(x: f32, y: f32, r: f32, part: f32) -> f32 {
    let end = part * std::f32::consts::TAU;
    if x.atan2(-y).rem_euclid(std::f32::consts::TAU) <= end {
        return (len(x, y) - r).abs();
    }
    len(x, y + r).min(len(x - r * end.sin(), y + r * end.cos()))
}

/// Distance from an edge to how much of the pixel is covered: edges come out smooth.
fn smooth(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

struct Canvas {
    pic: Sheet,
    ink: Sheet,
}

impl Canvas {
    /// Fills a shape inside `a`. `cover` says how much of the pixel at a point belongs to it.
    fn paint(&mut self, a: Area, color: u32, cover: impl Fn(f32, f32) -> f32) {
        let (w, h) = (self.pic.w, self.pic.h);
        let (x0, x1) = (((a.x - 1.0).floor() as i32).max(0), ((a.x + a.w + 1.0).ceil() as i32).min(w));
        let (y0, y1) = (((a.y - 1.0).floor() as i32).max(0), ((a.y + a.h + 1.0).ceil() as i32).min(h));
        let px = self.pic.px();
        for y in y0..y1 {
            for x in x0..x1 {
                mix(&mut px[(y * w + x) as usize], color, cover(x as f32 + 0.5, y as f32 + 0.5));
            }
        }
    }
    /// One line of text from `x`, standing on `base`. Only what falls inside `clip` (left, right) is drawn.
    /// Windows draws the letters white on an empty sheet, then each pixel is mixed in with the colour at that spot.
    fn text(&mut self, f: &Fonts, s: &str, bold: bool, x: f32, base: f32, clip: (f32, f32), color: impl Fn(f32) -> u32) {
        let s: Vec<u16> = s.encode_utf16().collect();
        let (w, h) = (self.ink.w, self.ink.h);
        let (x0, x1) = ((clip.0 as i32).max(0), (clip.1 as i32).min(w));
        unsafe {
            let dc = self.ink.dc;
            SelectObject(dc, if bold { f.semibold } else { f.regular });
            SetTextAlign(dc, TA_BASELINE as _);
            SetBkMode(dc, TRANSPARENT as _);
            SetTextColor(dc, 0x00FF_FFFF);
            let r = RECT { left: x0, top: 0, right: x1, bottom: h };
            ExtTextOutW(dc, x as i32, base as i32, ETO_CLIPPED, &r, s.as_ptr(), s.len() as u32, std::ptr::null());
            GdiFlush();
        }
        let (pic, ink) = (self.pic.px(), self.ink.px());
        for y in 0..h {
            for x in x0..x1 {
                let i = (y * w + x) as usize;
                let v = std::mem::take(&mut ink[i]);
                if v & 0x00FF_FFFF != 0 {
                    mix(&mut pic[i], color(x as f32 + 0.5), ((v & 255) + (v >> 8 & 255) + (v >> 16 & 255)) as f32 / 765.0);
                }
            }
        }
    }
}

// ------------------------------------------------------------------ what is in the pill, and where

enum It {
    /// four bars that follow your voice; grey and at rest once the microphone is off
    Bars { on: bool },
    Text { s: String, color: u32, shine: bool },
    /// your words: never wider than WORDS_W, the newest at the right end
    Words { s: String, shine: bool },
    Dot,
    Button(&'static str, Act),
    /// the X, with a ring that shows how much time is left (1 to 0)
    Close(f32),
    /// the X, with a piece of the ring going round: nobody knows how long it takes
    Wait,
    Gap(f32),
}

/// The pill's content for a state, from left to right.
fn row(state: &State, live: &str, trouble: Option<&str>, age: f32) -> Vec<It> {
    let words = if WORDS.load(Ordering::Relaxed) { live.trim() } else { "" };
    let text = |s: &str, color: u32| It::Text { s: s.into(), color, shine: false };
    let mut v = Vec::new();
    let tag = |v: &mut Vec<It>, style: &Option<String>| {
        if let Some(s) = style {
            v.extend([It::Gap(10.0), It::Text { s: s.clone(), color: BLUE, shine: false }]);
        }
    };
    match state {
        State::Hidden => {}
        State::Listening { .. } | State::Writing { .. } if trouble == Some(WAITS) => {
            v.extend([It::Dot, It::Gap(8.0), text("No internet", INK), It::Gap(6.0), text(WAITS, DIM), It::Gap(10.0), It::Wait]);
        }
        State::Listening { style } => {
            v.push(It::Bars { on: true });
            if let Some(why) = trouble {
                v.extend([It::Gap(9.0), text(why, if why == BACK { INK } else { DIM })]);
            } else if !words.is_empty() {
                v.extend([It::Gap(9.0), It::Words { s: words.into(), shine: false }]);
            }
            tag(&mut v, style);
        }
        State::Writing { style } => {
            // the bars stay where they were, so your words do not jump the moment you stop
            v.extend([It::Bars { on: false }, It::Gap(9.0)]);
            v.push(match words {
                "" => It::Text { s: "Writing".into(), color: INK, shine: true },
                w => It::Words { s: w.into(), shine: true },
            });
            tag(&mut v, style);
        }
        State::Say(m) => {
            if m.problem {
                v.extend([It::Dot, It::Gap(8.0)]);
            }
            v.push(text(&m.text, INK));
            if !m.more.is_empty() {
                v.extend([It::Gap(6.0), text(&m.more, DIM)]);
            }
            tag(&mut v, &m.style);
            if let Some((label, act)) = &m.button {
                v.extend([It::Gap(12.0), It::Button(label, act.clone())]);
            }
            if m.closable() {
                v.extend([It::Gap(if m.button.is_some() { 6.0 } else { 10.0 }), It::Close((1.0 - age / m.secs).clamp(0.0, 1.0))]);
            }
        }
    }
    v
}

struct Drawn {
    c: Canvas,
    body: Area,
    buttons: Vec<(Area, Act)>,
}

/// Draws a state. `age`: seconds it has been up. `t`: a running clock for everything that moves. `mouse`: where it is.
#[allow(clippy::too_many_arguments)]
fn draw(state: &State, live: &str, trouble: Option<&str>, age: f32, level: f32, t: f32, mouse: (f32, f32), f: &Fonts) -> Option<Drawn> {
    let sc = f.scale;
    let px = |v: f32| (v * sc).round(); // whole pixels, so every gap is exact and every edge sharp
    let mut items = row(state, live, trouble, age);
    for it in &mut items {
        if let It::Text { s, color, .. } = it {
            *s = f.fit(s, px(if *color == BLUE { 120.0 } else { 300.0 })); // a style can have a long name
        }
    }
    let (bar, between) = (px(2.0), px(2.5));
    let widths: Vec<f32> = items
        .iter()
        .map(|it| match it {
            It::Bars { .. } => bar * 4.0 + between * 3.0,
            It::Text { s, .. } => f.width(s, false),
            It::Words { s, .. } => f.width(s, false).min(px(WORDS_W)),
            It::Dot => px(6.0),
            It::Button(s, _) => f.width(s, true) + px(10.0) * 2.0,
            It::Close(_) | It::Wait => px(22.0),
            It::Gap(g) => px(*g),
        })
        .collect();
    let h = px(HIGH);
    // round things sit in the round end with the same room above, below and beside them
    let right = match items.last()? {
        It::Button(..) => ((h - px(24.0)) / 2.0).round(),
        It::Close(_) | It::Wait => ((h - px(22.0)) / 2.0).round(),
        _ => px(ROOM),
    };
    let w = px(ROOM) + widths.iter().sum::<f32>() + right;
    let body = Area { x: 0.0, y: 0.0, w, h };
    let mut c = Canvas { pic: Sheet::new(w as i32, h as i32)?, ink: Sheet::new(w as i32, h as i32)? };

    // ---- body, a hairline around it
    c.paint(body, BG, |x, y| smooth(box_edge(x, y, body, h / 2.0)));
    let hair = sc.max(1.0) / 2.0;
    c.paint(body, EDGE, |x, y| smooth((box_edge(x, y, body, h / 2.0) + hair).abs() - hair));

    // ---- the row
    let mut buttons = Vec::new();
    let mut x = px(ROOM);
    let cy = h / 2.0;
    let base = (cy + f.base).round();
    for (it, &iw) in items.iter().zip(&widths) {
        // a soft light gliding over words that are being written
        let span = iw + 160.0 * sc;
        let light = x - span / 2.0 + (t * 0.9).fract() * 2.0 * span;
        let lit = |on: bool, at: f32| if on { 1.0 - 0.55 * ((at - light).abs() / (0.1 * span)).min(1.0) } else { 1.0 };
        match it {
            It::Bars { on } => {
                for b in 0..4 {
                    // each bar dances at its own speed, so speech looks alive, not a pulsing block
                    let i = b as f32;
                    let wave = 0.35 + 0.65 * (t * [11.0, 14.5, 12.5, 16.0][b] + i * 1.7).sin().abs();
                    let breath = 1.2 * ((t * 2.2 + i * 0.9).sin() + 1.0); // never flat dots when it is quiet
                    let tall = (4.0 + breath * (1.0 - level) + 16.0 * level * wave * [0.7, 1.0, 0.85, 0.6][b]) * sc;
                    let a = Area { x: x + i * (bar + between), y: cy - tall / 2.0, w: bar, h: tall };
                    c.paint(a, if *on { BLUE } else { 0x59FFFFFF }, |x, y| smooth(box_edge(x, y, a, bar / 2.0)));
                }
            }
            It::Text { s, color, shine } => c.text(f, s, false, x, base, (x - 1.0, x + iw + 1.0), |at| alpha(*color, lit(*shine, at))),
            It::Words { s, shine } => {
                // the newest word is always at the right end; older ones that no longer fit fade out on the left
                let over = (f.width(s, false) - iw).max(0.0);
                let from = if over > 0.0 { x - px(4.0) } else { x };
                let fade = |at: f32| if over > 0.0 { (at - from) / (18.0 * sc) } else { 1.0 };
                c.text(f, s, false, x - over, base, (from, x + iw + 1.0), |at| alpha(INK, lit(*shine, at) * fade(at).clamp(0.0, 1.0)));
            }
            It::Dot => {
                let a = Area { x, y: cy - iw / 2.0, w: iw, h: iw };
                c.paint(a, RED, |x, y| smooth(box_edge(x, y, a, iw / 2.0)));
            }
            It::Button(label, act) => {
                let a = Area { x, y: cy - px(24.0) / 2.0, w: iw, h: px(24.0) };
                c.paint(a, if a.has(mouse) { 0x3DFFFFFF } else { GHOST }, |x, y| smooth(box_edge(x, y, a, a.h / 2.0)));
                c.text(f, label, true, x + px(10.0), base, (x, x + iw), |_| INK);
                buttons.push((a, act.clone()));
            }
            It::Close(_) | It::Wait => {
                let (part, turn, act) = if let It::Close(left) = it { (*left, 0.0, Act::Close) } else { (0.3, t * 4.0, Act::Leave) };
                let (sin, cos) = turn.sin_cos();
                let (mx, r, k) = (x + iw / 2.0, iw / 2.0 - 1.5 * sc, 3.5 * sc);
                let a = Area { x, y: cy - iw / 2.0, w: iw, h: iw };
                // the whole end of the pill takes the click, not just the small X
                let target = Area { x: x - px(4.0), y: 0.0, w: w - x + px(4.0), h };
                c.paint(a, GHOST, |x, y| smooth((len(x - mx, y - cy) - r).abs() - sc));
                if part > 0.0 {
                    c.paint(a, BLUE, |x, y| {
                        let (x, y) = (x - mx, y - cy);
                        smooth(ring_edge(x * cos + y * sin, y * cos - x * sin, r, part) - sc)
                    });
                }
                c.paint(a, alpha(INK, if target.has(mouse) { 1.0 } else { 0.6 }), |x, y| {
                    let d = line_edge(x, y, (mx - k, cy - k), (mx + k, cy + k)).min(line_edge(x, y, (mx - k, cy + k), (mx + k, cy - k)));
                    smooth(d - 0.75 * sc)
                });
                buttons.push((target, act));
            }
            It::Gap(_) => {}
        }
        x += iw;
    }
    Some(Drawn { c, body, buttons })
}

// ------------------------------------------------------------------ the window (pill thread only)

struct Ui {
    vis: f32,
    target: f32,
    anchor: (i32, i32, f32), // centre x, bottom, scale
    body: Area,
    buttons: Vec<(Area, Act)>,
    level: f32,
    /// how loud this mic gets when you talk, learned as you speak: quiet laptop mics fill the bars too
    peak: f32,
    fonts: Option<Fonts>,
    t0: Instant,
    tick: Instant,
    serial: u64,
    /// what was on show, so it fades out whole instead of shrinking to a sliver
    last: Option<(State, String, Option<&'static str>, Instant)>,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

fn mouse_in(hwnd: HWND) -> (f32, f32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut p);
        ScreenToClient(hwnd, &mut p);
    }
    (p.x as f32, p.y as f32)
}

/// Draws the current state and hands it to Windows. False when there is nothing to show.
unsafe fn paint(hwnd: HWND, ui: &mut Ui) -> bool {
    let now = with(|sh| (sh.state.clone(), sh.live.clone(), sh.wrong(), sh.since));
    if !matches!(now.0, State::Hidden) {
        ui.last = Some(now);
    } else if ui.vis <= 0.0 {
        ui.last = None;
    }
    let Some((state, live, trouble, since)) = &ui.last else { return false };
    let sc = ui.anchor.2;
    if ui.fonts.as_ref().map(|f| f.scale) != Some(sc) {
        ui.fonts = Fonts::new(sc);
    }
    let Some(f) = &ui.fonts else { return false };
    let Some(d) = draw(state, live, *trouble, since.elapsed().as_secs_f32(), ui.level, ui.t0.elapsed().as_secs_f32(), mouse_in(hwnd), f) else { return false };
    // it comes up 4 px while it fades in
    let e = ui.vis * ui.vis * (3.0 - 2.0 * ui.vis);
    let (w, h) = (d.c.pic.w, d.c.pic.h);
    let pos = POINT { x: ui.anchor.0 - w / 2, y: ui.anchor.1 - h - (4.0 * sc) as i32 + ((1.0 - e) * 4.0 * sc) as i32 };
    let (size, src) = (SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (e * 255.0) as u8, AlphaFormat: 1 };
    UpdateLayeredWindow(hwnd, std::ptr::null_mut(), &pos, &size, d.c.pic.dc, &src, 0, &blend, ULW_ALPHA);
    ui.body = d.body;
    ui.buttons = d.buttons;
    true
}

/// On the screen you are working on, well above the taskbar and floating docks.
fn place(ui: &mut Ui) {
    unsafe {
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let (w, sc) = (mi.rcWork, dx as f32 / 96.0);
        ui.anchor = ((w.left + w.right) / 2, w.bottom - (48.0 * sc) as i32, sc);
    }
}

fn act(a: Act) {
    if let Act::Leave = a {
        return leave();
    }
    show(State::Hidden);
    let uri = match a {
        Act::Close | Act::Leave => return,
        Act::Open(page) => return crate::tray::open_dashboard(Some(page)),
        Act::Copy(t) => {
            return match crate::paste::copy(&t) {
                true => crate::messages::copied().show(),
                false => crate::messages::copy_failed().show(),
            }
        }
        Act::MicSettings => "ms-settings:privacy-microphone",
        Act::SoundSettings => "ms-settings:sound",
    };
    crate::util::open_link(uri);
}

fn hit(hwnd: HWND) -> Option<Act> {
    let at = mouse_in(hwnd);
    UI.with(|u| u.borrow().as_ref().and_then(|ui| ui.buttons.iter().find(|(r, _)| r.has(at)).map(|(_, a)| a.clone())))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return 3, // MA_NOACTIVATE: clicking never takes focus from your app
        WM_PILL => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    if with(|sh| !matches!(sh.state, State::Hidden)) {
                        if ui.vis <= 0.0 {
                            place(ui);
                            ui.last = None;
                            paint(hwnd, ui); // the new state, still see-through, before the window shows
                        }
                        ui.target = 1.0;
                        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    } else {
                        ui.target = 0.0;
                    }
                    ui.serial = with(|sh| sh.serial);
                    ui.tick = Instant::now();
                    SetTimer(hwnd, 1, 16, None);
                }
            });
            return 0;
        }
        WM_TIMER => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    // in over two frames (~32 ms), out over ~80 ms
                    // only move when not there yet: at rest it must stay exactly put (it used to blink 1.0 -> 0.8 -> 1.0)
                    if ui.target > ui.vis {
                        ui.vis = (ui.vis + 0.5).min(1.0);
                    } else if ui.target < ui.vis {
                        ui.vis = (ui.vis - 0.2).max(0.0);
                    }
                    // the bars follow your voice against your own mic's loudness, not a fixed number:
                    // the loudest recent sound sets full height (fading over a few seconds), room noise stays below the floor
                    let loud = crate::audio::LEVEL.load(Ordering::Relaxed) as f32;
                    ui.peak = (ui.peak * 0.99).max(loud).max(700.0);
                    let raw = ((loud - 120.0).max(0.0) / (ui.peak - 120.0)).min(1.0).sqrt();
                    ui.level = if raw > ui.level { ui.level * 0.2 + raw * 0.8 } else { ui.level * 0.7 + raw * 0.3 };
                    // a message leaves by itself, but never while the mouse rests on it: you may still be reading
                    let dt = ui.tick.elapsed();
                    ui.tick = Instant::now();
                    let over = ui.body.has(mouse_in(hwnd));
                    let st = with(|sh| {
                        if over && sh.serial == ui.serial && matches!(&sh.state, State::Say(m) if m.closable()) {
                            sh.since += dt;
                        }
                        if matches!(&sh.state, State::Say(m) if sh.since.elapsed().as_secs_f32() > m.secs) && sh.serial == ui.serial {
                            sh.set(State::Hidden);
                            ui.serial = sh.serial;
                            ui.target = if matches!(sh.state, State::Hidden) { 0.0 } else { 1.0 };
                        }
                        sh.state.clone()
                    });
                    let drawn = paint(hwnd, ui);
                    let moving = match &st {
                        State::Listening { .. } | State::Writing { .. } => true,
                        State::Say(m) => m.closable(), // its ring empties
                        State::Hidden => false,
                    };
                    if ui.vis <= 0.0 && ui.target <= 0.0 || !drawn {
                        ShowWindow(hwnd, SW_HIDE);
                        KillTimer(hwnd, 1);
                    } else if ui.vis != ui.target {
                        SetTimer(hwnd, 1, 16, None); // opening or closing: every frame
                    } else {
                        SetTimer(hwnd, 1, if moving { 33 } else { 100 }, None);
                    }
                }
            });
            return 0;
        }
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(std::ptr::null_mut(), if hit(hwnd).is_some() { IDC_HAND } else { IDC_ARROW }));
            return 1;
        }
        WM_LBUTTONUP => {
            if let Some(a) = hit(hwnd) {
                act(a);
            }
            return 0;
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    place(ui);
                }
            });
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

pub fn start() {
    std::thread::spawn(|| unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(std::ptr::null());
        let class = wide("SondarPill");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, class.as_ptr(), wide("Sondar").as_ptr(), WS_POPUP, 0, 0, 1, 1, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        let mut ui = Ui {
            vis: 0.0,
            target: 0.0,
            anchor: (0, 0, 1.0),
            body: Area::default(),
            buttons: Vec::new(),
            level: 0.0,
            peak: 900.0,
            fonts: None,
            t0: Instant::now(),
            tick: Instant::now(),
            serial: 0,
            last: None,
        };
        place(&mut ui);
        UI.with(|u| *u.borrow_mut() = Some(ui));
        HWND_PILL.store(hwnd as isize, Ordering::SeqCst);
        // a state set before the window existed
        if with(|sh| !matches!(sh.state, State::Hidden)) {
            PostMessageW(hwnd, WM_PILL, 0, 0);
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

// ------------------------------------------------------------------ pictures of every state, with nothing on screen

/// Every state once: its name, the state, the words heard, what is wrong with the link.
pub fn samples() -> Vec<(String, State, &'static str, Option<&'static str>)> {
    use crate::deepgram::Trouble;
    let style = || Some("Formal".to_string());
    let long = "so I was just asking you about that because it looks cool. yaar this cool obviously.";
    let on = |style: Option<String>| State::Listening { style };
    let mut v = vec![
        ("listening", on(None), "", None),
        ("listening-first-word", on(None), "so", None),
        ("listening-words", on(None), long, None),
        ("listening-formal", on(style()), long, None),
        ("listening-formal-quiet", on(style()), "", None),
        ("listening-offline", on(None), long, Some(WAITS)),
        ("listening-back", on(None), long, Some(BACK)),
        ("listening-down", on(style()), long, Some(Trouble::Down.while_recording())),
        ("listening-key", on(None), "", Some(Trouble::Key.while_recording())),
        ("listening-credit", on(None), "", Some(Trouble::Credit.while_recording())),
        ("listening-long-style", on(Some("Friendly but short, for the family group".into())), "kal milte hain", None),
        ("writing", State::Writing { style: None }, "", None),
        ("writing-words", State::Writing { style: None }, long, None),
        ("writing-formal", State::Writing { style: style() }, long, None),
        ("writing-offline", State::Writing { style: style() }, long, Some(WAITS)),
    ]
    .into_iter()
    .map(|(n, s, l, o)| (n.to_string(), s, l, o))
    .collect::<Vec<_>>();
    v.extend(crate::messages::all().into_iter().enumerate().map(|(i, m)| (format!("say-{:02}", i + 1), State::Say(m), "", None)));
    v
}

impl Drawn {
    /// The blank columns between each end of the pill and the first and last thing you see in it.
    fn blank(&mut self) -> (i32, i32) {
        let (x0, x1, h) = (self.body.x as i32, (self.body.x + self.body.w) as i32, self.body.h as i32);
        let (mid, band, w) = (self.body.y as i32 + h / 2, h / 4, self.c.pic.w);
        let skip = h / 14 + 2; // the round ends come into the band by this much
        let px = self.c.pic.px();
        let seen = |x: &i32| (mid - band..mid + band).any(|y| (0..3).any(|k| px[(y * w + x) as usize] >> (k * 8) & 255 > 70));
        (((x0 + skip)..x1).find(seen).unwrap_or(x1) - x0, x1 - 1 - (x0..x1 - skip).rev().find(seen).unwrap_or(x0))
    }
}

/// The moment on the clock for pictures and measuring: the piece of ring that goes round is at the right end.
const MOMENT: f32 = 0.2;

/// `--pill-shots <folder>`: every state at four screen scales, drawn straight into files (raw BGRA, the size is in the
/// name), and gaps.txt with the blank at both ends of each. For checking the look and for the readme's pictures.
pub fn shots(dir: &std::path::Path) {
    let _ = std::fs::create_dir_all(dir);
    let mut report = String::new();
    for sc in [1.0, 1.25, 1.5, 2.0] {
        let Some(f) = Fonts::new(sc) else { continue };
        for (name, state, live, trouble) in samples() {
            let Some(mut d) = draw(&state, live, trouble, 1.5, 0.75, MOMENT, (-9.0, -9.0), &f) else { continue };
            let (l, r) = d.blank();
            report += &format!("{:>3}%  {l:>3} left  {r:>3} right  {:>4} wide  {name}\n", sc * 100.0, d.body.w);
            let raw: Vec<u8> = d.c.pic.px().iter().flat_map(|p| {
                let a = (p >> 24).max(1);
                let ch = |sh: u32| ((p >> sh & 255) * 255 / a).min(255) as u8;
                [ch(0), ch(8), ch(16), (p >> 24) as u8]
            }).collect();
            let _ = std::fs::write(dir.join(format!("{}_{name}_{}x{}.bgra", sc * 100.0, d.c.pic.w, d.c.pic.h)), raw);
        }
    }
    let _ = std::fs::write(dir.join("gaps.txt"), report);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The room left and right of what you see is the same in every state, at every screen scale. (It once was not:
    /// the text was measured wider than it was drawn, and the pill ended in a blank.)
    #[test]
    fn same_room_at_both_ends() {
        for sc in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            let f = Fonts::new(sc).unwrap();
            for (name, state, live, trouble) in samples() {
                let mut d = draw(&state, live, trouble, 1.0, 0.75, MOMENT, (-9.0, -9.0), &f).expect("a pill");
                let round_end = matches!(row(&state, live, trouble, 1.0).last(), Some(It::Button(..) | It::Close(_) | It::Wait));
                let (l, r) = d.blank();
                let want = if round_end { (d.body.h - (22.0 * sc).round()) / 2.0 } else { l as f32 };
                assert!((r as f32 - want).abs() <= 1.0 + sc, "{name} at {sc}: {l} left, {r} right");
                assert!((l as f32 - ROOM * sc).abs() <= 1.0 + sc, "{name} at {sc}: {l} left");
            }
        }
    }

    /// The measured width is where the letters really end. (It once was too short on long lines: the last letter was cut,
    /// and "can" read as "car". The check above cannot see that, a cut letter ends exactly at the edge.)
    #[test]
    fn letters_end_where_they_are_measured() {
        let mut bad = Vec::new();
        for sc in [1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0] {
            let f = Fonts::new(sc).unwrap();
            for bold in [false, true] {
                for s in ["Ok", "Open Settings", "so I was just asking you if you can", "Deepgram isn't answering, still recording", "kal milte hain yaar, matlab dekho main kya bol raha hoon", "The window is maximum, minimum, room, film, William, Illinois"] {
                    let said = f.width(s, bold);
                    let (w, h) = (said as i32 + 80, (40.0 * sc) as i32);
                    let mut c = Canvas { pic: Sheet::new(w, h).unwrap(), ink: Sheet::new(w, h).unwrap() };
                    c.text(&f, s, bold, 10.0, (h / 2) as f32 + f.base, (0.0, w as f32), |_| 0xFFFF_FFFF);
                    let px = c.pic.px();
                    let end = (0..w).rev().find(|x| (0..h).any(|y| px[(y * w + x) as usize] >> 24 > 40)).unwrap() + 1 - 10;
                    if (end as f32) > said + 1.0 || (end as f32) < said - 3.0 * sc - 1.0 {
                        bad.push(format!("{sc} {}: ends at {end}, measured {said}: {s}", if bold { "bold" } else { "" }));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} wrong\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn long_names_are_cut_and_ticker_never_grows() {
        let f = Fonts::new(1.0).unwrap();
        assert!(f.fit("Formal", 120.0) == "Formal");
        let cut = f.fit("Friendly but short, for the family group", 120.0);
        assert!(cut.ends_with('…') && f.width(&cut, false) <= 120.0);
        let wide = |words: &str| draw(&State::Listening { style: None }, words, None, 0.0, 0.0, 0.0, (0.0, 0.0), &f).unwrap().body.w;
        assert_eq!(wide(&"word ".repeat(12)), wide(&"another ".repeat(16)));
    }

    /// Late words of the last recording never show up in the next, and what matters waits until you have finished.
    #[test]
    fn one_recording_never_talks_into_the_next() {
        let first = show(State::Listening { style: None });
        live(first, "one");
        let second = show(State::Listening { style: None });
        live(first, "late words");
        trouble(first, Some("late"));
        assert!(with(|sh| sh.live.is_empty() && sh.trouble.is_none()));
        live(second, "two");
        assert_eq!(with(|sh| sh.live.clone()), "two");
        report(say("Pasted", "3 words")); // of the first one: in the way now
        report(say("No internet", "saved").problem().stay(8.0));
        report(say("No internet", "saved").problem().stay(8.0));
        assert_eq!(said(), "listening\nthen: No internet | saved");
        show(State::Hidden);
        assert_eq!(said(), "No internet | saved");
        assert!(message_open());
        // the PC is locked: the message is still there when you are back, for as long as it always stays
        away(true);
        assert_eq!((said().as_str(), message_open()), ("hidden\nthen: No internet | saved", false));
        say("Copied", "").stay(6.0).show();
        say("Pasted", "").show(); // not worth waiting for
        away(false);
        assert_eq!((said().as_str(), message_open()), ("No internet | saved\nthen: Copied | ", true));
        close_message();
        close_message();
        assert_eq!((said().as_str(), message_open()), ("hidden", false));
    }

    /// No internet: the pill stays and says so, whatever happens around it, until the internet is back, or you press its X
    /// or Esc.
    #[test]
    fn it_stays_open_until_the_internet_is_back() {
        let waits = format!("No internet | {WAITS}");
        let (tx, events) = std::sync::mpsc::channel();
        crate::hook::listen_in(tx);
        let turn = show(State::Listening { style: None });
        trouble(turn, Some(WAITS)); // in the middle of a recording: it has paused
        assert!(said() == waits && offline());
        assert!(!message_open()); // Esc is the recording's own: it cancels
        leave(); // and so does the X
        assert!(matches!(events.try_recv(), Ok(crate::Event::Cancel)));
        trouble(turn, Some(BACK));
        assert_eq!((said().as_str(), offline()), ("listening", false));
        trouble(turn, Some(WAITS));
        show(State::Writing { style: None }); // you stop meanwhile
        assert!(said() == waits && offline() && message_open()); // at once, no "Writing" in between
        waiting(true);
        show(State::Listening { style: None }); // you say something else
        assert_eq!((said().as_str(), offline(), message_open()), ("listening", false, false));
        show(State::Writing { style: None });
        assert!(said() == waits && message_open());
        waiting(false);
        assert_eq!((said().as_str(), offline(), message_open()), ("writing", false, false)); // it goes on
        waiting(true);
        close_message(); // Esc
        assert_eq!((said().as_str(), offline()), ("hidden", false));
        assert!(events.try_recv().is_err()); // there was no recording to cancel
        // key refused, or Deepgram is down: that is another matter
        trouble(show(State::Listening { style: None }), Some(crate::deepgram::Trouble::Key.while_recording()));
        show(State::Writing { style: None });
        assert_eq!(said(), "writing");
        show(State::Hidden);
    }

    #[test]
    fn colour_mixing() {
        let mut p = 0u32;
        mix(&mut p, 0xFF112233, 1.0);
        assert_eq!(p, 0xFF112233);
        mix(&mut p, 0xFFFFFFFF, 0.0);
        assert_eq!(p, 0xFF112233);
        mix(&mut p, 0x80FFFFFF, 1.0);
        assert_eq!(p >> 24, 255);
    }
}

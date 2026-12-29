//! The pill: a small glass bar above the taskbar that says what Sondar is doing, and a card when there was
//! nowhere to paste. Never takes focus. Drawn with GDI+ (part of Windows, so it adds almost no memory) into a
//! per-pixel-alpha layered window, on its own thread. Other threads call `show`, `live` and `offline`.
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::tray::wide;

// ------------------------------------------------------------------ what the pill shows

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Ok,
    Warn,
    Err,
    Check,
    Copied,
    Talk,
    Mic,
    MicOff,
    Key,
    KeyWarn,
    NoWifi,
    Cloud,
    Gauge,
}

#[derive(Clone)]
pub enum Act {
    History,
    MicSettings,
    SoundSettings,
    Retry(String),
    CopyAgain(String),
    Close,
    /// the resting bar or the listening pill was clicked: start or finish, like Ctrl + Win
    Talk,
    /// opens Settings > Keys
    Keys,
}

#[derive(Clone)]
pub enum State {
    Hidden,
    Listening { style: Option<String> },
    Writing,
    Pasted { words: usize, note: Option<String> },
    Notice { icon: Icon, bold: String, dim: String, button: Option<(String, Act)>, secs: u64 },
    Card { title: String, text: String },
    Cancelled,
}

struct Shared {
    state: State,
    live: String,
    offline: bool,
    lost: bool,
    hover: bool,
    hint_until: Option<Instant>,
    since: Instant,
    serial: u64,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static HWND_PILL: AtomicIsize = AtomicIsize::new(0);
const WM_PILL: u32 = WM_APP + 10;

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| Shared { state: State::Hidden, live: String::new(), offline: false, lost: false, hover: false, hint_until: None, since: Instant::now(), serial: 0 });
    f(s)
}

pub fn show(s: State) {
    with(|sh| {
        if matches!(s, State::Listening { .. }) {
            sh.live.clear();
            sh.offline = false;
            sh.lost = false;
        }
        sh.state = s;
        sh.since = Instant::now();
        sh.serial += 1;
    });
    let h = HWND_PILL.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_PILL, 0, 0) };
    }
}

/// The words heard so far (the pill redraws them on its next frame).
pub fn live(t: &str) {
    with(|sh| sh.live = t.to_string());
}

/// The live link could not open: the pill says so, recording goes on.
pub fn offline() {
    with(|sh| sh.offline = true);
}

/// The live link broke while you speak (true), or came back (false). Recording never stops.
pub fn lost(on: bool) {
    with(|sh| sh.lost = on);
}

/// "Click or Ctrl Win to talk" for a few seconds, so you can see Sondar is on.
pub fn hint(secs: u64) {
    with(|sh| sh.hint_until = Some(Instant::now() + std::time::Duration::from_secs(secs)));
    let h = HWND_PILL.load(Ordering::SeqCst);
    if h != 0 {
        unsafe { PostMessageW(h as HWND, WM_PILL, 0, 0) };
    }
}

/// The resting bar is on in Settings (it is, unless turned off).
fn rest_on() -> bool {
    crate::util::load_json("settings.json")["rest_bar"].as_bool().unwrap_or(true)
}

/// A full-screen app, game or presentation is in front: the resting bar steps aside.
fn fullscreen() -> bool {
    let mut q = 0;
    unsafe { windows_sys::Win32::UI::Shell::SHQueryUserNotificationState(&mut q) };
    matches!(q, 2..=4)
}

pub fn notice(icon: Icon, bold: &str, dim: &str, button: Option<(&str, Act)>, secs: u64) {
    show(State::Notice { icon, bold: bold.into(), dim: dim.into(), button: button.map(|(l, a)| (l.to_string(), a)), secs });
}

// ------------------------------------------------------------------ GDI+ (gdiplus.dll), only what is used

type P = *mut c_void;
#[repr(C)]
struct StartupInput {
    version: u32,
    cb: P,
    suppress_bg: i32,
    suppress_ext: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
#[repr(C)]
struct PointF {
    x: f32,
    y: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdiplusStartup(token: *mut usize, input: *const StartupInput, output: P) -> i32;
    fn GdipCreateBitmapFromScan0(w: i32, h: i32, stride: i32, fmt: i32, scan0: *mut u8, out: *mut P) -> i32;
    fn GdipGetImageGraphicsContext(img: P, out: *mut P) -> i32;
    fn GdipDeleteGraphics(g: P) -> i32;
    fn GdipDisposeImage(img: P) -> i32;
    fn GdipSetSmoothingMode(g: P, m: i32) -> i32;
    fn GdipSetTextRenderingHint(g: P, m: i32) -> i32;
    fn GdipSetInterpolationMode(g: P, m: i32) -> i32;
    fn GdipSetPixelOffsetMode(g: P, m: i32) -> i32;
    fn GdipCreatePath(fill: i32, out: *mut P) -> i32;
    fn GdipAddPathArc(p: P, x: f32, y: f32, w: f32, h: f32, a: f32, s: f32) -> i32;
    fn GdipClosePathFigure(p: P) -> i32;
    fn GdipDeletePath(p: P) -> i32;
    fn GdipCreateSolidFill(c: u32, out: *mut P) -> i32;
    fn GdipCreateLineBrush(a: *const PointF, b: *const PointF, c1: u32, c2: u32, wrap: i32, out: *mut P) -> i32;
    fn GdipSetLinePresetBlend(b: P, colors: *const u32, pos: *const f32, n: i32) -> i32;
    fn GdipDeleteBrush(b: P) -> i32;
    fn GdipFillPath(g: P, b: P, p: P) -> i32;
    fn GdipFillEllipse(g: P, b: P, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreatePen1(c: u32, w: f32, unit: i32, out: *mut P) -> i32;
    fn GdipSetPenStartCap(p: P, cap: i32) -> i32;
    fn GdipSetPenEndCap(p: P, cap: i32) -> i32;
    fn GdipDrawPath(g: P, pen: P, p: P) -> i32;
    fn GdipDrawLine(g: P, pen: P, x1: f32, y1: f32, x2: f32, y2: f32) -> i32;
    fn GdipDrawArc(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipDeletePen(p: P) -> i32;
    fn GdipCreateFontFamilyFromName(name: *const u16, coll: P, out: *mut P) -> i32;
    fn GdipCreateFont(fam: P, size: f32, style: i32, unit: i32, out: *mut P) -> i32;
    fn GdipDeleteFont(f: P) -> i32;
    fn GdipCreateStringFormat(flags: i32, lang: u16, out: *mut P) -> i32;
    fn GdipSetStringFormatLineAlign(f: P, a: i32) -> i32;
    fn GdipSetStringFormatTrimming(f: P, t: i32) -> i32;
    fn GdipDrawString(g: P, s: *const u16, n: i32, font: P, r: *const RectF, fmt: P, brush: P) -> i32;
    fn GdipMeasureString(g: P, s: *const u16, n: i32, font: P, r: *const RectF, fmt: P, out: *mut RectF, cp: *mut i32, lines: *mut i32) -> i32;
    fn GdipDrawImageRect(g: P, img: P, x: f32, y: f32, w: f32, h: f32) -> i32;
}

const PARGB: i32 = 0x000E200B;
const ARGB: i32 = 0x0026200A;

/// Fonts and formats for one screen scale, plus a 1x1 canvas to measure text on.
struct Res {
    scale: f32,
    reg: P,
    bold: P,
    small: P,
    one: P,      // single line, no clip
    wrap: P,     // wrapped, ends with … when too long
    m_img: P,
    m_g: P,
}

unsafe fn graphics(img: P) -> P {
    let mut g = std::ptr::null_mut();
    GdipGetImageGraphicsContext(img, &mut g);
    GdipSetSmoothingMode(g, 4); // anti-alias
    GdipSetTextRenderingHint(g, 4); // anti-alias, right for see-through pixels
    GdipSetInterpolationMode(g, 7); // high quality bicubic
    GdipSetPixelOffsetMode(g, 4); // half
    g
}

impl Res {
    unsafe fn new(scale: f32) -> Res {
        let mut fam = std::ptr::null_mut();
        GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), std::ptr::null_mut(), &mut fam);
        let font = |size: f32, style: i32| {
            let mut f = std::ptr::null_mut();
            GdipCreateFont(fam, size * scale, style, 2, &mut f);
            f
        };
        let (reg, bold, small) = (font(12.5, 0), font(12.5, 1), font(11.5, 0));
        let mut one = std::ptr::null_mut();
        GdipCreateStringFormat(0x1000 | 0x4000 | 0x0800, 0, &mut one); // no wrap, no clip, count trailing spaces
        GdipSetStringFormatLineAlign(one, 1);
        let mut wrap = std::ptr::null_mut();
        GdipCreateStringFormat(0, 0, &mut wrap);
        GdipSetStringFormatTrimming(wrap, 4); // … after the last whole word
        let mut m_img = std::ptr::null_mut();
        let mut px = [0u8; 4];
        GdipCreateBitmapFromScan0(1, 1, 4, PARGB, px.as_mut_ptr(), &mut m_img);
        let m_g = graphics(m_img);
        Res { scale, reg, bold, small, one, wrap, m_img, m_g }
    }
    unsafe fn drop_all(&self) {
        GdipDeleteFont(self.reg);
        GdipDeleteFont(self.bold);
        GdipDeleteFont(self.small);
        GdipDeleteGraphics(self.m_g);
        GdipDisposeImage(self.m_img);
    }
    fn font(&self, k: u8) -> P {
        match k {
            1 => self.bold,
            2 => self.small,
            _ => self.reg,
        }
    }
    unsafe fn width(&self, s: &str, k: u8) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = RectF::default();
        let r = RectF { x: 0.0, y: 0.0, w: 10000.0, h: 200.0 };
        GdipMeasureString(self.m_g, w.as_ptr(), w.len() as i32, self.font(k), &r, self.one, &mut out, std::ptr::null_mut(), std::ptr::null_mut());
        out.w
    }
    unsafe fn wrapped_height(&self, s: &str, width: f32) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = RectF::default();
        let r = RectF { x: 0.0, y: 0.0, w: width, h: 10000.0 };
        GdipMeasureString(self.m_g, w.as_ptr(), w.len() as i32, self.reg, &r, self.wrap, &mut out, std::ptr::null_mut(), std::ptr::null_mut());
        out.h
    }
}

unsafe fn rrect(g: P, x: f32, y: f32, w: f32, h: f32, r: f32, fill: u32, stroke: u32, sw: f32) {
    let r = r.min(h / 2.0).min(w / 2.0).max(0.5);
    let d = r * 2.0;
    let mut p = std::ptr::null_mut();
    GdipCreatePath(0, &mut p);
    GdipAddPathArc(p, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(p, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(p, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(p, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(p);
    if fill >> 24 != 0 {
        let mut b = std::ptr::null_mut();
        GdipCreateSolidFill(fill, &mut b);
        GdipFillPath(g, b, p);
        GdipDeleteBrush(b);
    }
    if stroke >> 24 != 0 {
        let mut pen = std::ptr::null_mut();
        GdipCreatePen1(stroke, sw, 2, &mut pen);
        GdipDrawPath(g, pen, p);
        GdipDeletePen(pen);
    }
    GdipDeletePath(p);
}

unsafe fn text_with(g: P, s: &str, font: P, fmt: P, r: RectF, brush: P) {
    let w: Vec<u16> = s.encode_utf16().collect();
    GdipDrawString(g, w.as_ptr(), w.len() as i32, font, &r, fmt, brush);
}

unsafe fn text(g: P, s: &str, font: P, fmt: P, r: RectF, color: u32) {
    let mut b = std::ptr::null_mut();
    GdipCreateSolidFill(color, &mut b);
    text_with(g, s, font, fmt, r, b);
    GdipDeleteBrush(b);
}

/// A horizontal gradient brush with several stops (for the fade of older words and the writing shimmer).
unsafe fn gradient(x0: f32, x1: f32, stops: &[(f32, u32)]) -> P {
    let mut b = std::ptr::null_mut();
    let (a, z) = (PointF { x: x0, y: 0.0 }, PointF { x: x1.max(x0 + 1.0), y: 0.0 });
    GdipCreateLineBrush(&a, &z, stops[0].1, stops[stops.len() - 1].1, 0, &mut b);
    let cols: Vec<u32> = stops.iter().map(|s| s.1).collect();
    let pos: Vec<f32> = stops.iter().map(|s| s.0).collect();
    GdipSetLinePresetBlend(b, cols.as_ptr(), pos.as_ptr(), stops.len() as i32);
    b
}

fn with_alpha(c: u32, a: f32) -> u32 {
    let al = (((c >> 24) as f32) * a).round().clamp(0.0, 255.0) as u32;
    (al << 24) | (c & 0x00FF_FFFF)
}

// ------------------------------------------------------------------ colours

#[derive(Clone, Copy)]
struct Pal {
    bg: u32,
    edge: u32,
    ink: u32,
    dim: u32,
    bars: u32,
    ghost: u32,
}

/// Colours, with the pill's glass following Settings > Look: Clear shows the most of what is behind.
fn palette() -> Pal {
    let a = [0xA8u32, 0xC8, 0xE0, 0xF5][crate::util::load_json("settings.json")["glass"].as_i64().unwrap_or(2).clamp(0, 3) as usize];
    let mut p = palette_solid();
    p.bg = (a << 24) | (p.bg & 0x00FF_FFFF);
    p
}

fn palette_solid() -> Pal {
    if crate::dashboard::system_dark() {
        // the dashboard's own colours: deep blue-grey glass, soft white text, Sondar blue
        Pal { bg: 0xF21C2030, edge: 0x26FFFFFF, ink: 0xFFF5F7FF, dim: 0xB3EEF2FF, bars: 0xFF7FA2FF, ghost: 0x1CFFFFFF }
    } else {
        Pal { bg: 0xF8F3F6FF, edge: 0x220B1533, ink: 0xFF0B1533, dim: 0xA60B1533, bars: 0xFF2F6BF0, ghost: 0x140E1A3A }
    }
}
const BLUE: u32 = 0xFF2F6BF0;
const GREEN: u32 = 0xFF2BB673;
const AMBER: u32 = 0xFFE9A23B;
const RED: u32 = 0xFFE5484D;

// ------------------------------------------------------------------ the window's own state (pill thread only)

struct Ui {
    vis: f32,
    target: f32,
    anchor: (i32, i32, f32), // centre x, bottom of the work area, scale
    buttons: Vec<(RectF, Act)>,
    level: f32,
    res: Option<Res>,
    logo: P,
    t0: Instant,
    serial: u64,
    pal: Pal,
    last_tick: Instant,
    rest_ok: bool,
    tracking: bool,
    rest_painted: bool,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

enum It {
    Logo,
    Bars(bool),
    Key(String),
    Txt { s: String, k: u8, color: u32, maxw: f32, fade: bool, shimmer: bool },
    Tag(String),
    Ico(Icon),
    Btn(String, bool, Act),
    Gap(f32),
}

unsafe fn logo_image() -> P {
    // the app logo, 64x64 RGBA, turned into Windows' BGRA once and kept for the life of the app
    let rgba = include_bytes!("../assets/logo-64.rgba");
    let mut bgra: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect();
    let mut img = std::ptr::null_mut();
    GdipCreateBitmapFromScan0(64, 64, 256, ARGB, bgra.as_mut_ptr(), &mut img);
    std::mem::forget(bgra);
    img
}

fn tail_fit(r: &Res, s: &str, k: u8, maxw: f32) -> (String, bool) {
    unsafe {
        if r.width(s, k) <= maxw {
            return (s.to_string(), false);
        }
        let words: Vec<&str> = s.split(' ').collect();
        let mut i = 0;
        while i + 1 < words.len() {
            i += 1;
            let t = words[i..].join(" ");
            if r.width(&t, k) <= maxw {
                return (t, true);
            }
        }
        let mut t: Vec<char> = s.chars().collect();
        while t.len() > 1 && r.width(&t.iter().collect::<String>(), k) > maxw {
            t.remove(0);
        }
        (t.into_iter().collect(), true)
    }
}

fn icon_color(i: Icon) -> u32 {
    match i {
        Icon::Ok | Icon::Check => GREEN,
        Icon::Warn | Icon::Mic | Icon::KeyWarn | Icon::NoWifi | Icon::Cloud | Icon::Gauge => AMBER,
        Icon::Err | Icon::MicOff | Icon::Key => RED,
        Icon::Copied | Icon::Talk => BLUE,
    }
}

fn icon_w(i: Icon) -> f32 {
    if matches!(i, Icon::Ok | Icon::Warn | Icon::Err) { 7.0 } else { 16.0 }
}

/// Anything that closes by itself and stays long enough to read shows its time left round its border.
fn countdown(s: &State) -> Option<f32> {
    match s {
        State::Card { .. } => Some(CARD_SECS),
        State::Notice { secs, .. } if *secs >= 3 => Some(*secs as f32),
        _ => None,
    }
}


fn row_for(state: &State, live: &str, offline: bool, lost: bool, hinting: bool, p: &Pal) -> (Vec<It>, f32, f32) {
    // items, left padding, right padding (logical px)
    let s = |t: &str| t.to_string();
    let txt = |t: &str, color: u32| It::Txt { s: t.to_string(), k: 0, color, maxw: 300.0, fade: false, shimmer: false };
    let key = |t: &str| It::Key(t.to_string());
    match state {
        State::Listening { style } => {
            let mut v = vec![It::Bars(lost || offline), It::Gap(9.0)];
            if lost || (offline && live.trim().is_empty()) {
                v = vec![It::Ico(Icon::NoWifi), It::Gap(8.0), txt(if lost { "Connection lost" } else { "Offline" }, p.ink), It::Gap(6.0),
                    txt(if lost { "still recording" } else { "recording, sends later" }, p.dim), It::Gap(9.0), It::Bars(true)];
            } else if !live.trim().is_empty() {
                v.push(It::Txt { s: live.trim().to_string(), k: 0, color: p.ink, maxw: 190.0, fade: true, shimmer: false });
            } else {
                v.push(txt("Listening", p.dim));
            }
            if let Some(st) = style {
                v.push(It::Gap(10.0));
                v.push(It::Tag(st.clone()));
            }
            (v, 12.0, 14.0)
        }
        State::Writing => {
            let t = if live.trim().is_empty() { s("Writing") } else { live.trim().to_string() };
            (vec![It::Txt { s: t, k: 0, color: p.ink, maxw: 190.0, fade: true, shimmer: true }], 14.0, 14.0)
        }
        State::Pasted { words, note } => {
            let mut v = vec![It::Ico(if note.is_some() { Icon::Warn } else { Icon::Check }), It::Gap(8.0), txt("Pasted", p.ink), It::Gap(6.0)];
            match note {
                Some(n) => v.push(txt(n, p.dim)),
                None => v.push(It::Txt { s: format!("{words} word{}", if *words == 1 { "" } else { "s" }), k: 2, color: p.dim, maxw: 120.0, fade: false, shimmer: false }),
            }
            (v, 11.0, 14.0)
        }
        State::Notice { icon, bold, dim, button, .. } => {
            let mut v = vec![It::Ico(*icon), It::Gap(8.0), It::Txt { s: bold.clone(), k: 0, color: p.ink, maxw: 280.0, fade: false, shimmer: false }];
            if !dim.is_empty() {
                v.push(It::Gap(6.0));
                v.push(It::Txt { s: dim.clone(), k: 0, color: p.dim, maxw: 280.0, fade: false, shimmer: false });
            }
            let right = if let Some((l, a)) = button {
                v.push(It::Gap(10.0));
                v.push(It::Btn(l.clone(), false, a.clone()));
                5.0
            } else {
                14.0
            };
            (v, 11.0, right)
        }
        State::Card { title, .. } => {
            let ic = if title.starts_with("Copied") { Icon::Copied } else { Icon::Check };
            (vec![It::Ico(ic), It::Gap(8.0), txt(title, p.ink), It::Gap(7.0), txt("press", p.dim), It::Gap(7.0), key("Ctrl"), It::Gap(4.0), key("V")], 11.0, 12.0)
        }
        State::Cancelled => (vec![txt("Cancelled", p.dim)], 14.0, 14.0),
        State::Hidden if hinting => (vec![It::Ico(Icon::Talk), It::Gap(8.0), txt("Click or", p.ink), It::Gap(7.0), key("Ctrl"), It::Gap(4.0), key("Win"), It::Gap(7.0), txt("to talk", p.dim)], 11.0, 14.0),
        State::Hidden => (vec![], 0.0, 0.0),
    }
}

/// The time-left line: starts at the top middle and runs clockwise round the pill, shrinking as time passes.
unsafe fn capsule_progress(g: P, pen: P, x: f32, y: f32, w: f32, h: f32, frac: f32) {
    let r = h / 2.0;
    let cx = x + w / 2.0;
    let arc = std::f32::consts::PI * r;
    let half = (w / 2.0 - r).max(0.0);
    let mut left = (2.0 * half + 2.0 * arc + (w - 2.0 * r).max(0.0)) * frac.clamp(0.0, 1.0);
    let mut seg = |len: f32, draw: &mut dyn FnMut(f32)| {
        if left <= 0.0 {
            return;
        }
        let t = (left / len.max(0.001)).min(1.0);
        draw(t);
        left -= len;
    };
    seg(half, &mut |t| { GdipDrawLine(g, pen, cx, y, cx + half * t, y); });
    seg(arc, &mut |t| { GdipDrawArc(g, pen, x + w - 2.0 * r, y, 2.0 * r, h, -90.0, 180.0 * t); });
    seg(w - 2.0 * r, &mut |t| { GdipDrawLine(g, pen, x + w - r, y + h, x + w - r - (w - 2.0 * r) * t, y + h); });
    seg(arc, &mut |t| { GdipDrawArc(g, pen, x, y, 2.0 * r, h, 90.0, 180.0 * t); });
    seg(half, &mut |t| { GdipDrawLine(g, pen, x + r, y, x + r + half * t, y); });
}

// ------------------------------------------------------------------ drawing

/// Draws the current state into a fresh buffer and hands it to Windows. Returns false when nothing to show.
unsafe fn paint(hwnd: HWND, ui: &mut Ui) -> bool {
    let (state, live, offline, lost, since, hover, hint_until) =
        with(|sh| (sh.state.clone(), sh.live.clone(), sh.offline, sh.lost, sh.since, sh.hover, sh.hint_until));
    let hinting = hover || hint_until.is_some_and(|t| Instant::now() < t);
    let resting = matches!(state, State::Hidden) && !hinting;
    if matches!(state, State::Hidden) && (!ui.rest_ok || ui.vis <= 0.0 && ui.target <= 0.0) {
        return false;
    }
    let sc = ui.anchor.2;
    if ui.res.as_ref().map(|r| r.scale) != Some(sc) {
        if let Some(r) = ui.res.take() {
            r.drop_all();
        }
        ui.res = Some(Res::new(sc));
    }
    let res = ui.res.take().unwrap();
    let r = &res;
    let pal = ui.pal;
    let p = &pal;
    let m = (14.0 * sc).round(); // room for the shadow
    let t = ui.t0.elapsed().as_secs_f32();
    ui.buttons.clear();

    // ---- layout
    let (items, lp, rp) = row_for(&state, &live, offline, lost, hinting, p);
    let mut widths = Vec::with_capacity(items.len());
    let mut texts: Vec<(String, bool)> = Vec::with_capacity(items.len());
    for it in &items {
        let (w, tx) = match it {
            It::Logo => (30.0 * sc, (String::new(), false)),
            It::Bars(_) => (16.0 * sc, (String::new(), false)),
            It::Key(s) => (r.width(s, 2) + 12.0 * sc, (String::new(), false)),
            It::Gap(g) => (g * sc, (String::new(), false)),
            It::Ico(k) => (icon_w(*k) * sc, (String::new(), false)),
            It::Tag(s) => (r.width(s, 2), (String::new(), false)),
            It::Btn(s, ..) => (r.width(s, 1) + 18.0 * sc, (String::new(), false)),
            It::Txt { s, k, maxw, fade, .. } => {
                let (fit, cut) = if *fade { tail_fit(r, s, *k, maxw * sc) } else { (s.clone(), false) };
                (r.width(&fit, *k).min(maxw * sc), (fit, cut))
            }
        };
        widths.push(w);
        texts.push(tx);
    }
    // resting: a small bar like a phone's home bar, inside a larger see-through patch that catches the pointer
    let (pw, ph) = if resting { (84.0 * sc, 26.0 * sc) } else { ((lp + rp) * sc + widths.iter().sum::<f32>(), 34.0 * sc) };
    let (ww, wh) = ((pw + 2.0 * m).ceil() as i32, (ph + 2.0 * m).ceil() as i32);

    // ---- canvas
    let screen = GetDC(std::ptr::null_mut());
    let mem = CreateCompatibleDC(screen);
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = ww;
    bmi.bmiHeader.biHeight = -wh;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = std::ptr::null_mut();
    let dib = CreateDIBSection(mem, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    let old = SelectObject(mem, dib);
    let mut img = std::ptr::null_mut();
    GdipCreateBitmapFromScan0(ww, wh, ww * 4, PARGB, bits as *mut u8, &mut img);
    let g = graphics(img);

    let (x0, y0) = (m, m);
    if resting {
        // almost clear (alpha 1) so the pointer finds it, with the bar at the bottom
        rrect(g, x0, y0, pw, ph, ph / 2.0, 0x01000000, 0, 0.0);
        let (bw, bh) = (44.0 * sc, 6.0 * sc);
        let (bx, by) = (x0 + (pw - bw) / 2.0, y0 + ph - bh - 4.0 * sc);
        rrect(g, bx - 1.0 * sc, by - 1.0 * sc + 1.5 * sc, bw + 2.0 * sc, bh + 2.0 * sc, bh, 0x22000000, 0, 0.0);
        rrect(g, bx, by, bw, bh, bh / 2.0, (p.bg & 0x00FF_FFFF) | 0xF0000000, p.edge, 1.0 * sc);
        ui.buttons.push((RectF { x: x0, y: y0, w: pw, h: ph }, Act::Talk));
    } else {
        // ---- shadow, glass, edge
        for i in 0..6 {
            let f = i as f32;
            let a = (0.045 * (1.0 - f / 6.0) * 255.0) as u32;
            rrect(g, x0 - f * 1.4 * sc, y0 - f * 1.0 * sc + 3.0 * sc, pw + f * 2.8 * sc, ph + f * 2.0 * sc, ph / 2.0 + f * 1.4 * sc, a << 24, 0, 0.0);
        }
        let radius = ph / 2.0;
        rrect(g, x0, y0, pw, ph, radius, p.bg, p.edge, 1.0 * sc);

        // ---- one row
        let mut x = x0 + lp * sc;
        let cy = y0 + ph / 2.0;
        for (i, it) in items.iter().enumerate() {
            let w = widths[i];
            match it {
                It::Logo => {
                    GdipDrawImageRect(g, ui.logo, x, cy - 15.0 * sc, 30.0 * sc, 30.0 * sc);
                }
                It::Bars(amber) => {
                    let lvl = ui.level;
                    for b in 0..4 {
                        let wave = 0.55 + 0.45 * ((t * 8.5 + b as f32 * 1.25).sin()).abs();
                        let shape = [0.6, 1.0, 0.8, 0.5][b];
                        let h = (3.0 + 10.0 * lvl * wave * shape) * sc;
                        rrect(g, x + b as f32 * 4.5 * sc, cy - h / 2.0, 2.0 * sc, h, 1.0 * sc, if *amber { AMBER } else { p.bars }, 0, 0.0);
                    }
                }
                It::Key(s) => {
                    let kh = 19.0 * sc;
                    rrect(g, x, cy - kh / 2.0, w, kh, 5.0 * sc, p.ghost, p.edge, 1.0 * sc);
                    text(g, s, r.small, r.one, RectF { x: x + 6.0 * sc, y: cy - kh / 2.0, w: w, h: kh }, p.ink);
                }
                It::Gap(_) => {}
                It::Ico(k) => draw_icon(g, *k, x, cy, sc, p),
                It::Tag(s) => {
                    text(g, s, r.small, r.one, RectF { x, y: y0, w: w + 2.0, h: ph }, p.dim);
                }
                It::Btn(s, primary, a) => {
                    button(g, r, ui, s, *primary, a.clone(), x, cy - 12.0 * sc, sc, p);
                }
                It::Txt { k, color, shimmer, .. } => {
                    let (s, cut) = &texts[i];
                    let rect = RectF { x, y: y0, w: w + 4.0 * sc, h: ph };
                    let font = r.font(*k);
                    if *shimmer {
                        let span = w + 160.0 * sc;
                        let off = x - span + ((t * 0.9).fract() * 2.0 * span);
                        let dimc = with_alpha(*color, 0.45);
                        let b = gradient(off, off + span, &[(0.0, dimc), (0.4, dimc), (0.5, *color), (0.6, dimc), (1.0, dimc)]);
                        text_with(g, s, font, r.one, rect, b);
                        GdipDeleteBrush(b);
                    } else if *cut {
                        let b = gradient(x, x + w, &[(0.0, with_alpha(*color, 0.0)), (0.16, *color), (1.0, *color)]);
                        text_with(g, s, font, r.one, rect, b);
                        GdipDeleteBrush(b);
                    } else {
                        text(g, s, font, r.one, rect, *color);
                    }
                }
            }
            x += w;
        }

        // ---- time left: a line round the border, no X. Clicking the pill closes it sooner.
        if let Some(secs) = countdown(&state) {
            let left = 1.0 - since.elapsed().as_secs_f32() / secs;
            if left > 0.0 {
                let mut pen = std::ptr::null_mut();
                GdipCreatePen1(BLUE, 2.0 * sc, 2, &mut pen);
                GdipSetPenStartCap(pen, 2);
                GdipSetPenEndCap(pen, 2);
                let i = 1.0 * sc;
                capsule_progress(g, pen, x0 + i, y0 + i, pw - 2.0 * i, ph - 2.0 * i, left);
                GdipDeletePen(pen);
            }
        }
        // the pill itself: start or finish while talking or resting, close a message
        let whole = match &state {
            State::Hidden | State::Listening { .. } => Some(Act::Talk),
            st if auto_hide_after(st).is_some() => Some(Act::Close),
            _ => None,
        };
        if let Some(a) = whole {
            ui.buttons.push((RectF { x: x0, y: y0, w: pw, h: ph }, a));
        }
    }

    // ---- to the screen: slide up 8 px and fade in
    GdipDeleteGraphics(g);
    GdipDisposeImage(img);
    let e = ui.vis * ui.vis * (3.0 - 2.0 * ui.vis);
    let pos = POINT { x: ui.anchor.0 - ww / 2, y: ui.anchor.1 - wh - (4.0 * sc) as i32 + ((1.0 - e) * 8.0 * sc) as i32 + m as i32 };
    let size = SIZE { cx: ww, cy: wh };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: (e * 255.0) as u8, AlphaFormat: 1 };
    UpdateLayeredWindow(hwnd, screen, &pos, &size, mem, &src, 0, &blend, ULW_ALPHA);
    // the buttons were laid out in canvas pixels: same as window pixels
    SelectObject(mem, old);
    DeleteObject(dib);
    DeleteDC(mem);
    ReleaseDC(std::ptr::null_mut(), screen);
    ui.res = Some(res);
    true
}

unsafe fn draw_icon(g: P, k: Icon, x: f32, cy: f32, sc: f32, p: &Pal) {
    let c = icon_color(k);
    let mut b = std::ptr::null_mut();
    if matches!(k, Icon::Ok | Icon::Warn | Icon::Err) {
        // a 7 px dot: green done, amber look, red problem
        GdipCreateSolidFill(c, &mut b);
        GdipFillEllipse(g, b, x, cy - 3.5 * sc, 7.0 * sc, 7.0 * sc);
        GdipDeleteBrush(b);
        return;
    }
    // small line pictures in a 16 px box, centred on cy
    let u = |v: f32| v * sc;
    let (l, t) = (x, cy - u(8.0));
    let mut pen = std::ptr::null_mut();
    GdipCreatePen1(c, u(1.6), 2, &mut pen);
    GdipSetPenStartCap(pen, 2);
    GdipSetPenEndCap(pen, 2);
    let line = |x1: f32, y1: f32, x2: f32, y2: f32| { GdipDrawLine(g, pen, l + u(x1), t + u(y1), l + u(x2), t + u(y2)); };
    let arc = |cx: f32, cyy: f32, r: f32, a0: f32, sw: f32| { GdipDrawArc(g, pen, l + u(cx - r), t + u(cyy - r), u(2.0 * r), u(2.0 * r), a0, sw); };
    let mic = || {
        rrect(g, l + u(5.5), t + u(1.5), u(5.0), u(8.5), u(2.5), 0, c, u(1.6));
        arc(8.0, 7.5, 4.6, 0.0, 180.0);
        line(8.0, 12.3, 8.0, 14.6);
    };
    match k {
        Icon::Check => {
            GdipCreateSolidFill(c, &mut b);
            GdipFillEllipse(g, b, l + u(1.0), t + u(1.0), u(14.0), u(14.0));
            GdipDeleteBrush(b);
            let mut pk = std::ptr::null_mut();
            GdipCreatePen1(0xFFFFFFFF, u(1.8), 2, &mut pk);
            GdipSetPenStartCap(pk, 2);
            GdipSetPenEndCap(pk, 2);
            GdipDrawLine(g, pk, l + u(4.8), t + u(8.2), l + u(7.0), t + u(10.4));
            GdipDrawLine(g, pk, l + u(7.0), t + u(10.4), l + u(11.3), t + u(5.8));
            GdipDeletePen(pk);
        }
        Icon::Copied => {
            rrect(g, l + u(3.0), t + u(2.5), u(10.0), u(12.0), u(2.2), 0, c, u(1.6));
            rrect(g, l + u(5.5), t + u(1.0), u(5.0), u(3.0), u(1.2), c, 0, 0.0);
            line(5.8, 8.0, 10.2, 8.0);
            line(5.8, 11.0, 9.0, 11.0);
        }
        Icon::Talk | Icon::Mic => mic(),
        Icon::MicOff => {
            mic();
            line(2.0, 2.0, 14.0, 14.0);
        }
        Icon::Key | Icon::KeyWarn => {
            arc(5.0, 8.0, 3.3, 0.0, 360.0);
            line(8.3, 8.0, 15.0, 8.0);
            line(12.6, 8.0, 12.6, 10.6);
            line(14.8, 8.0, 14.8, 10.2);
        }
        Icon::NoWifi => {
            arc(8.0, 13.0, 10.0, 225.0, 90.0);
            arc(8.0, 13.0, 6.2, 225.0, 90.0);
            GdipCreateSolidFill(c, &mut b);
            GdipFillEllipse(g, b, l + u(6.6), t + u(11.6), u(2.8), u(2.8));
            GdipDeleteBrush(b);
            line(2.0, 2.0, 14.0, 14.0);
        }
        Icon::Cloud => {
            arc(6.0, 9.0, 3.6, 90.0, 180.0);
            arc(9.0, 7.0, 4.2, 200.0, 160.0);
            arc(12.2, 10.0, 2.6, 270.0, 180.0);
            line(6.0, 12.6, 12.2, 12.6);
            line(8.6, 7.5, 8.6, 11.0);
            line(7.1, 9.0, 8.6, 7.5);
            line(10.1, 9.0, 8.6, 7.5);
        }
        Icon::Gauge => {
            arc(8.0, 10.5, 6.5, 180.0, 180.0);
            line(8.0, 10.5, 11.6, 6.6);
        }
        Icon::Ok | Icon::Warn | Icon::Err => {}
    }
    GdipDeletePen(pen);
    let _ = p;
}

/// Draws a button, remembers where it is for clicks, returns its width.
unsafe fn button(g: P, r: &Res, ui: &mut Ui, label: &str, primary: bool, act: Act, x: f32, y: f32, sc: f32, p: &Pal) -> f32 {
    let w = r.width(label, 1) + 18.0 * sc;
    let h = 24.0 * sc;
    // primary: Sondar blue, like the dashboard's buttons; else a quiet tint
    rrect(g, x, y, w, h, 12.0 * sc, if primary { BLUE } else { p.ghost }, 0, 0.0);
    text(g, label, r.bold, r.one, RectF { x: x + 9.0 * sc - 1.0 * sc, y, w, h }, if primary { 0xFFFFFFFF } else { p.ink });
    ui.buttons.push((RectF { x, y, w, h }, act));
    w
}

// ------------------------------------------------------------------ behaviour

fn place(ui: &mut Ui) {
    unsafe {
        let mon = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(mon, &mut mi);
        let (mut dx, mut dy) = (96u32, 96u32);
        GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let w = mi.rcWork;
        // well above the bottom edge, clear of the taskbar and of floating docks
        ui.anchor = ((w.left + w.right) / 2, w.bottom - (48.0 * dx as f32 / 96.0) as i32, dx as f32 / 96.0);
    }
}

/// How long the "copied" row stays before it closes by itself.
const CARD_SECS: f32 = 6.0;

fn auto_hide_after(s: &State) -> Option<f32> {
    match s {
        State::Pasted { note: None, .. } => Some(1.4),
        State::Pasted { .. } => Some(3.5),
        State::Cancelled => Some(1.1),
        State::Card { .. } => Some(CARD_SECS),
        State::Notice { secs, .. } => Some(*secs as f32),
        _ => None,
    }
}

fn act(a: Act) {
    match a {
        Act::Close => show(State::Hidden),
        Act::Talk => crate::hook::talk(),
        Act::Keys => {
            show(State::Hidden);
            crate::tray::open_dashboard();
        }
        Act::History => {
            show(State::Hidden);
            crate::tray::open_dashboard();
        }
        Act::MicSettings | Act::SoundSettings => {
            show(State::Hidden);
            let uri = if matches!(a, Act::MicSettings) { "ms-settings:privacy-microphone" } else { "ms-settings:sound" };
            unsafe {
                windows_sys::Win32::UI::Shell::ShellExecuteW(std::ptr::null_mut(), wide("open").as_ptr(), wide(uri).as_ptr(), std::ptr::null(), std::ptr::null(), 1);
            }
        }
        Act::CopyAgain(t) => {
            crate::paste::copy(&t);
            notice(Icon::Ok, "Copied.", "", None, 2);
        }
        Act::Retry(path) => {
            show(State::Writing);
            std::thread::spawn(move || crate::retry_unsent(&path));
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => return 3, // MA_NOACTIVATE: clicking never takes focus from your app
        WM_PILL => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    let hidden = with(|sh| matches!(sh.state, State::Hidden));
                    ui.rest_ok = rest_on() && !fullscreen();
                    ui.rest_painted = false;
                    if !hidden || ui.rest_ok {
                        if ui.vis <= 0.0 {
                            place(ui);
                            ui.pal = palette();
                        }
                        ui.target = 1.0;
                        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                    } else {
                        ui.target = 0.0;
                    }
                    ui.serial = with(|sh| sh.serial);
                    SetTimer(hwnd, 1, 16, None);
                }
            });
            return 0;
        }
        WM_TIMER => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    let now = Instant::now();
                    let dt = now.duration_since(ui.last_tick);
                    ui.last_tick = now;
                    // fade in/out over ~150 ms
                    let step = 0.11;
                    ui.vis = if ui.target > ui.vis { (ui.vis + step).min(1.0) } else { (ui.vis - step).max(0.0) };
                    // mic level, smoothed: up fast, down slow
                    let raw = (crate::audio::LEVEL.load(Ordering::Relaxed) as f32 / 9000.0).min(1.0).sqrt();
                    ui.level = if raw > ui.level { ui.level * 0.4 + raw * 0.6 } else { ui.level * 0.85 + raw * 0.15 };
                    let (st, since, serial, hover) = with(|sh| (sh.state.clone(), sh.since, sh.serial, sh.hover));
                    // the pointer on a message holds its countdown
                    if hover && auto_hide_after(&st).is_some() {
                        with(|sh| sh.since += dt);
                    }
                    // states that leave by themselves: back to the resting bar
                    if let Some(secs) = auto_hide_after(&st) {
                        if since.elapsed().as_secs_f32() > secs && serial == ui.serial {
                            with(|sh| {
                                if sh.serial == serial {
                                    sh.state = State::Hidden;
                                    sh.serial += 1;
                                }
                            });
                            ui.serial = with(|sh| sh.serial);
                            ui.rest_ok = rest_on() && !fullscreen();
                            ui.rest_painted = false;
                            ui.target = if ui.rest_ok { 1.0 } else { 0.0 };
                        }
                    }
                    let (st, hinting) = with(|sh| (sh.state.clone(), sh.hover || sh.hint_until.is_some_and(|t| Instant::now() < t)));
                    let hidden = matches!(st, State::Hidden);
                    if hidden {
                        // resting: step aside for full-screen apps, follow the screen you work on
                        let ok = rest_on() && !fullscreen();
                        if ok != ui.rest_ok {
                            ui.rest_ok = ok;
                            ui.rest_painted = false;
                            ui.target = if ok { 1.0 } else { 0.0 };
                            if ok {
                                place(ui);
                                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                            }
                        } else if ok {
                            let before = ui.anchor;
                            place(ui);
                            if before != ui.anchor {
                                ui.rest_painted = false;
                            }
                        }
                    }
                    let still = hidden && !hinting && ui.rest_painted && ui.vis >= 1.0 && ui.target >= 1.0;
                    let drawn = if still { true } else { paint(hwnd, ui) };
                    if hidden && !hinting && ui.vis >= 1.0 {
                        ui.rest_painted = true;
                    }
                    let animating = matches!(st, State::Listening { .. } | State::Writing) || countdown(&st).is_some();
                    let fading = ui.vis < ui.target || (ui.vis > 0.0 && ui.vis > ui.target);
                    if !drawn || ui.vis <= 0.0 && ui.target <= 0.0 {
                        ShowWindow(hwnd, SW_HIDE);
                        if hidden && rest_on() {
                            SetTimer(hwnd, 1, 1000, None); // waiting for the full-screen app to go
                        } else {
                            KillTimer(hwnd, 1);
                        }
                    } else if animating || fading {
                        SetTimer(hwnd, 1, 33, None);
                    } else if hinting || auto_hide_after(&st).is_some() {
                        SetTimer(hwnd, 1, 100, None); // only waiting to leave
                    } else if hidden {
                        SetTimer(hwnd, 1, 1000, None); // resting: one cheap look a second, no drawing
                    } else {
                        KillTimer(hwnd, 1); // a message at rest costs nothing
                    }
                }
            });
            return 0;
        }
        WM_MOUSEMOVE => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    if !ui.tracking {
                        let mut tme = windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT {
                            cbSize: std::mem::size_of::<windows_sys::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT>() as u32,
                            dwFlags: windows_sys::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE,
                            hwndTrack: hwnd,
                            dwHoverTime: 0,
                        };
                        windows_sys::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut tme);
                        ui.tracking = true;
                        with(|sh| sh.hover = true);
                        PostMessageW(hwnd, WM_PILL, 0, 0);
                    }
                }
            });
            return 0;
        }
        0x02A3 => {
            // WM_MOUSELEAVE
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    ui.tracking = false;
                }
            });
            with(|sh| sh.hover = false);
            PostMessageW(hwnd, WM_PILL, 0, 0);
            return 0;
        }
        WM_SETCURSOR => {
            let over = hit(hwnd).is_some();
            SetCursor(LoadCursorW(std::ptr::null_mut(), if over { IDC_HAND } else { IDC_ARROW }));
            return 1;
        }
        WM_LBUTTONUP => {
            let _ = (wp, lp);
            if let Some(a) = hit(hwnd) {
                act(a);
            }
            return 0;
        }
        WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
            UI.with(|u| {
                if let Some(ui) = u.borrow_mut().as_mut() {
                    ui.pal = palette();
                    place(ui);
                }
            });
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn hit(hwnd: HWND) -> Option<Act> {
    unsafe {
        let mut pt = POINT { x: 0, y: 0 };
        GetCursorPos(&mut pt);
        ScreenToClient(hwnd, &mut pt);
        let (x, y) = (pt.x as f32, pt.y as f32);
        UI.with(|u| u.borrow().as_ref().and_then(|ui| ui.buttons.iter().find(|(r, _)| x >= r.x && x <= r.x + r.w && y >= r.y && y <= r.y + r.h).map(|(_, a)| a.clone())))
    }
}

pub fn start() {
    std::thread::spawn(|| unsafe {
        let mut token = 0usize;
        let si = StartupInput { version: 1, cb: std::ptr::null_mut(), suppress_bg: 0, suppress_ext: 0 };
        if GdiplusStartup(&mut token, &si, std::ptr::null_mut()) != 0 {
            crate::util::log("pill: GDI+ did not start");
            return;
        }
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(std::ptr::null());
        let class = wide("SondarPill");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wndproc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: inst,
            hIcon: std::ptr::null_mut(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hbrBackground: std::ptr::null_mut(),
            lpszMenuName: std::ptr::null(),
            lpszClassName: class.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            wide("Sondar").as_ptr(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        let mut ui = Ui { vis: 0.0, target: 0.0, anchor: (0, 0, 1.0), buttons: Vec::new(), level: 0.0, res: None, logo: logo_image(), t0: Instant::now(), serial: 0, pal: palette(), last_tick: Instant::now(), rest_ok: false, tracking: false, rest_painted: false };
        place(&mut ui);
        UI.with(|u| *u.borrow_mut() = Some(ui));
        HWND_PILL.store(hwnd as isize, Ordering::SeqCst);
        // the resting bar, or a state set before the window existed
        PostMessageW(hwnd, WM_PILL, 0, 0);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

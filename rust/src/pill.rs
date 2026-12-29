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
}

#[derive(Clone)]
pub enum Act {
    History,
    MicSettings,
    SoundSettings,
    Retry(String),
    CopyAgain(String),
    Close,
}

#[derive(Clone)]
pub enum State {
    Hidden,
    Listening { style: Option<String> },
    /// `style`: the style it is being written in, shown as a small grey tag
    Writing { style: Option<String> },
    Pasted { words: usize, note: Option<String>, style: Option<String> },
    Notice { icon: Icon, bold: String, dim: String, button: Option<(String, Act)>, secs: u64 },
    Card { title: String, text: String },
    Cancelled,
}

struct Shared {
    state: State,
    live: String,
    offline: bool,
    since: Instant,
    serial: u64,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);
static HWND_PILL: AtomicIsize = AtomicIsize::new(0);
const WM_PILL: u32 = WM_APP + 10;

fn with<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    let mut g = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(|| Shared { state: State::Hidden, live: String::new(), offline: false, since: Instant::now(), serial: 0 });
    f(s)
}

/// Settings > Show words in the pill. Off: only the bars while you speak, "Writing" after.
static WORDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn show(s: State) {
    with(|sh| {
        if matches!(s, State::Listening { .. }) {
            sh.live.clear();
            sh.offline = false;
            // read once per dictation: Settings runs as its own window and writes the file
            WORDS.store(crate::util::load_json("settings.json")["pill_words"].as_bool().unwrap_or(true), Ordering::Relaxed);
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
    fn GdipSetClipRect(g: P, x: f32, y: f32, w: f32, h: f32, mode: i32) -> i32;
    fn GdipResetClip(g: P) -> i32;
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
    GdipSetTextRenderingHint(g, 3); // anti-alias fitted to whole pixels: crisp letters on the solid pill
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
        // Segoe UI, the Windows font; pixel-fitted so it stays sharp on the black pill
        let (reg, bold, small) = (font(13.0, 0), font(13.0, 1), font(11.5, 0));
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
        self.wrapped_height_in(s, width, self.reg)
    }
    unsafe fn wrapped_height_in(&self, s: &str, width: f32, font: P) -> f32 {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut out = RectF::default();
        let r = RectF { x: 0.0, y: 0.0, w: width, h: 10000.0 };
        GdipMeasureString(self.m_g, w.as_ptr(), w.len() as i32, font, &r, self.wrap, &mut out, std::ptr::null_mut(), std::ptr::null_mut());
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
    palette_solid()
}

fn palette_solid() -> Pal {
    // solid ink in light and dark alike, so the desktop never shows through; Sondar blue only in the wave
    Pal { bg: 0xFF111216, edge: 0x1AFFFFFF, ink: 0xFFFFFFFF, dim: 0x8CFFFFFF, bars: 0xFF4C8DFF, ghost: 0x1FFFFFFF }
}
/// how wide your words may get inside the pill (logical px)
const TICK_W: f32 = 165.0; // about five words
const BLUE: u32 = 0xFF2F6BF0;
const GREEN: u32 = 0xFF2BB673;
const RED: u32 = 0xFFE5484D;

// ------------------------------------------------------------------ the window's own state (pill thread only)

struct Ui {
    vis: f32,
    target: f32,
    anchor: (i32, i32, f32), // centre x, bottom of the work area, scale
    buttons: Vec<(RectF, Act)>,
    level: f32,
    /// how loud this mic gets when you talk, learned as you speak: quiet laptop mics fill the bars too
    peak: f32,
    res: Option<Res>,
    logo: P,
    t0: Instant,
    serial: u64,
    pal: Pal,
    /// what was on show, so it fades out whole instead of shrinking to a sliver
    last: Option<(State, String, bool, Instant)>,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
}

enum It {
    Logo,
    Bars,
    Txt { s: String, k: u8, color: u32, maxw: f32, fade: bool, shimmer: bool },
    Tag(String),
    /// your words inside the pill: a fixed-width window, the newest on the right, gliding left as you talk
    Ticker { s: String, shimmer: bool },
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
        Icon::Ok => GREEN,
        Icon::Warn => 0x8CFFFFFF,
        Icon::Err => RED,
    }
}


fn row_for(state: &State, live: &str, offline: bool, since: Instant, p: &Pal) -> (Vec<It>, f32, f32) {
    let live = if WORDS.load(Ordering::Relaxed) { live } else { "" };
    // items, left padding, right padding (logical px)
    let s = |t: &str| t.to_string();
    match state {
        State::Listening { style } => {
            let mut v = vec![It::Bars, It::Gap(10.0)];
            if !live.trim().is_empty() {
                v.push(It::Ticker { s: live.trim().to_string(), shimmer: false });
            } else if offline {
                v.push(It::Txt { s: s("Offline. Recording, sends when you stop"), k: 0, color: p.dim, maxw: 300.0, fade: false, shimmer: false });
            } else {
                v.pop(); // no words yet: just the wave
            }
            if !matches!(v.last(), Some(It::Gap(_))) {
                v.push(It::Gap(10.0));
            }
            if let Some(st) = style {
                v.push(It::Tag(st.clone()));
            } else if let Some(It::Gap(_)) = v.last() {
                v.pop();
            }
            let _ = since;
            (v, 12.0, 14.0)
        }
        State::Writing { style } => {
            let first = if live.trim().is_empty() {
                It::Txt { s: s("Writing"), k: 0, color: p.ink, maxw: 190.0, fade: false, shimmer: true }
            } else {
                It::Ticker { s: live.trim().to_string(), shimmer: true }
            };
            if let Some(st) = style {
                return (vec![first, It::Gap(10.0), It::Tag(st.clone())], 14.0, 14.0);
            }
            if matches!(first, It::Ticker { .. }) {
                return (vec![first], 14.0, 14.0);
            }
            let t = s("Writing");
            (vec![It::Txt { s: t, k: 0, color: p.ink, maxw: 190.0, fade: false, shimmer: true }], 14.0, 14.0)
        }
        State::Pasted { words, note, style } => {
            let mut v = vec![It::Txt { s: s("Pasted"), k: 0, color: p.ink, maxw: 200.0, fade: false, shimmer: false }, It::Gap(6.0)];
            match note {
                Some(n) => v.push(It::Txt { s: n.clone(), k: 0, color: p.dim, maxw: 300.0, fade: false, shimmer: false }),
                None => v.push(It::Txt { s: format!("{words} word{}", if *words == 1 { "" } else { "s" }), k: 2, color: p.dim, maxw: 120.0, fade: false, shimmer: false }),
            }
            if let Some(st) = style {
                v.push(It::Gap(8.0));
                v.push(It::Tag(st.clone()));
            }
            (v, 16.0, 16.0)
        }
        State::Notice { icon, bold, dim, button, .. } => {
            let mut v = vec![It::Ico(*icon), It::Gap(8.0), It::Txt { s: bold.clone(), k: 0, color: p.ink, maxw: 280.0, fade: false, shimmer: false }];
            if !dim.is_empty() {
                v.push(It::Gap(4.0));
                v.push(It::Txt { s: dim.clone(), k: 0, color: p.dim, maxw: 280.0, fade: false, shimmer: false });
            }
            let right = if let Some((l, a)) = button {
                v.push(It::Gap(10.0));
                v.push(It::Btn(l.clone(), false, a.clone()));
                4.0
            } else {
                14.0
            };
            (v, 13.0, right)
        }
        State::Cancelled => (vec![It::Txt { s: s("Cancelled"), k: 0, color: p.dim, maxw: 200.0, fade: false, shimmer: false }], 14.0, 14.0),
        State::Hidden | State::Card { .. } => (vec![], 0.0, 0.0),
    }
}

// ------------------------------------------------------------------ drawing

/// Draws the current state into a fresh buffer and hands it to Windows. Returns false when nothing to show.
unsafe fn paint(hwnd: HWND, ui: &mut Ui) -> bool {
    let (mut state, mut live, mut offline, mut since) = with(|sh| (sh.state.clone(), sh.live.clone(), sh.offline, sh.since));
    if matches!(state, State::Hidden) {
        match (&ui.last, ui.vis > 0.0) {
            (Some(l), true) => (state, live, offline, since) = l.clone(),
            _ => {
                ui.last = None;
                return false;
            }
        }
    } else {
        ui.last = Some((state.clone(), live.clone(), offline, since));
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
    let card = if let State::Card { title, text: body } = &state { Some((title.clone(), body.clone())) } else { None };
    let (items, lp, rp) = row_for(&state, &live, offline, since, p);
    let mut widths = Vec::with_capacity(items.len());
    let mut texts: Vec<(String, bool)> = Vec::with_capacity(items.len());
    for it in &items {
        let (w, tx) = match it {
            It::Logo => (30.0 * sc, (String::new(), false)),
            It::Bars => (16.0 * sc, (String::new(), false)),
            It::Gap(g) => (g * sc, (String::new(), false)),
            It::Ico(_) => (7.0 * sc, (String::new(), false)),
            It::Tag(s) => (r.width(s, 0), (String::new(), false)),
            It::Ticker { s, .. } => (r.width(s, 0).min(TICK_W * sc), (String::new(), false)),
            It::Btn(s, ..) => (r.width(s, 1) + 18.0 * sc, (String::new(), false)),
            It::Txt { s, k, maxw, fade, .. } => {
                let (fit, cut) = if *fade { tail_fit(r, s, *k, maxw * sc) } else { (s.clone(), false) };
                (r.width(&fit, *k).min(maxw * sc), (fit, cut))
            }
        };
        widths.push(w);
        texts.push(tx);
    }
    let (pw, ph) = if let Some((title, _)) = &card {
        let note = if title == "Copied" { r.width(NO_FIELD, 0) + 6.0 * sc - (r.width(title, 1) - r.width(title, 0)) } else { 0.0 };
        ((29.0 + 10.0 + 22.0 + 7.0) * sc + r.width(title, 1) + note, 36.0 * sc)
    } else {
        ((lp + rp) * sc + widths.iter().sum::<f32>(), 32.0 * sc)
    };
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

    // ---- shadow, glass, edge
    let (x0, y0) = (((ww as f32) - pw) / 2.0, (wh as f32) - m - ph);
    for i in 0..6 {
        let f = i as f32;
        let a = (0.045 * (1.0 - f / 6.0) * 255.0) as u32;
        rrect(g, x0 - f * 1.4 * sc, y0 - f * 1.0 * sc + 3.0 * sc, pw + f * 2.8 * sc, ph + f * 2.0 * sc, ph / 2.0 + f * 1.4 * sc, a << 24, 0, 0.0);
    }
    let radius = ph / 2.0;
    rrect(g, x0, y0, pw, ph, radius, p.bg, p.edge, 1.0 * sc);

    if let Some((title, _)) = card {
        // ---- copied: one small row that says so, and an X to close it
        let cy = y0 + ph / 2.0;
        text(g, &title, r.reg, r.one, RectF { x: x0 + 16.0 * sc, y: y0, w: pw, h: ph }, p.ink);
        if title == "Copied" {
            // why it copied: nothing to type into was in focus
            let tx = x0 + 16.0 * sc + r.width(&title, 0) + 6.0 * sc;
            text(g, NO_FIELD, r.reg, r.one, RectF { x: tx, y: y0, w: pw, h: ph }, p.dim);
        }
        let d = 22.0 * sc;
        let (bx, by) = (x0 + pw - 7.0 * sc - d, cy - d / 2.0);
        let mut pen = std::ptr::null_mut();
        GdipCreatePen1(with_alpha(p.ink, 0.6), 1.5 * sc, 2, &mut pen);
        let (mx, my, k) = (bx + d / 2.0, cy, 3.5 * sc);
        GdipDrawLine(g, pen, mx - k, my - k, mx + k, my + k);
        GdipDrawLine(g, pen, mx - k, my + k, mx + k, my - k);
        GdipDeletePen(pen);
        // a ring round the X empties as the card's time runs out
        let left = (1.0 - since.elapsed().as_secs_f32() / CARD_SECS).clamp(0.0, 1.0);
        let rr = d / 2.0 - 1.5 * sc;
        let (ax, ay) = (mx - rr, my - rr);
        let mut track = std::ptr::null_mut();
        GdipCreatePen1(p.ghost, 2.0 * sc, 2, &mut track);
        GdipDrawArc(g, track, ax, ay, rr * 2.0, rr * 2.0, 0.0, 360.0);
        GdipDeletePen(track);
        if left > 0.0 {
            let mut arc = std::ptr::null_mut();
            GdipCreatePen1(p.bars, 2.0 * sc, 2, &mut arc);
            GdipDrawArc(g, arc, ax, ay, rr * 2.0, rr * 2.0, -90.0, 360.0 * left);
            GdipDeletePen(arc);
        }
        ui.buttons.push((RectF { x: bx, y: by, w: d, h: d }, Act::Close));
    } else {
        // ---- one row
        let mut x = x0 + lp * sc;
        let cy = y0 + ph / 2.0;
        for (i, it) in items.iter().enumerate() {
            let w = widths[i];
            match it {
                It::Logo => {
                    GdipDrawImageRect(g, ui.logo, x, cy - 15.0 * sc, 30.0 * sc, 30.0 * sc);
                }
                It::Bars => {
                    let lvl = ui.level;
                    for b in 0..4 {
                        // each bar dances at its own speed, so speech looks alive, not a pulsing block
                        let wave = 0.35 + 0.65 * ((t * [11.0, 14.5, 12.5, 16.0][b] + b as f32 * 1.7).sin()).abs();
                        let shape = [0.7, 1.0, 0.85, 0.6][b];
                        let idle = 1.2 * ((t * 2.2 + b as f32 * 0.9).sin() + 1.0); // a soft breath when quiet, never flat dots
                        let h = (4.0 + idle * (1.0 - lvl) + 16.0 * lvl * wave * shape) * sc;
                        rrect(g, x + b as f32 * 4.5 * sc, cy - h / 2.0, 2.0 * sc, h, 1.0 * sc, p.bars, 0, 0.0);
                    }
                }
                It::Gap(_) => {}
                It::Ico(k) => draw_icon(g, r, *k, x, cy - 3.5 * sc, sc),
                It::Tag(s) => {
                    text(g, s, r.reg, r.one, RectF { x, y: y0, w: w + 4.0, h: ph }, p.bars);
                }
                It::Btn(s, primary, a) => {
                    button(g, r, ui, s, *primary, a.clone(), x, cy - 12.0 * sc, sc, p);
                }
                It::Ticker { s, shimmer } => {
                    // the newest word always at the right edge, shown the moment it is heard; older words fade out on the left
                    let tw = r.width(s, 0);
                    let off = (w - tw).min(0.0);
                    GdipSetClipRect(g, x, y0, w, ph, 0);
                    let rect = RectF { x: x + off, y: y0, w: tw + 8.0 * sc, h: ph };
                    let brush = if *shimmer {
                        let span = w + 160.0 * sc;
                        let off = x - span + ((t * 0.9).fract() * 2.0 * span);
                        let dimc = with_alpha(p.ink, 0.45);
                        gradient(off, off + span, &[(0.0, dimc), (0.4, dimc), (0.5, p.ink), (0.6, dimc), (1.0, dimc)])
                    } else if off < -0.5 {
                        gradient(x, x + w, &[(0.0, with_alpha(p.ink, 0.0)), (0.14, p.ink), (1.0, p.ink)])
                    } else {
                        gradient(x, x + w, &[(0.0, p.ink), (1.0, p.ink)])
                    };
                    text_with(g, s, r.reg, r.one, rect, brush);
                    GdipDeleteBrush(brush);
                    GdipResetClip(g);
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
    }

    // ---- to the screen: slide up 8 px and fade in
    GdipDeleteGraphics(g);
    GdipDisposeImage(img);
    let e = ui.vis * ui.vis * (3.0 - 2.0 * ui.vis);
    let pos = POINT { x: ui.anchor.0 - ww / 2, y: ui.anchor.1 - wh - (4.0 * sc) as i32 + ((1.0 - e) * 4.0 * sc) as i32 + m as i32 };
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

unsafe fn draw_icon(g: P, _r: &Res, k: Icon, x: f32, y: f32, sc: f32) {
    // a 7 px dot: green done, amber look, red problem
    let mut b = std::ptr::null_mut();
    GdipCreateSolidFill(icon_color(k), &mut b);
    GdipFillEllipse(g, b, x, y, 7.0 * sc, 7.0 * sc);
    GdipDeleteBrush(b);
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
const NO_FIELD: &str = "· no text box in focus";

fn auto_hide_after(s: &State) -> Option<f32> {
    match s {
        State::Pasted { note: None, .. } => Some(1.1),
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
            show(State::Writing { style: None });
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
                    let visible = with(|sh| !matches!(sh.state, State::Hidden));
                    if visible {
                        if ui.vis <= 0.0 {
                            place(ui);
                            ui.pal = palette();
                            ui.last = None;
                            paint(hwnd, ui); // the new state, still see-through, before the window shows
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
                    // snap in over two frames (~32 ms), out over ~80 ms
                    // only move when not there yet: at rest it must stay exactly put (it used to blink 1.0 -> 0.8 -> 1.0)
                    if ui.target > ui.vis {
                        ui.vis = (ui.vis + 0.5).min(1.0);
                    } else if ui.target < ui.vis {
                        ui.vis = (ui.vis - 0.2).max(0.0);
                    }
                    // mic level, smoothed: up fast, down slow
                    // the bars follow your voice against your own mic's loudness, not a fixed number:
                    // the loudest recent sound sets full height (fading over a few seconds), room noise stays below the floor
                    let loud = crate::audio::LEVEL.load(Ordering::Relaxed) as f32;
                    ui.peak = (ui.peak * 0.99).max(loud).max(700.0);
                    let raw = ((loud - 120.0).max(0.0) / (ui.peak - 120.0)).min(1.0).sqrt();
                    ui.level = if raw > ui.level { ui.level * 0.2 + raw * 0.8 } else { ui.level * 0.7 + raw * 0.3 };
                    // states that leave by themselves
                    let (st, since, serial) = with(|sh| (sh.state.clone(), sh.since, sh.serial));
                    if let Some(secs) = auto_hide_after(&st) {
                        if since.elapsed().as_secs_f32() > secs && serial == ui.serial {
                            with(|sh| {
                                if sh.serial == serial {
                                    sh.state = State::Hidden;
                                    sh.serial += 1;
                                }
                            });
                            ui.target = 0.0;
                        }
                    }
                    let drawn = paint(hwnd, ui);
                    let animating = matches!(st, State::Listening { .. } | State::Writing { .. } | State::Card { .. });
                    if ui.vis <= 0.0 && ui.target <= 0.0 || !drawn {
                        ShowWindow(hwnd, SW_HIDE);
                        KillTimer(hwnd, 1);
                    } else if !animating && ui.vis >= 1.0 && auto_hide_after(&st).is_none() {
                        KillTimer(hwnd, 1); // a card at rest costs nothing
                    } else if !animating && ui.vis >= 1.0 {
                        SetTimer(hwnd, 1, 100, None); // only waiting to leave
                    } else if ui.vis != ui.target {
                        SetTimer(hwnd, 1, 16, None); // opening or closing: every frame
                    } else {
                        SetTimer(hwnd, 1, 33, None);
                    }
                }
            });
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
        let mut ui = Ui { vis: 0.0, target: 0.0, anchor: (0, 0, 1.0), buttons: Vec::new(), level: 0.0, peak: 900.0, res: None, logo: logo_image(), t0: Instant::now(), serial: 0, pal: palette(), last: None };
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

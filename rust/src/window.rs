//! The window around the dashboard and the setup: our own title bar on Windows' glass, and the mouse, keys, touch,
//! clipboard and drawing that Slint's light renderer leaves to the program.
//!
//! One rule keeps it from crashing: nothing is borrowed while Slint or Windows runs, because both can come back into this
//! window before they return. So what a message changes sits in cells, and links open only after Slint is done.
use std::arch::x86_64::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType, TargetPixel};
use slint::platform::{Clipboard, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent, WindowEventDispatchResult};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, SharedString};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAREX, APPBARDATA};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::tray::{icon, wide};
use crate::ui::{App, Setup, T};

/// One pixel in Windows' own order (blue, green, red, alpha, premultiplied), so the renderer draws straight into the
/// picture Windows shows: one copy of the window in memory instead of two.
#[repr(transparent)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Bgra(pub u32);

impl TargetPixel for Bgra {
    fn blend(&mut self, c: PremultipliedRgbaColor) {
        // two of the four colours at a time, each with 8 free bits above it: old * a / 255, rounded, + new, at most 255
        const TWO: u32 = 0x00ff_00ff;
        let a = 255 - c.alpha as u32;
        let mix = |old: u32, new: u32| {
            let x = (old & TWO) * a + 0x0080_0080;
            let x = (((x + ((x >> 8) & TWO)) >> 8) & TWO) + new;
            (x | ((x >> 8) & 0x0001_0001) * 255) & TWO
        };
        let (red_blue, alpha_green) = ((c.red as u32) << 16 | c.blue as u32, (c.alpha as u32) << 16 | c.green as u32);
        self.0 = mix(self.0, red_blue) | mix(self.0 >> 8, alpha_green) << 8;
    }
    /// The same, four pixels at a time: most of a page is large areas of one see-through colour.
    fn blend_slice(line: &mut [Self], c: PremultipliedRgbaColor) {
        if c.alpha == 255 {
            return line.fill(Self::from_rgb(c.red, c.green, c.blue));
        }
        // four pixels are 16 bytes, and any bytes are pixels; every x86-64 processor has these instructions
        let (first, fours, last) = unsafe { line.align_to_mut::<__m128i>() };
        first.iter_mut().chain(last).for_each(|p| p.blend(c));
        unsafe {
            let (zero, a, half) = (_mm_setzero_si128(), _mm_set1_epi16(255 - c.alpha as i16), _mm_set1_epi16(128));
            let new = _mm_set1_epi32(i32::from_le_bytes([c.blue, c.green, c.red, c.alpha]));
            let mix = |old| {
                let x = _mm_add_epi16(_mm_mullo_epi16(old, a), half);
                _mm_srli_epi16::<8>(_mm_add_epi16(x, _mm_srli_epi16::<8>(x)))
            };
            for p in fours {
                *p = _mm_adds_epu8(_mm_packus_epi16(mix(_mm_unpacklo_epi8(*p, zero)), mix(_mm_unpackhi_epi8(*p, zero))), new);
            }
        }
    }
    fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Bgra(0xff00_0000 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }
    fn background() -> Self {
        Bgra(0)
    }
}

// ------------------------------------------------------------------ what Slint asks of Windows

/// Stand-ins for the clock, the clipboard, the keys held down, the links opened and closing: tests and pictures use a page
/// that is not on the screen, and must not touch the real ones.
#[derive(Default)]
pub struct Pretend {
    pub clock: Duration,
    pub clip: String,
    pub held: [bool; 3],
    pub opened: Vec<String>,
    pub closed: bool,
}

thread_local! {
    /// the window Slint has just asked for: `load` takes it from here
    static CANVAS: Cell<Option<Rc<MinimalSoftwareWindow>>> = const { Cell::new(None) };
    pub static PRETEND: RefCell<Option<Pretend>> = const { RefCell::new(None) };
}

/// Does it with the stand-ins, if there are any.
pub fn pretend<R>(f: impl FnOnce(&mut Pretend) -> R) -> Option<R> {
    PRETEND.with_borrow_mut(|p| p.as_mut().map(f))
}

struct Plat(Instant);

impl Platform for Plat {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let w = MinimalSoftwareWindow::new(RepaintBufferType::ReusedBuffer);
        CANVAS.set(Some(w.clone()));
        Ok(w)
    }
    fn duration_since_start(&self) -> Duration {
        pretend(|p| p.clock).unwrap_or_else(|| self.0.elapsed())
    }
    fn click_interval(&self) -> Duration {
        Duration::from_millis(unsafe { GetDoubleClickTime() } as u64)
    }
    fn cursor_flash_cycle(&self) -> Duration {
        match unsafe { GetCaretBlinkTime() } {
            0 | u32::MAX => Duration::ZERO, // Windows is set not to let it blink
            ms => Duration::from_millis(ms as u64 * 2),
        }
    }
    fn clipboard_text(&self, which: Clipboard) -> Option<String> {
        if which == Clipboard::DefaultClipboard { clipboard() } else { None }
    }
    fn set_clipboard_text(&self, text: &str, which: Clipboard) {
        if which == Clipboard::DefaultClipboard {
            copy(text);
        }
    }
}

/// The text on the clipboard.
pub fn clipboard() -> Option<String> {
    pretend(|p| Some(p.clip.clone())).unwrap_or_else(|| {
        let text = crate::paste::get_text()?;
        Some(String::from_utf16_lossy(&text).trim_end_matches('\0').to_string())
    })
}

pub fn copy(text: &str) -> bool {
    pretend(|p| p.clip = text.to_string()).is_some() || crate::paste::copy(text)
}

/// Opens a web page, a file or a page of Windows Settings, as soon as Slint is done with the click.
pub fn go(what: String) {
    if pretend(|p| p.opened.push(what.clone())).is_none() {
        later(move || crate::util::open_link(&what));
    }
}

/// Makes a page. Its window is only a picture in memory until `open` puts it on the screen.
pub fn load<C: ComponentHandle>(make: impl FnOnce() -> Result<C, PlatformError>) -> Option<(C, Rc<MinimalSoftwareWindow>)> {
    let _ = slint::platform::set_platform(Box::new(Plat(Instant::now()))); // once for each thread; the second time changes nothing
    let page = make().ok()?;
    page.show().ok()?;
    Some((page, CANVAS.take()?))
}

/// The Sondar logo, 64 x 64.
pub fn logo() -> slint::Image {
    let mut px = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(64, 64);
    px.make_mut_bytes().copy_from_slice(include_bytes!("../assets/logo-64.rgba"));
    slint::Image::from_rgba8(px)
}

// ------------------------------------------------------------------ the window

pub enum Ui {
    Main(App),
    Setup(Setup),
}

impl Ui {
    pub fn t(&self) -> T<'_> {
        match self {
            Ui::Main(a) => a.global::<T>(),
            Ui::Setup(s) => s.global::<T>(),
        }
    }
    /// Esc: true when it closed something on the page, or when the page has to stay.
    fn back(&self) -> bool {
        match self {
            Ui::Main(a) => a.invoke_back(),
            Ui::Setup(s) => s.invoke_back(),
        }
    }
    /// Enter, when nothing on the page took it: what the page's main button does.
    fn enter(&self) {
        if let Ui::Setup(s) = self {
            s.invoke_enter();
        }
    }
    fn may_close(&self) -> bool {
        !matches!(self, Ui::Setup(s) if s.get_step() == 4) // half installed is worse than waiting a second
    }
}

const BAR: f32 = 40.0; // the title bar and its buttons, as in ui.rs
const BTN: f32 = 46.0;
const TICK: usize = 1; // timers: the next thing that moves by itself
const LOOK: usize = 2; // has another part of Sondar written something?
const END: usize = 3; // closes by itself, to measure the memory
const WM_JOBS: u32 = WM_APP + 1;
/// from Sondar's other part: show this page
const WM_PAGE: u32 = WM_APP + 2;

pub struct Win {
    pub ui: Ui,
    canvas: Rc<MinimalSoftwareWindow>,
    hwnd: Cell<HWND>,
    pub pixels: RefCell<Vec<Bgra>>,
    size: Cell<(u32, u32)>,
    /// the picture is new: all of it has to be drawn
    fresh: Cell<bool>,
    scale: Cell<f32>,
    /// None: it keeps its size
    smallest: Option<(f32, f32)>,
    /// our own window buttons: the one under the mouse, and the one held down
    hover: Cell<i32>,
    pressed: Cell<i32>,
    /// Shift, Ctrl and Alt, as Slint knows them
    held: Cell<[bool; 3]>,
    /// the first half of an emoji: Windows sends it in two messages
    half: Cell<u16>,
    at: Cell<(i32, i32)>,
    /// the left button is down on the page
    down: Cell<bool>,
    icons: Cell<[HICON; 2]>,
    look: Cell<Option<fn()>>,
}

thread_local!(static WIN: RefCell<Option<Rc<Win>>> = const { RefCell::new(None) });

pub fn win() -> Option<Rc<Win>> {
    WIN.with_borrow(Clone::clone)
}

/// The dashboard, if that is what this window shows.
pub fn app() -> Option<App> {
    match &win()?.ui {
        Ui::Main(a) => Some(a.clone_strong()),
        Ui::Setup(_) => None,
    }
}

type Job = Box<dyn FnOnce() + Send>;
static JOBS: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());
static NOW: AtomicIsize = AtomicIsize::new(0);

/// Runs on the window's own thread as soon as that is free: what another thread has found out, and everything that may
/// let Windows run messages meanwhile, like opening a web page.
pub fn later(job: impl FnOnce() + Send + 'static) {
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).push_back(Box::new(job));
    unsafe { PostMessageW(NOW.load(Ordering::Relaxed) as HWND, WM_JOBS, 0, 0) };
}

pub fn run_jobs() {
    loop {
        let job = JOBS.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
        match job {
            Some(j) => j(),
            None => return,
        }
    }
}

/// Windows dark or light, as set in Settings > Personalization > Colors (apps).
pub fn system_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let val = wide("AppsUseLightTheme");
    let (mut v, mut n) = (1u32, 4u32);
    unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), val.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut _ as _, &mut n) };
    v == 0
}

/// Shift, Ctrl and Alt right now. AltGr (Ctrl + Alt) is there to write letters: it counts as none of them.
fn held_now() -> [bool; 3] {
    pretend(|p| p.held).unwrap_or_else(|| {
        let down = |k: u16| unsafe { GetKeyState(k as i32) } < 0;
        let (shift, ctrl, alt) = (down(VK_SHIFT), down(VK_CONTROL), down(VK_MENU));
        [shift, ctrl && !alt, alt && !ctrl]
    })
}

impl Win {
    /// The page with a picture to draw into, not on the screen yet.
    pub fn new(ui: Ui, canvas: Rc<MinimalSoftwareWindow>, smallest: Option<(f32, f32)>) -> Rc<Win> {
        let win = Rc::new(Win {
            ui,
            canvas,
            hwnd: Cell::new(std::ptr::null_mut()),
            pixels: RefCell::default(),
            size: Cell::default(),
            fresh: Cell::new(true),
            scale: Cell::new(1.0),
            smallest,
            hover: Cell::default(),
            pressed: Cell::default(),
            held: Cell::default(),
            half: Cell::default(),
            at: Cell::default(),
            down: Cell::default(),
            icons: Cell::new([std::ptr::null_mut(); 2]),
            look: Cell::new(None),
        });
        WIN.set(Some(win.clone()));
        win
    }

    /// Hands an event to the page. true: something on it took the event.
    pub fn send(&self, e: WindowEvent) -> bool {
        self.canvas.window().dispatch_event_with_result(e).is_ok_and(|r| r == WindowEventDispatchResult::Accepted)
    }

    // -------------------------------------------------------------- drawing

    pub fn scale_to(&self, scale: f32) {
        self.scale.set(scale);
        self.send(WindowEvent::ScaleFactorChanged { scale_factor: scale });
        self.size.set((0, 0)); // the same number of pixels is another size now
    }

    pub fn size_to(&self, w: u32, h: u32) {
        if w == 0 || h == 0 || self.size.replace((w, h)) == (w, h) {
            return;
        }
        *self.pixels.borrow_mut() = vec![Bgra(0); w as usize * h as usize];
        self.ui.t().set_room(w as f32 / self.scale.get());
        self.fresh.set(true);
        self.canvas.set_size(PhysicalSize::new(w, h));
        self.canvas.request_redraw();
    }

    /// Draws what has changed, and only that.
    pub fn draw(&self) {
        slint::platform::update_timers_and_animations();
        let w = self.size.get().0 as usize;
        if w > 0 {
            self.canvas.draw_if_needed(|r| {
                if self.fresh.take() {
                    r.set_repaint_buffer_type(RepaintBufferType::NewBuffer); // it forgets what the old picture showed
                    r.set_repaint_buffer_type(RepaintBufferType::ReusedBuffer);
                }
                let Ok(mut px) = self.pixels.try_borrow_mut() else { return };
                let drawn = r.render(px.as_mut_slice(), w);
                let (at, size) = (drawn.bounding_box_origin(), drawn.bounding_box_size());
                self.show_again(RECT { left: at.x, top: at.y, right: at.x + size.width as i32, bottom: at.y + size.height as i32 });
            });
        }
        self.set_clock();
    }

    /// All of it again: for the tests, which compare it with what was drawn piece by piece.
    #[cfg(test)]
    pub fn draw_all(&self) {
        self.fresh.set(true);
        self.canvas.request_redraw();
        self.draw();
    }

    fn show_again(&self, part: RECT) {
        let hwnd = self.hwnd.get();
        if !hwnd.is_null() {
            unsafe { InvalidateRect(hwnd, &part, 0) };
        }
    }

    /// Wakes up when the next thing moves by itself: an animation, the text cursor, a "Copied" that goes away again.
    fn set_clock(&self) {
        let hwnd = self.hwnd.get();
        if hwnd.is_null() {
            return;
        }
        let moving = self.canvas.window().has_active_animations();
        let next = if moving { Some(10) } else { slint::platform::duration_until_next_timer_update().map(|d| d.as_millis() as u32) };
        unsafe {
            match next {
                Some(ms) => SetTimer(hwnd, TICK, ms.max(10), None),
                None => KillTimer(hwnd, TICK) as usize,
            };
        }
    }

    unsafe fn paint(&self, hwnd: HWND) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let hdc = BeginPaint(hwnd, &mut ps);
        let (w, h) = self.size.get();
        let r = ps.rcPaint;
        let (top, bottom) = (r.top.max(0), r.bottom.min(h as i32));
        if let (Ok(px), true) = (self.pixels.try_borrow(), bottom > top) {
            let rows = (bottom - top) as u32;
            let mut bmi: BITMAPINFO = std::mem::zeroed();
            bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            bmi.bmiHeader.biWidth = w as i32;
            bmi.bmiHeader.biHeight = -(rows as i32); // the first line is the top one
            bmi.bmiHeader.biPlanes = 1;
            bmi.bmiHeader.biBitCount = 32;
            let first = px[top as usize * w as usize..].as_ptr();
            SetDIBitsToDevice(hdc, r.left, top, (r.right - r.left) as u32, rows, r.left, 0, 0, rows, first as _, &bmi, DIB_RGB_COLORS);
        }
        EndPaint(hwnd, &ps);
    }

    /// Dark or light, how strong the glass is, and whether things may move: all as Windows and Settings say.
    pub fn restyle(&self) {
        let dark = system_dark();
        let t = self.ui.t();
        t.set_dark(dark);
        t.set_glass(crate::util::load_json("settings.json")["glass"].as_i64().unwrap_or(0).clamp(0, 3) as i32);
        let hwnd = self.hwnd.get();
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let mut moves: BOOL = 1;
            SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut moves as *mut _ as _, 0);
            t.set_calm(moves == 0);
            let d: BOOL = dark as BOOL;
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, &d as *const _ as _, 4);
            // Windows 11's own Acrylic blurs whatever is behind the window. It stays while you work elsewhere because
            // the window always says it is active (WM_NCACTIVATE). Older Windows has none: then we paint a plain colour.
            let backdrop: i32 = 3;
            t.set_solid(DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE as u32, &backdrop as *const _ as _, 4) < 0);
        }
    }

    unsafe fn icons_for(&self, dpi: u32) {
        let hwnd = self.hwnd.get();
        let new = [icon(GetSystemMetricsForDpi(SM_CXICON, dpi)), icon(GetSystemMetricsForDpi(SM_CXSMICON, dpi))];
        SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, new[0] as isize);
        SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, new[1] as isize);
        for old in self.icons.replace(new) {
            if !old.is_null() {
                DestroyIcon(old);
            }
        }
    }

    // -------------------------------------------------------------- mouse and touch

    fn spot(&self, x: i32, y: i32) -> LogicalPosition {
        LogicalPosition::new(x as f32 / self.scale.get(), y as f32 / self.scale.get())
    }

    pub fn mouse_to(&self, x: i32, y: i32) {
        self.over_button(0);
        if self.at.replace((x, y)) != (x, y) {
            self.ui.t().set_cursor(0); // whatever is under the mouse says it again if it wants another one
        }
        self.send(WindowEvent::PointerMoved { position: self.spot(x, y) });
        self.draw();
    }

    pub fn mouse_down(&self, x: i32, y: i32, finger: bool) {
        let t = self.ui.t();
        t.set_keys(false);
        t.set_touch(finger);
        self.sync_held(); // Shift + click marks text
        self.send(WindowEvent::PointerPressed { position: self.spot(x, y), button: PointerEventButton::Left });
        self.draw();
    }

    pub fn mouse_up(&self, x: i32, y: i32) {
        self.send(WindowEvent::PointerReleased { position: self.spot(x, y), button: PointerEventButton::Left });
        self.draw();
    }

    pub fn wheel(&self, x: i32, y: i32, dy: f32) {
        self.send(WindowEvent::PointerScrolled { position: self.spot(x, y), delta_x: 0.0, delta_y: dy });
        self.draw();
    }

    fn mouse_gone(&self) {
        self.over_button(0);
        self.send(WindowEvent::PointerExited);
        self.draw();
    }

    fn show_cursor(&self) {
        let which = match self.ui.t().get_cursor() {
            1 => IDC_HAND,
            2 => IDC_IBEAM,
            _ => IDC_ARROW,
        };
        unsafe { SetCursor(LoadCursorW(std::ptr::null_mut(), which)) };
    }

    fn over_button(&self, b: i32) {
        if self.hover.replace(b) != b {
            self.ui.t().set_hover(b);
            self.draw();
        }
    }

    fn hold_button(&self, b: i32) -> i32 {
        let was = self.pressed.replace(b);
        self.ui.t().set_pressed(b);
        self.draw();
        was
    }

    // -------------------------------------------------------------- keys

    fn sync_held(&self) {
        let now = held_now();
        let old = self.held.replace(now);
        for (i, k) in [Key::Shift, Key::Control, Key::Alt].into_iter().enumerate() {
            if old[i] != now[i] {
                let text: SharedString = k.into();
                self.send(if now[i] { WindowEvent::KeyPressed { text } } else { WindowEvent::KeyReleased { text } });
            }
        }
    }

    fn key(&self, text: SharedString, again: bool) -> bool {
        let t = text.clone();
        let taken = self.send(if again { WindowEvent::KeyPressRepeated { text: t } } else { WindowEvent::KeyPressed { text: t } });
        self.send(WindowEvent::KeyReleased { text });
        taken
    }

    /// A key that writes no letter, or a letter with Ctrl. false: it is not for us.
    pub fn key_down(&self, vk: u16, again: bool) -> bool {
        self.sync_held();
        let walks = matches!(vk, VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_PRIOR | VK_NEXT | VK_HOME | VK_END);
        let text: SharedString = match vk {
            VK_TAB => Key::Tab.into(),
            VK_UP => Key::UpArrow.into(),
            VK_DOWN => Key::DownArrow.into(),
            VK_LEFT => Key::LeftArrow.into(),
            VK_RIGHT => Key::RightArrow.into(),
            VK_PRIOR => Key::PageUp.into(),
            VK_NEXT => Key::PageDown.into(),
            VK_HOME => Key::Home.into(),
            VK_END => Key::End.into(),
            VK_RETURN => Key::Return.into(),
            VK_BACK => Key::Backspace.into(),
            VK_DELETE => Key::Delete.into(),
            VK_ESCAPE => Key::Escape.into(),
            VK_A..=VK_Z if self.held.get()[1] => ((vk as u8 + 32) as char).to_string().into(),
            _ => return false,
        };
        if walks {
            self.ui.t().set_keys(true);
        }
        self.ui.t().set_esc_used(false);
        let used = self.key(text, again);
        match vk {
            // Slint calls every Esc used: so the box you write in says it itself
            VK_ESCAPE if !again && !self.ui.t().get_esc_used() && !self.ui.back() => self.close(),
            VK_RETURN if !again && !used => self.ui.enter(),
            _ => {}
        }
        self.draw();
        true
    }

    /// A letter, as Windows sends it: one UTF-16 unit at a time.
    pub fn char(&self, unit: u16, again: bool) {
        let first = self.half.take();
        let text = match unit {
            0xD800..=0xDBFF => return self.half.set(unit),
            0xDC00..=0xDFFF => String::from_utf16(&[first, unit]).unwrap_or_default(),
            0..=31 | 127 => return, // Enter, Backspace and Ctrl + letter have already come as keys
            _ => String::from_utf16(&[unit]).unwrap_or_default(),
        };
        if !text.is_empty() {
            self.key(text.into(), again);
            self.draw();
        }
    }

    fn active(&self, yes: bool) {
        self.held.set([false; 3]); // Slint forgets them too
        self.send(WindowEvent::WindowActiveChanged(yes));
        self.draw();
    }

    pub fn close(&self) {
        let hwnd = self.hwnd.get();
        if pretend(|p| p.closed = true).is_none() && !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        }
    }

    /// Calls this every two seconds while the window can be seen.
    pub fn look_every_2s(&self, f: fn()) {
        self.look.set(Some(f));
        unsafe { SetTimer(self.hwnd.get(), LOOK, 2000, None) };
    }

    pub fn close_after(&self, ms: u32) {
        unsafe { SetTimer(self.hwnd.get(), END, ms, None) };
    }

    // -------------------------------------------------------------- the frame

    /// Which part of the window a point is: an edge to pull, our title bar, one of its buttons, or the page.
    unsafe fn part(&self, hwnd: HWND, lp: LPARAM) -> u32 {
        let mut p = POINT { x: lo(lp), y: hi(lp) };
        ScreenToClient(hwnd, &mut p);
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut r);
        let (w, h, scale) = (r.right, r.bottom, self.scale.get());
        if self.smallest.is_some() && IsZoomed(hwnd) == 0 {
            let e = (6.0 * scale) as i32;
            match (p.y < e, p.y >= h - e, p.x < e, p.x >= w - e) {
                (true, _, true, _) => return HTTOPLEFT,
                (true, _, _, true) => return HTTOPRIGHT,
                (_, true, true, _) => return HTBOTTOMLEFT,
                (_, true, _, true) => return HTBOTTOMRIGHT,
                (true, ..) => return HTTOP,
                (_, true, ..) => return HTBOTTOM,
                (_, _, true, _) => return HTLEFT,
                (_, _, _, true) => return HTRIGHT,
                _ => {}
            }
        }
        if p.y >= (BAR * scale) as i32 {
            return HTCLIENT;
        }
        let from_right = (w - 1 - p.x) / (BTN * scale) as i32;
        match (from_right, self.smallest.is_some()) {
            (0, _) => HTCLOSE,
            (1, true) => HTMAXBUTTON,
            (2, true) | (1, false) => HTMINBUTTON,
            _ => HTCAPTION,
        }
    }
}

fn lo(l: LPARAM) -> i32 {
    (l & 0xffff) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l >> 16) & 0xffff) as i16 as i32
}
fn button(part: usize) -> i32 {
    match part as u32 {
        HTMINBUTTON => 1,
        HTMAXBUTTON => 2,
        HTCLOSE => 3,
        _ => 0,
    }
}

/// Windows says it when the mouse leaves, but only if asked each time.
unsafe fn tell_when_gone(hwnd: HWND, frame: TRACKMOUSEEVENT_FLAGS) {
    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | frame, hwndTrack: hwnd, dwHoverTime: 0 };
    TrackMouseEvent(&mut t);
}

unsafe fn screen_of(monitor: HMONITOR) -> MONITORINFO {
    let mut m: MONITORINFO = std::mem::zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    GetMonitorInfoW(monitor, &mut m);
    m
}

/// A maximized window is a little larger than the screen: that part is cut off here. And a taskbar that hides itself comes
/// up when the mouse touches the edge of the screen, so two pixels stay free there.
unsafe fn fit_the_screen(hwnd: HWND, r: &mut RECT) {
    let dpi = GetDpiForWindow(hwnd);
    let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
    let (x, y) = (GetSystemMetricsForDpi(SM_CXFRAME, dpi) + pad, GetSystemMetricsForDpi(SM_CYFRAME, dpi) + pad);
    *r = RECT { left: r.left + x, top: r.top + y, right: r.right - x, bottom: r.bottom - y };
    let screen = screen_of(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcMonitor;
    for edge in [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM] {
        let mut bar: APPBARDATA = std::mem::zeroed();
        bar.cbSize = size_of::<APPBARDATA>() as u32;
        bar.uEdge = edge;
        bar.rc = screen;
        if SHAppBarMessage(ABM_GETAUTOHIDEBAREX, &mut bar) != 0 {
            match edge {
                ABE_LEFT => r.left += 2,
                ABE_TOP => r.top += 2,
                ABE_RIGHT => r.right -= 2,
                _ => r.bottom -= 2,
            }
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let as_usual = || DefWindowProcW(hwnd, msg, wp, lp);
    let Some(win) = win() else { return as_usual() };
    let again = lp & (1 << 30) != 0; // for keys: held down
    match msg {
        WM_NCCREATE => {
            win.hwnd.set(hwnd);
            NOW.store(hwnd as isize, Ordering::Relaxed);
            return as_usual();
        }

        // no title bar or border from Windows: the whole window is ours to draw
        WM_NCCALCSIZE if wp != 0 => {
            if IsZoomed(hwnd) != 0 {
                fit_the_screen(hwnd, &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0]);
            }
        }
        WM_NCHITTEST => return win.part(hwnd, lp) as LRESULT,
        WM_ERASEBKGND => return 1,
        // always active to Windows: so the glass does not turn into flat grey when you click elsewhere
        WM_NCACTIVATE => return DefWindowProcW(hwnd, msg, 1, -1),
        WM_GETMINMAXINFO => {
            if let Some((w, h)) = win.smallest {
                let work = screen_of(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).rcWork;
                let s = win.scale.get();
                (*(lp as *mut MINMAXINFO)).ptMinTrackSize =
                    POINT { x: ((w * s) as i32).min(work.right - work.left), y: ((h * s) as i32).min(work.bottom - work.top) };
            }
        }
        WM_SIZE => {
            win.ui.t().set_is_max(IsZoomed(hwnd) != 0);
            win.size_to((lp & 0xffff) as u32, ((lp >> 16) & 0xffff) as u32);
            if IsWindowVisible(hwnd) != 0 {
                win.draw();
                UpdateWindow(hwnd); // while you pull at the edge the page keeps up
            }
        }
        WM_PAINT => win.paint(hwnd),
        WM_SETTINGCHANGE => {
            win.restyle();
            win.draw();
            return as_usual();
        }
        // moved to a screen with another scaling
        WM_DPICHANGED => {
            let dpi = (wp & 0xffff) as u32;
            win.scale_to(dpi as f32 / 96.0);
            win.icons_for(dpi);
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            let mut c: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut c);
            win.size_to(c.right as u32, c.bottom as u32); // Windows says nothing when the number of pixels stayed the same
            win.draw();
        }

        // our own minimize, maximize and close: Windows says the mouse is on them, we draw and act
        WM_NCMOUSEMOVE => {
            win.over_button(button(wp));
            win.send(WindowEvent::PointerExited);
            win.draw();
            tell_when_gone(hwnd, TME_NONCLIENT);
            return as_usual();
        }
        WM_NCMOUSELEAVE => {
            win.over_button(0);
            win.hold_button(0);
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button(wp) != 0 => {
            win.hold_button(button(wp));
        }
        WM_NCLBUTTONUP if button(wp) != 0 => {
            if win.hold_button(0) == button(wp) {
                match button(wp) {
                    1 => ShowWindow(hwnd, SW_MINIMIZE),
                    2 => ShowWindow(hwnd, if IsZoomed(hwnd) != 0 { SW_RESTORE } else { SW_MAXIMIZE }),
                    _ => PostMessageW(hwnd, WM_CLOSE, 0, 0),
                };
            }
        }

        WM_MOUSEMOVE => {
            win.mouse_to(lo(lp), hi(lp));
            win.show_cursor();
            tell_when_gone(hwnd, 0);
        }
        WM_SETCURSOR => {
            if (lp & 0xffff) as u32 != HTCLIENT {
                return as_usual();
            }
            win.show_cursor();
            return 1;
        }
        WM_LBUTTONDOWN => {
            SetCapture(hwnd); // a scroll bar keeps following the mouse outside the window
            win.down.set(true);
            // Windows turns a finger into a mouse, and says so here
            let finger = GetMessageExtraInfo() as u32 & 0xFFFF_FF80 == 0xFF51_5780;
            win.mouse_down(lo(lp), hi(lp), finger);
        }
        WM_LBUTTONUP => {
            win.down.set(false);
            ReleaseCapture();
            win.mouse_up(lo(lp), hi(lp));
        }
        WM_CAPTURECHANGED if win.down.take() => win.mouse_gone(), // another window took the mouse half way
        WM_MOUSELEAVE => win.mouse_gone(),
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: lo(lp), y: hi(lp) };
            ScreenToClient(hwnd, &mut p);
            let mut lines = 3u32;
            SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, &mut lines as *mut _ as _, 0);
            let page = win.size.get().1 as f32 / win.scale.get() * 0.8;
            let step = if lines == u32::MAX { page } else { lines as f32 * 20.0 };
            win.wheel(p.x, p.y, hi(wp as LPARAM) as f32 / 120.0 * step);
        }

        WM_KEYDOWN if win.key_down(wp as u16, again) => {}
        WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP => {
            win.sync_held();
            win.draw();
            return as_usual();
        }
        WM_CHAR => win.char(wp as u16, again),
        // Alt alone would wait for a menu that is not there
        WM_SYSCOMMAND if wp as u32 & 0xFFF0 == SC_KEYMENU => {}
        WM_SETFOCUS => win.active(true),
        WM_KILLFOCUS => win.active(false),

        WM_TIMER => match wp {
            TICK => win.draw(),
            LOOK => {
                if let (Some(look), 0) = (win.look.get(), IsIconic(hwnd)) {
                    look();
                    win.draw();
                }
            }
            _ => {
                DestroyWindow(hwnd);
            }
        },
        WM_JOBS => {
            run_jobs();
            win.draw();
        }
        WM_PAGE => {
            if let Some(app) = app() {
                app.invoke_open(wp as i32);
            }
            win.draw();
        }
        WM_CLOSE => {
            if win.ui.may_close() {
                DestroyWindow(hwnd);
            }
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return as_usual(),
    }
    0
}

// ------------------------------------------------------------------ on the screen

pub struct Frame {
    pub class: &'static str,
    pub title: &'static str,
    /// as on a screen without scaling
    pub size: (f32, f32),
    /// how small you can make it; None: it keeps its size
    pub smallest: Option<(f32, f32)>,
}

/// Puts the page on the screen: in front, in the middle of the monitor the mouse is on.
pub fn open(ui: Ui, canvas: Rc<MinimalSoftwareWindow>, f: Frame) -> Option<Rc<Win>> {
    let win = Win::new(ui, canvas, f.smallest);
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wide(f.class);
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst, lpszClassName: cls.as_ptr(), hbrBackground: GetStockObject(BLACK_BRUSH) as _, ..std::mem::zeroed() };
        RegisterClassW(&wc);
        let mut mouse = POINT { x: 0, y: 0 };
        GetCursorPos(&mut mouse);
        let work = screen_of(MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST)).rcWork;
        let style = WS_CAPTION | WS_MINIMIZEBOX | if f.smallest.is_some() { WS_THICKFRAME | WS_MAXIMIZEBOX } else { 0 };
        let title = wide(f.title);
        let none = std::ptr::null_mut();
        let hwnd = CreateWindowExW(0, cls.as_ptr(), title.as_ptr(), style, work.left, work.top, 100, 100, none, none, inst, std::ptr::null());
        if hwnd.is_null() {
            return None;
        }
        let dpi = GetDpiForWindow(hwnd);
        win.scale_to(dpi as f32 / 96.0);
        win.icons_for(dpi);
        // glass under all of it, and round corners
        DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 });
        let round: i32 = 2;
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &round as *const _ as _, 4);
        win.restyle();

        let (aw, ah) = (work.right - work.left, work.bottom - work.top);
        let w = ((f.size.0 * win.scale.get()) as i32).min(aw * 92 / 100);
        let h = ((f.size.1 * win.scale.get()) as i32).min(ah * 92 / 100);
        SetWindowPos(hwnd, none, work.left + (aw - w) / 2, work.top + (ah - h) / 2, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
        let mut c: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut c);
        win.size_to(c.right as u32, c.bottom as u32);
        win.draw(); // before it can be seen: it opens finished, not empty
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
    Some(win)
}

/// Runs until the window is closed.
pub fn run() {
    run_jobs(); // what came in before there was a window to tell
    unsafe {
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    WIN.set(None); // while Slint is still there to clean up after itself
}

/// Brings a window of Sondar to the front. `page`: the one it shows then. false: there is no such window.
pub fn bring_forward(class: &str, page: Option<i32>) -> bool {
    unsafe {
        let h = FindWindowW(wide(class).as_ptr(), std::ptr::null());
        if h.is_null() {
            return false;
        }
        if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        }
        SetForegroundWindow(h);
        if let Some(page) = page {
            PostMessageW(h, WM_PAGE, page as usize, 0);
        }
        true
    }
}

/// true: this is the only window of its kind. false: there is one already, and it comes to the front.
pub fn only_one(class: &str, page: Option<i32>) -> bool {
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide(&format!("Local\\{class}Once")).as_ptr()); // Windows takes it back when this process ends
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return true;
        }
    }
    for _ in 0..40 {
        if bring_forward(class, page) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50)); // it is only just starting
    }
    false
}

// ------------------------------------------------------------------ not on the screen: for tests and pictures

/// Plays steps on a page that is not on the screen, one on each line: "size 900 620 1.5" (as without scaling, and the
/// scaling), "light", "glass 3", "move 40 80", "click 40 80", "wheel 400 300 -120", "key shift+tab", "type hello",
/// "clip text", "wait 500", "sleep 500" (in real time), and "shot home", which writes the picture into `out`. Everything else goes to `other`.
pub fn play(win: &Win, steps: &str, out: &Path, other: impl Fn(&str, &str)) {
    let px = |v: f32| (v * win.scale.get()).round() as i32;
    for step in steps.lines().map(str::trim).filter(|s| !s.is_empty() && !s.starts_with('#')) {
        let (what, rest) = step.split_once(' ').unwrap_or((step, ""));
        let n: Vec<f32> = rest.split(' ').filter_map(|x| x.parse().ok()).collect();
        let t = win.ui.t();
        match (what, n.as_slice()) {
            ("size", &[w, h, scale]) => {
                win.scale_to(scale);
                win.size_to((w * scale) as u32, (h * scale) as u32);
            }
            ("dark" | "light", _) => t.set_dark(what == "dark"),
            ("glass", &[level]) => t.set_glass(level as i32),
            ("solid", _) => t.set_solid(rest != "off"),
            ("calm", _) => t.set_calm(rest != "off"),
            ("move", &[x, y]) => win.mouse_to(px(x), px(y)),
            ("click" | "tap", &[x, y]) => {
                win.mouse_to(px(x), px(y));
                win.mouse_down(px(x), px(y), what == "tap");
                win.mouse_up(px(x), px(y));
            }
            ("down", &[x, y]) => win.mouse_down(px(x), px(y), false),
            ("up", &[x, y]) => win.mouse_up(px(x), px(y)),
            ("wheel", &[x, y, by]) => win.wheel(px(x), px(y), by),
            ("key", _) => press(win, rest),
            ("type", _) => rest.encode_utf16().for_each(|unit| win.char(unit, false)),
            ("clip", _) => drop(copy(rest)),
            ("wait", &[ms]) => {
                for _ in 0..(ms as u32).div_ceil(20) {
                    pretend(|p| p.clock += Duration::from_millis(20));
                    run_jobs();
                    win.draw();
                }
            }
            ("sleep", &[ms]) => std::thread::sleep(Duration::from_millis(ms as u64)), // for what comes from the internet
            ("shot", _) => {
                let (w, h) = win.size.get();
                let file = out.join(format!("{rest}-{}-{w}x{h}.bgra", if t.get_dark() { "dark" } else { "light" }));
                let bytes: Vec<u8> = win.pixels.borrow().iter().flat_map(|p| p.0.to_le_bytes()).collect();
                let _ = std::fs::write(file, bytes);
            }
            _ => other(what, rest),
        }
        run_jobs();
        win.draw();
    }
}

/// "tab", "shift+tab", "ctrl+v", "space"
fn press(win: &Win, name: &str) {
    let mut parts: Vec<&str> = name.split('+').collect();
    let key = parts.pop().unwrap_or("");
    let has = |k| parts.contains(&k);
    pretend(|p| p.held = [has("shift"), has("ctrl"), has("alt")]);
    let vk = match key {
        "tab" => VK_TAB,
        "enter" => VK_RETURN,
        "esc" => VK_ESCAPE,
        "back" => VK_BACK,
        "del" => VK_DELETE,
        "home" => VK_HOME,
        "end" => VK_END,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "pgup" => VK_PRIOR,
        "pgdn" => VK_NEXT,
        "space" => VK_SPACE,
        letter => letter.to_ascii_uppercase().bytes().next().unwrap_or(0) as u16,
    };
    if !win.key_down(vk, false) {
        win.char(if key == "space" { 32 } else { vk + 32 }, false); // Windows makes a letter of it
    }
    pretend(|p| p.held = [false; 3]);
    win.sync_held();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Old colour, new colour, how much of the old stays: all of them, one pixel at a time and four at a time.
    #[test]
    fn colours_are_mixed_exactly() {
        for alpha in 0..=255u8 {
            let c = PremultipliedRgbaColor { alpha, red: alpha / 2, green: alpha / 3, blue: 0 };
            let old: Vec<Bgra> = (0..=255u32).map(|v| Bgra(v << 24 | (255 - v) << 16 | v << 8 | v)).collect();
            let want = |p: &Bgra| {
                let part = |shift: u32, new: u8| {
                    let old = (p.0 >> shift & 0xff) * (255 - alpha as u32);
                    ((old as f32 / 255.0).round() as u32 + new as u32).min(255) << shift
                };
                Bgra(part(24, c.alpha) | part(16, c.red) | part(8, c.green) | part(0, c.blue))
            };
            let mut line = old.clone();
            Bgra::blend_slice(&mut line[1..], c); // from the second on: it does not begin on a whole four
            for (i, p) in old.iter().enumerate().skip(1) {
                let mut one = *p;
                one.blend(c);
                assert!(one == want(p) && line[i] == one, "{alpha} over {:08x}: {:08x}, {:08x}, not {:08x}", p.0, one.0, line[i].0, want(p).0);
            }
            assert!(line[0] == old[0]);
        }
    }
}

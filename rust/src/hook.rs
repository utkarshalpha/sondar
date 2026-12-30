//! The keyboard shortcut. Ctrl + Win starts, the same again pastes; with Shift at any moment of the press it is written
//! in your style. Esc cancels while the microphone is on.
//!
//! Windows has shortcuts of its own on Ctrl + Win (arrows, D, F4, Enter ...). They must never switch the microphone on:
//! another key while the two are held takes the start back without a word, and finishing waits until they are let go.
//!
//! What is held down is asked from Windows at each press, never remembered: the lock screen swallows key releases, and a
//! Win key believed to be still down would let Ctrl alone start a recording, or the next letter you type end one. The
//! keyboard hook itself only decides and sends an event, so Windows never waits for it.
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PostThreadMessageW, SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, HHOOK, KBDLLHOOKSTRUCT,
    MSG, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_SYSKEYDOWN, WM_TIMER,
};

use crate::paste::{self, Target};
use crate::writer::To;
use crate::Event;

const VK_ESC: u32 = 0x1B;
/// An unassigned key: pressed between Win down and Win up it keeps the Start menu shut.
const VK_MASK: u16 = 0xE8;

// ------------------------------------------------------------------ what a key press means

#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    Start { styled: bool },
    /// Shift came a moment after the other two
    Style,
    /// it was another program's shortcut: as if nothing had happened
    Undo,
    Finish { styled: bool },
    Cancel,
    /// close the message the pill shows
    Close,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
enum Press {
    #[default]
    None,
    Starting,
    Stopping { styled: bool },
    NotOurs,
}

/// What is held down at this moment, apart from the key it is about.
#[derive(Clone, Copy, Default)]
struct Held {
    ctrl: bool,
    win: bool,
    shift: bool,
    alt: bool,
    /// so is a key that was pressed together with Win
    other: bool,
    /// the two have been down for more than a second: you are speaking, a key you touch meanwhile means nothing
    long: bool,
    /// the pill shows a message with an X
    message: bool,
}

#[derive(Default)]
struct Shortcut {
    recording: bool,
    press: Press,
    /// the last key, when it was pressed with Win held down (0: it was not). A letter you typed just before may still be
    /// down when you start; that is no other shortcut.
    other: u32,
    /// Esc went down and stayed with Sondar: so do its repeats and its release
    esc: bool,
}

impl Shortcut {
    /// One key goes down (or up). Returns what to do, and whether the key stays with Sondar.
    fn key(&mut self, vk: u32, down: bool, held: Held) -> (Option<Do>, bool) {
        let (ctrl, win) = (matches!(vk, 0x11 | 0xA2 | 0xA3), matches!(vk, 0x5B | 0x5C));
        if ctrl || win {
            if !down {
                let was = std::mem::take(&mut self.press);
                if let Press::Stopping { styled } = was {
                    self.recording = false;
                    return (Some(Do::Finish { styled }), false);
                }
            } else if !(ctrl && held.win || win && held.ctrl) {
                self.press = Press::None; // the first of the two: whatever was before is over
            } else if self.press == Press::None {
                if held.alt || held.other {
                    self.press = Press::NotOurs;
                } else if self.recording {
                    self.press = Press::Stopping { styled: held.shift };
                } else {
                    self.press = Press::Starting;
                    self.recording = true;
                    return (Some(Do::Start { styled: held.shift }), false);
                }
            }
            return (None, false);
        }
        if matches!(vk, 0x10 | 0xA0 | 0xA1) {
            match &mut self.press {
                Press::Starting if down => return (Some(Do::Style), false),
                Press::Stopping { styled } if down => *styled = true,
                _ => {}
            }
            return (None, false);
        }
        if vk == VK_ESC && self.esc {
            self.esc = down;
            return (None, true);
        }
        // Esc by itself: with Ctrl, Shift, Alt or Win it means something else
        if vk == VK_ESC && down && !(held.ctrl || held.shift || held.alt || held.win) {
            if self.recording {
                (self.recording, self.press, self.esc) = (false, Press::None, true);
                return (Some(Do::Cancel), true);
            }
            if held.message {
                return (Some(Do::Close), false); // your app gets it too
            }
        }
        if down {
            self.other = if held.win { vk } else { 0 };
            if held.ctrl && held.win && self.press != Press::None {
                if std::mem::replace(&mut self.press, Press::NotOurs) == Press::Starting && !held.long {
                    self.recording = false;
                    return (Some(Do::Undo), false);
                }
            }
        }
        (None, false)
    }
}

// ------------------------------------------------------------------ the hook

static TX: Mutex<Option<Sender<Event>>> = Mutex::new(None);
/// The mask key is pressed on a thread of its own: pressing keys inside a hook makes Windows drop the hook.
static MASK_TX: Mutex<Option<Sender<()>>> = Mutex::new(None);
static RECORDING: AtomicBool = AtomicBool::new(false);
static THREAD: AtomicU32 = AtomicU32::new(0);
const WM_IDLE: u32 = WM_APP + 1;
const WM_AGAIN: u32 = WM_APP + 2;

thread_local! {
    static KEYS: RefCell<Shortcut> = RefCell::default();
    /// when the shortcut went down, on Windows' own clock
    static SINCE: Cell<u32> = const { Cell::new(0) };
    /// where you were when you pressed to finish: letting the keys go can already move the focus
    static PLACE: RefCell<Target> = RefCell::default();
}

/// Is a recording on? The shortcut decides that itself, so there is no moment in which the two disagree.
pub fn recording() -> bool {
    RECORDING.load(Ordering::SeqCst)
}

fn tell(what: u32) {
    let t = THREAD.load(Ordering::SeqCst);
    if t != 0 {
        unsafe { PostThreadMessageW(t, what, 0, 0) };
    }
}

/// The recording did not start, or it stopped by itself.
pub fn idle() {
    RECORDING.store(false, Ordering::SeqCst);
    tell(WM_IDLE);
}

/// Back from the lock screen or from sleep: nothing is held down, and the hook is put in place anew.
pub fn again() {
    tell(WM_AGAIN);
}

/// For tests: who gets the events when there is no hook.
#[cfg(test)]
pub fn listen_in(tx: Sender<Event>) {
    *TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
}

pub fn send(e: Event) {
    if let Some(tx) = &*TX.lock().unwrap_or_else(|e| e.into_inner()) {
        let _ = tx.send(e);
    }
}

fn is_down(vk: u32) -> bool {
    unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 }
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        // our own keys, and the numbers some keyboards send along that mean no key at all
        if k.dwExtraInfo != paste::OURS && !matches!(k.vkCode, 0 | 0xFF) && k.vkCode != VK_MASK as u32 {
            let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
            let keep = KEYS.with(|s| {
                let s = &mut *s.borrow_mut();
                let held = Held {
                    ctrl: is_down(0x11),
                    win: is_down(0x5B) || is_down(0x5C),
                    shift: is_down(0x10),
                    alt: is_down(0x12),
                    other: s.other != 0 && is_down(s.other),
                    long: k.time.wrapping_sub(SINCE.get()) > 1000,
                    message: crate::pill::message_open(),
                };
                let before = s.press;
                let (what, keep) = s.key(k.vkCode, down, held);
                RECORDING.store(s.recording, Ordering::SeqCst);
                if s.press != before && matches!(s.press, Press::Starting | Press::Stopping { .. }) && !matches!(before, Press::Stopping { .. }) {
                    // while Win is still down: Windows then sees "Win and another key" and keeps the Start menu shut
                    if let Some(m) = &*MASK_TX.lock().unwrap_or_else(|e| e.into_inner()) {
                        let _ = m.send(());
                    }
                    SINCE.set(k.time);
                    PLACE.with(|p| *p.borrow_mut() = paste::target());
                }
                if let Some(what) = what {
                    send(match what {
                        Do::Start { styled } => Event::Start(styled),
                        Do::Style => Event::Style,
                        Do::Undo => Event::Undo,
                        Do::Finish { styled } => Event::Finish(styled, To::Window(PLACE.with(|p| *p.borrow()))),
                        Do::Cancel => Event::Cancel,
                        Do::Close => Event::Close,
                    });
                }
                keep
            });
            if keep {
                return 1;
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

pub fn start(tx: Sender<Event>) {
    *TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    let (mask, presses) = std::sync::mpsc::channel::<()>();
    *MASK_TX.lock().unwrap_or_else(|e| e.into_inner()) = Some(mask);
    std::thread::spawn(move || {
        for () in presses {
            paste::press(&[(VK_MASK, false), (VK_MASK, true)]);
        }
    });
    std::thread::spawn(|| unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); // Windows drops a hook that answers late
        let set = || SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), GetModuleHandleW(std::ptr::null()), 0);
        let mut hook: HHOOK = set();
        if hook.is_null() {
            crate::util::log("the shortcut could not be set up, trying again every 5 minutes");
        }
        // Windows takes a hook away without telling anyone; a new one every 5 minutes costs nothing
        SetTimer(std::ptr::null_mut(), 0, 300_000, None);
        THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            match msg.message {
                WM_IDLE => KEYS.with(|s| {
                    let s = &mut *s.borrow_mut();
                    s.recording = false;
                    if matches!(s.press, Press::Stopping { .. }) {
                        s.press = Press::NotOurs;
                    }
                }),
                WM_AGAIN | WM_TIMER if msg.hwnd.is_null() => {
                    if msg.message == WM_AGAIN {
                        KEYS.with(|s| {
                            let s = &mut *s.borrow_mut();
                            (s.press, s.other, s.esc) = (Press::None, 0, false);
                        });
                    }
                    let new = set(); // the new one first, so no key falls between the two
                    if !new.is_null() {
                        if !hook.is_null() {
                            UnhookWindowsHookEx(hook);
                        }
                        hook = new;
                    }
                }
                _ => {
                    DispatchMessageW(&msg);
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: u32 = 0xA2;
    const WIN: u32 = 0x5B;
    const SHIFT: u32 = 0xA0;
    const ALT: u32 = 0xA4;
    const LEFT: u32 = 0x25;

    /// A keyboard: "+" puts a key down, "-" lets it go; what came of it, in order. Windows' own view of the keys is
    /// kept the way Windows keeps it, `lost` releases included.
    #[derive(Default)]
    struct Board {
        s: Shortcut,
        down: Vec<u32>,
        did: Vec<Do>,
        kept: Vec<u32>,
        message: bool,
        long: bool,
    }

    impl Board {
        fn key(&mut self, vk: u32, down: bool) -> &mut Self {
            let has = |k: u32| self.down.contains(&k) && k != vk;
            let held = Held { ctrl: has(CTRL), win: has(WIN), shift: has(SHIFT), alt: has(ALT), other: has(self.s.other), long: self.long, message: self.message };
            let (what, keep) = self.s.key(vk, down, held);
            self.did.extend(what);
            if keep {
                self.kept.push(vk);
            }
            self.down.retain(|k| *k != vk);
            if down {
                self.down.push(vk);
            }
            self
        }
        fn press(&mut self, keys: &[u32]) -> &mut Self {
            keys.iter().for_each(|k| drop(self.key(*k, true)));
            self
        }
        fn lift(&mut self, keys: &[u32]) -> &mut Self {
            keys.iter().for_each(|k| drop(self.key(*k, false)));
            self
        }
        /// everything since the last question
        fn did(&mut self) -> Vec<Do> {
            std::mem::take(&mut self.did)
        }
    }

    #[test]
    fn a_tap_starts_and_the_next_one_pastes() {
        for (a, b) in [(CTRL, WIN), (WIN, CTRL)] {
            for (c, d) in [(CTRL, WIN), (WIN, CTRL)] {
                let mut k = Board::default();
                assert_eq!(k.press(&[a, b]).did(), [Do::Start { styled: false }]); // at once, not when they are let go
                assert_eq!(k.press(&[b, b, b]).did(), []); // held long: the keyboard repeats it
                assert_eq!(k.lift(&[c, d]).did(), []);
                assert!(k.s.recording);
                assert_eq!(k.press(&[a, b]).did(), []);
                assert_eq!(k.lift(&[c]).did(), [Do::Finish { styled: false }]);
                assert_eq!(k.lift(&[d]).did(), []);
                assert!(!k.s.recording);
            }
        }
    }

    #[test]
    fn shift_counts_at_any_moment_of_either_press() {
        let mut k = Board::default();
        assert_eq!(k.press(&[CTRL, SHIFT, WIN]).lift(&[CTRL, SHIFT, WIN]).did(), [Do::Start { styled: true }]);
        assert_eq!(k.press(&[CTRL, WIN]).lift(&[WIN, CTRL]).did(), [Do::Finish { styled: false }]);
        assert_eq!(k.press(&[CTRL, WIN, SHIFT]).lift(&[SHIFT, WIN, CTRL]).did(), [Do::Start { styled: false }, Do::Style]);
        assert_eq!(k.press(&[WIN, CTRL, SHIFT]).lift(&[SHIFT, CTRL, WIN]).did(), [Do::Finish { styled: true }]);
        k.press(&[CTRL, WIN]).lift(&[CTRL, WIN]);
        assert_eq!(k.press(&[SHIFT, WIN, CTRL]).lift(&[CTRL, WIN, SHIFT]).did(), [Do::Start { styled: false }, Do::Finish { styled: true }]);
    }

    #[test]
    fn windows_own_shortcuts_leave_no_trace() {
        let mut k = Board::default();
        // to the next desktop, twice, with the keys held
        assert_eq!(k.press(&[CTRL, WIN, LEFT]).lift(&[LEFT]).press(&[LEFT]).lift(&[LEFT, WIN, CTRL]).did(), [Do::Start { styled: false }, Do::Undo]);
        assert!(!k.s.recording);
        // while recording: it goes on
        k.press(&[CTRL, WIN]).lift(&[CTRL, WIN]).did();
        assert_eq!(k.press(&[WIN, CTRL, LEFT]).lift(&[LEFT, CTRL, WIN]).did(), []);
        assert!(k.s.recording);
        assert_eq!(k.press(&[CTRL, WIN]).lift(&[CTRL, WIN]).did(), [Do::Finish { styled: false }]);
        // Win + arrow with Ctrl added late, and the Office key (all four at once)
        assert_eq!(k.press(&[WIN, LEFT, CTRL]).lift(&[LEFT, CTRL, WIN]).did(), []);
        assert_eq!(k.press(&[CTRL, SHIFT, ALT, WIN]).lift(&[CTRL, SHIFT, ALT, WIN]).did(), []);
        assert_eq!(k.press(&[CTRL, WIN, ALT]).lift(&[CTRL, WIN, ALT]).did(), [Do::Start { styled: false }, Do::Undo]);
        // a letter typed just before is still down: that does not count
        assert_eq!(k.press(&[0x41, CTRL, WIN]).lift(&[0x41, CTRL, WIN]).did(), [Do::Start { styled: false }]);
        assert_eq!(k.press(&[CTRL, 0x43, WIN]).lift(&[0x43, WIN, CTRL]).did(), [Do::Finish { styled: false }]);
        // held down while speaking, and a key is touched by accident: it goes on
        k.press(&[CTRL, WIN]);
        k.long = true;
        assert_eq!(k.press(&[0x41]).lift(&[0x41, CTRL, WIN]).did(), [Do::Start { styled: false }]);
        assert!(k.s.recording);
    }

    #[test]
    fn esc_belongs_to_sondar_only_while_the_microphone_is_on() {
        let mut k = Board::default();
        assert_eq!((k.press(&[VK_ESC]).lift(&[VK_ESC]).did(), k.kept.len()), (vec![], 0));
        k.press(&[CTRL, WIN]).lift(&[CTRL, WIN]).did();
        // the Task Manager opens as always
        assert_eq!((k.press(&[CTRL, SHIFT, VK_ESC]).lift(&[VK_ESC, SHIFT, CTRL]).did(), k.kept.len()), (vec![], 0));
        assert!(k.s.recording);
        assert_eq!(k.press(&[VK_ESC, VK_ESC]).lift(&[VK_ESC]).did(), [Do::Cancel]);
        assert_eq!(k.kept.len(), 3); // down, its repeat, up
        k.message = true;
        assert_eq!((k.press(&[VK_ESC]).lift(&[VK_ESC]).did(), k.kept.len()), (vec![Do::Close], 3));
    }

    /// Win + L: the lock screen gets the release of both keys. Windows knows they are up, the hook was never told.
    #[test]
    fn a_lost_release_does_no_harm() {
        let mut k = Board::default();
        k.press(&[WIN, 0x4C]);
        k.down.clear();
        assert_eq!(k.press(&[CTRL]).lift(&[CTRL]).did(), []); // Ctrl alone starts nothing
        k.press(&[CTRL, WIN]);
        k.down.clear();
        assert_eq!(k.press(&[LEFT, CTRL, 0x43]).lift(&[LEFT, 0x43, CTRL]).did(), [Do::Start { styled: false }]); // typing ends nothing
        assert!(k.s.recording);
        k.press(&[WIN, CTRL]);
        k.down.clear();
        assert_eq!(k.press(&[WIN, CTRL]).lift(&[WIN, CTRL]).did(), [Do::Finish { styled: false }]);
    }
}

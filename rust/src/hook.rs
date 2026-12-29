//! Low-level keyboard hook on its own thread. It only flips flags and sends an event, so Windows never
//! waits on it (a slow hook is what made the Python app miss keys when memory was low).
//! Ctrl+Win starts (Clean), Ctrl+Shift+Win starts in your style, either again pastes, Esc cancels while recording.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, KBDLLHOOKSTRUCT, MSG,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
};

use crate::Event;

static TX: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();
static MASK_TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new(); // the mask key is pressed on another thread: SendInput inside a hook makes Windows drop the hook
static CTRL: AtomicBool = AtomicBool::new(false);
static WIN: AtomicBool = AtomicBool::new(false);
static SHIFT: AtomicBool = AtomicBool::new(false);
static FIRED: AtomicBool = AtomicBool::new(false); // the chord fired: wait for a key to lift before it can fire again
static MASK: AtomicBool = AtomicBool::new(false); // Win was part of the chord: keep the Start menu shut
static RECORDING: AtomicBool = AtomicBool::new(false);

const LLKHF_INJECTED: u32 = 0x10;
const VK_MASK: u16 = 0xE8; // an unassigned key: pressing it between Win down and up stops the Start menu

pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::SeqCst);
}

pub fn recording() -> bool {
    RECORDING.load(Ordering::SeqCst)
}

fn send(e: Event) {
    if let Some(tx) = TX.get() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(e);
        }
    }
}

fn tap_mask() {
    let k = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_MASK, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } },
    };
    let seq = [k(false), k(true)];
    unsafe { SendInput(2, seq.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        if k.flags & LLKHF_INJECTED == 0 {
            let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
            let vk = k.vkCode;
            let is_ctrl = matches!(vk, 0x11 | 0xA2 | 0xA3);
            let is_win = matches!(vk, 0x5B | 0x5C);
            if is_ctrl {
                CTRL.store(down, Ordering::SeqCst);
            }
            if matches!(vk, 0x10 | 0xA0 | 0xA1) {
                SHIFT.store(down, Ordering::SeqCst);
            }
            if is_win {
                if !down {
                    MASK.store(false, Ordering::SeqCst);
                }
                WIN.store(down, Ordering::SeqCst);
            }
            if !down && (is_ctrl || is_win) {
                FIRED.store(false, Ordering::SeqCst);
            }
            if down && (is_ctrl || is_win) && CTRL.load(Ordering::SeqCst) && WIN.load(Ordering::SeqCst) && !FIRED.swap(true, Ordering::SeqCst) {
                MASK.store(true, Ordering::SeqCst);
                send(Event::Toggle(SHIFT.load(Ordering::SeqCst)));
                // while Win is still down: Windows then sees "Win + another key" and keeps the Start menu shut
                if let Some(m) = MASK_TX.get() {
                    if let Ok(m) = m.lock() {
                        let _ = m.send(());
                    }
                }
            }
            if down && vk == 0x1B {
                if RECORDING.load(Ordering::SeqCst) {
                    send(Event::Cancel);
                    return 1; // Esc stays with Sondar while recording
                }
                if crate::pill::message_open() {
                    send(Event::Cancel); // closes the message; your app gets the Esc too
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

pub fn start(tx: Sender<Event>) {
    let _ = TX.set(Mutex::new(tx));
    let (mtx, mrx) = std::sync::mpsc::channel::<()>();
    let _ = MASK_TX.set(Mutex::new(mtx));
    std::thread::spawn(move || {
        for () in mrx {
            tap_mask();
        }
    });
    std::thread::spawn(|| unsafe {
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc), GetModuleHandleW(std::ptr::null()), 0);
        if hook.is_null() {
            crate::util::log("keyboard hook failed");
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}

//! Low-level keyboard hook on its own thread. It does nothing but flip flags and send an event,
//! so Windows never waits on it (a slow hook is what made the Python app miss keys).
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, OnceLock};

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, SetWindowsHookExW, TranslateMessage, KBDLLHOOKSTRUCT, MSG,
    WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::Event;

static TX: OnceLock<Mutex<Sender<Event>>> = OnceLock::new();
static CTRL: AtomicBool = AtomicBool::new(false);
static ALT: AtomicBool = AtomicBool::new(false);
static RECORDING: AtomicBool = AtomicBool::new(false);

const LLKHF_INJECTED: u32 = 0x10;

pub fn set_recording(on: bool) {
    RECORDING.store(on, Ordering::SeqCst);
}

fn send(e: Event) {
    if let Some(tx) = TX.get() {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(e);
        }
    }
}

unsafe extern "system" fn proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(lp as *const KBDLLHOOKSTRUCT);
        if k.flags & LLKHF_INJECTED == 0 {
            let down = wp as u32 == WM_KEYDOWN || wp as u32 == WM_SYSKEYDOWN;
            let up = wp as u32 == WM_KEYUP || wp as u32 == WM_SYSKEYUP;
            match k.vkCode {
                0xA2 | 0xA3 | 0x11 => CTRL.store(down, Ordering::SeqCst),
                0xA4 | 0xA5 | 0x12 => ALT.store(down, Ordering::SeqCst),
                0x20 if down && CTRL.load(Ordering::SeqCst) && ALT.load(Ordering::SeqCst) => {
                    send(Event::Toggle);
                    return 1; // the space never reaches the app
                }
                0x1B if down && RECORDING.load(Ordering::SeqCst) => {
                    send(Event::Cancel);
                    return 1;
                }
                _ => {}
            }
            let _ = up;
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wp, lp)
}

pub fn start(tx: Sender<Event>) {
    let _ = TX.set(Mutex::new(tx));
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

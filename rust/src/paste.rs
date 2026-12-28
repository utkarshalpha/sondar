//! Paste: text onto the clipboard, Ctrl+V, then the old clipboard text back.
use std::time::{Duration, Instant};

use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
};

const CF_UNICODETEXT: u32 = 13;

fn open() -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn get_text() -> Option<Vec<u16>> {
    if !open() {
        return None;
    }
    let out = unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            None
        } else {
            let p = GlobalLock(h) as *const u16;
            if p.is_null() {
                None
            } else {
                let mut n = 0;
                while *p.add(n) != 0 {
                    n += 1;
                }
                let v = std::slice::from_raw_parts(p, n + 1).to_vec();
                GlobalUnlock(h);
                Some(v)
            }
        }
    };
    unsafe { CloseClipboard() };
    out
}

fn set_text(w: &[u16]) -> bool {
    if !open() {
        return false;
    }
    unsafe {
        EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2);
        if !h.is_null() {
            let p = GlobalLock(h) as *mut u16;
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            GlobalUnlock(h);
            SetClipboardData(CF_UNICODETEXT, h as _);
        }
        CloseClipboard();
    }
    true
}

fn key(vk: u16, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 },
        },
    }
}

/// Waits until Ctrl, Alt, Shift and Win are up (at most 2 s), so Ctrl+V is not Ctrl+Alt+V.
fn wait_for_keys() {
    let until = Instant::now() + Duration::from_secs(2);
    let held = || [0x11, 0x12, 0x10, 0x5B, 0x5C].iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0);
    while held() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(15));
    }
}

pub fn deliver(text: &str) {
    wait_for_keys();
    let old = get_text();
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    if !set_text(&w) {
        crate::util::log("clipboard busy");
        return;
    }
    let v = 0x56;
    let seq = [key(VK_CONTROL, false), key(v, false), key(v, true), key(VK_CONTROL, true)];
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    std::thread::sleep(Duration::from_millis(350));
    if let Some(o) = old {
        set_text(&o);
    }
}

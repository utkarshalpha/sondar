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

pub(crate) fn get_text() -> Option<Vec<u16>> {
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

/// Pastes with Ctrl+V. The text stays on the clipboard afterwards, so if the paste did not land
/// (focus moved, a field that takes no typing), Ctrl+V still has it.
pub fn deliver(text: &str) -> bool {
    wait_for_keys();
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    if !set_text(&w) {
        crate::util::log("clipboard busy");
        return false;
    }
    let v = 0x56;
    let seq = [key(VK_CONTROL, false), key(v, false), key(v, true), key(VK_CONTROL, true)];
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    true
}

static TARGET: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

fn class_of(h: windows_sys::Win32::Foundation::HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClassNameW(h, buf.as_mut_ptr(), 64) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

fn typable(h: windows_sys::Win32::Foundation::HWND) -> bool {
    !h.is_null() && !matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "SondarPill" | "SondarDashboard" | "SondarTray")
}

/// Remembers the window you are typing in, so the text can go back there even if the Win key
/// moved the focus to the taskbar in the meantime.
pub fn remember() {
    let h = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    if typable(h) {
        TARGET.store(h as isize, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Is there somewhere to type? If the focus slipped to the taskbar or the desktop, it goes back to
/// the window you started in. Only when there is none: no, and the card shows the text instead.
pub fn can_paste() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow, SetForegroundWindow};
    unsafe {
        let h = GetForegroundWindow();
        if typable(h) {
            return true;
        }
        let t = TARGET.load(std::sync::atomic::Ordering::Relaxed) as windows_sys::Win32::Foundation::HWND;
        let seen = if h.is_null() { "nothing".to_string() } else { class_of(h) };
        if !t.is_null() && IsWindow(t) != 0 {
            wait_for_keys();
            SetForegroundWindow(t);
            std::thread::sleep(Duration::from_millis(120));
            if GetForegroundWindow() == t {
                crate::util::log(&format!("focus was on {seen}: put back on {}", class_of(t)));
                return true;
            }
        }
        crate::util::log(&format!("nowhere to paste (focus on {seen})"));
        false
    }
}

/// Puts text on the clipboard (the dashboard's Copy button).
pub fn copy(text: &str) -> bool {
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    set_text(&w)
}

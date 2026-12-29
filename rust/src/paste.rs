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

/// Remembers the window in front at the moment you finish (before the keys are let go), so the text
/// goes there even if letting go of Win moves the focus to the taskbar or Start. On the desktop or the
/// taskbar it remembers nothing, so focus is never pulled back to an older window.
pub fn remember() {
    let h = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
    TARGET.store(if typable(h) { h as isize } else { 0 }, std::sync::atomic::Ordering::Relaxed);
}

/// Brings `t` to the front. Windows only lets the app the user last used do that, so join its input for a moment.
unsafe fn bring_back(t: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow};
    let fg = GetForegroundWindow();
    let me = GetCurrentThreadId();
    let them = GetWindowThreadProcessId(fg, std::ptr::null_mut());
    let joined = them != 0 && them != me && AttachThreadInput(me, them, 1) != 0;
    SetForegroundWindow(t);
    if joined {
        AttachThreadInput(me, them, 0);
    }
    std::thread::sleep(Duration::from_millis(60));
    GetForegroundWindow() == t
}

/// Is there somewhere to type? If the focus slipped to the taskbar or the desktop, it goes back to
/// the window you started in. Only when there is none: no, and the card shows the text instead.
pub fn can_paste() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
    unsafe {
        let h = GetForegroundWindow();
        let t = TARGET.load(std::sync::atomic::Ordering::Relaxed) as windows_sys::Win32::Foundation::HWND;
        if t.is_null() || IsWindow(t) == 0 {
            // you finished on the desktop or the taskbar: paste only if something typable is in front now
            if typable(h) {
                return true;
            }
            crate::util::log(&format!("nowhere to paste (focus on {})", if h.is_null() { "nothing".into() } else { class_of(h) }));
            return false;
        }
        if h == t {
            return true;
        }
        // the focus moved after you finished (letting go of Win opens Start or the taskbar): back to your window
        let seen = if h.is_null() { "nothing".to_string() } else { class_of(h) };
        wait_for_keys();
        if bring_back(t) {
            crate::util::log(&format!("focus was on {seen}: put back on {}", class_of(t)));
            return true;
        }
        crate::util::log(&format!("could not put focus back from {seen}: showed the card"));
        false
    }
}

/// Is a text box focused in the window in front? A blinking cursor says yes (classic apps, Chrome,
/// Edge, Electron). Without one, UI Automation is asked what has focus: an edit field, or anything
/// with a value you can change. If the app does not answer in time, yes: paste as before.
pub fn has_field() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO};
    let h = unsafe { GetForegroundWindow() };
    if h.is_null() {
        return false;
    }
    if matches!(class_of(h).as_str(), "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS" | "mintty" | "VirtualConsoleClass") {
        return true; // terminals take typing anywhere
    }
    unsafe {
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(GetWindowThreadProcessId(h, std::ptr::null_mut()), &mut gi) != 0 && !gi.hwndCaret.is_null() {
            return true;
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(focused_is_text());
    });
    match rx.recv_timeout(Duration::from_millis(300)) {
        Ok(Some(yes)) => {
            if !yes {
                crate::util::log(&format!("no text box focused in {}", class_of(h)));
            }
            yes
        }
        _ => true,
    }
}

/// What UI Automation says has focus: Some(true) for a place to type, Some(false) for none, None if it could not tell.
fn focused_is_text() -> Option<bool> {
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::UI::Accessibility::*;
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let ua: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let el = ua.GetFocusedElement().ok()?;
        let read_only = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok().and_then(|v| v.CurrentIsReadOnly().ok()).map(|b| b.as_bool());
        if el.CurrentControlType().ok()? == UIA_EditControlTypeId {
            return Some(read_only != Some(true));
        }
        if read_only == Some(false) {
            return Some(true);
        }
        Some(false) // a page, a picture, a list: nowhere to type
    }
}

/// Puts text on the clipboard (the dashboard's Copy button).
pub fn copy(text: &str) -> bool {
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    set_text(&w)
}

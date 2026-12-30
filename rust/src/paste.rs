//! Puts your words where you were typing: onto the clipboard, then Ctrl+V. They stay on the clipboard, so if the paste
//! did not land, Ctrl+V still has them.
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, GlobalFree, ERROR_ACCESS_DENIED, HWND};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW, SetClipboardData};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_CONTROL,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, IsWindow, SetForegroundWindow, GUITHREADINFO,
};

use crate::tray::wide;
use crate::util::log;

const CF_UNICODETEXT: u32 = 13;
/// Marks the keys Sondar presses itself, so its own shortcut never reacts to them.
pub const OURS: usize = 0x534F_4E44;

// ------------------------------------------------------------------ the clipboard

fn open() -> bool {
    for _ in 0..20 {
        if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    log("the clipboard is busy");
    false
}

pub(crate) fn get_text() -> Option<Vec<u16>> {
    if !open() {
        return None;
    }
    let out = unsafe {
        let h = GetClipboardData(CF_UNICODETEXT);
        let p = if h.is_null() { std::ptr::null() } else { GlobalLock(h) as *const u16 };
        if p.is_null() {
            None
        } else {
            let all = std::slice::from_raw_parts(p, GlobalSize(h) / 2);
            let mut v: Vec<u16> = all.iter().copied().take_while(|&c| c != 0).collect();
            v.push(0);
            GlobalUnlock(h);
            Some(v)
        }
    };
    unsafe { CloseClipboard() };
    out
}

/// `private`: Windows leaves it out of the clipboard history (Win + V) and does not send it to your other devices.
fn set_text(text: &str, private: bool) -> bool {
    // the clipboard's own rule for a new line; old text boxes show nothing else as one
    let w = wide(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
    if !open() {
        return false;
    }
    unsafe {
        let put = |format: u32, data: &[u8]| {
            let h = GlobalAlloc(GMEM_MOVEABLE, data.len());
            let p = if h.is_null() { std::ptr::null_mut() } else { GlobalLock(h) as *mut u8 };
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
            GlobalUnlock(h);
            let ok = !SetClipboardData(format, h as _).is_null(); // from here on it belongs to Windows
            if !ok {
                GlobalFree(h);
            }
            ok
        };
        EmptyClipboard();
        let ok = put(CF_UNICODETEXT, std::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2));
        if private {
            for name in ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"] {
                put(RegisterClipboardFormatW(wide(name).as_ptr()), &0u32.to_le_bytes());
            }
        }
        CloseClipboard();
        if !ok {
            log("the clipboard did not take the text");
        }
        ok
    }
}

/// Puts text on the clipboard, as if you had copied it yourself.
pub fn copy(text: &str) -> bool {
    set_text(text, false)
}

// ------------------------------------------------------------------ where to

/// The window you were in when you finished. 0: none.
#[derive(Clone, Copy, Default)]
pub struct Target(isize);

pub enum Put {
    Pasted,
    /// there was nowhere to paste: your words are on the clipboard
    Copied,
    /// not even the clipboard took it
    Failed,
}

/// Why it was only copied, for the log.
#[derive(Debug)]
enum Why {
    /// nowhere to type
    NoBox,
    /// the window runs as administrator: Windows lets no other program type into it
    Admin,
}

fn front() -> HWND {
    unsafe { GetForegroundWindow() }
}

fn class_of(h: HWND) -> String {
    if h.is_null() {
        return "nothing".into();
    }
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), 64) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The desktop, the taskbar and Sondar itself are no places to type.
fn typable(h: HWND) -> bool {
    !h.is_null() && !matches!(class_of(h).as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | "SondarPill" | "SondarDashboard" | "SondarTray")
}

/// The focus is somewhere you did not put it: letting go of the Windows key can open Start or select the taskbar.
fn slipped(h: HWND) -> bool {
    !typable(h) || matches!(class_of(h).as_str(), "Windows.UI.Core.CoreWindow" | "XamlExplorerHostIslandWindow" | "TopLevelWindowForOverflowXamlIsland" | "ForegroundStaging")
}

/// Remembers the window in front, before the keys are let go. On the desktop or the taskbar: nothing.
pub fn target() -> Target {
    let h = front();
    Target(if typable(h) { h as isize } else { 0 })
}

/// Are you still where you finished?
pub fn still_there(t: Target) -> bool {
    t.0 != 0 && front() as isize == t.0
}

/// Ctrl, Alt, Shift and Win are up (waits 2 s at most): with Win still down, Ctrl+V would mean something else.
fn keys_up() -> bool {
    let until = Instant::now() + Duration::from_secs(2);
    while [0x11, 0x12, 0x10, 0x5B, 0x5C].iter().any(|&vk| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0) {
        if Instant::now() > until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Brings `t` to the front. Windows only lets the app the user last used do that, so join its input for a moment.
fn bring_back(t: HWND) -> bool {
    unsafe {
        let me = GetCurrentThreadId();
        let them = GetWindowThreadProcessId(front(), std::ptr::null_mut());
        let joined = them != 0 && them != me && AttachThreadInput(me, them, 1) != 0;
        SetForegroundWindow(t);
        if joined {
            AttachThreadInput(me, them, 0);
        }
    }
    std::thread::sleep(Duration::from_millis(60));
    front() == t
}

/// The window the words go to: the one you are in. If the focus only slipped, yours is brought back first. A window you
/// went to yourself is never taken away from you.
fn settle(t: Target) -> HWND {
    let t = t.0 as HWND;
    let seen = front();
    if !slipped(seen) || seen == t || t.is_null() || unsafe { IsWindow(t) } == 0 {
        return seen;
    }
    let until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < until {
        if bring_back(t) {
            log(&format!("the focus was on {}: put back on {}", class_of(seen), class_of(t)));
            return t;
        }
        if !slipped(front()) {
            break; // you went somewhere yourself
        }
    }
    front()
}

/// A program running as administrator takes no keys from one that is not: the paste would silently go nowhere.
/// Windows does not even let us look at such a program, and that is how it is recognised.
fn out_of_reach(h: HWND) -> bool {
    use windows_sys::Win32::Security::TOKEN_QUERY;
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut token = std::ptr::null_mut();
        let denied = OpenProcessToken(p, TOKEN_QUERY, &mut token) == 0 && GetLastError() == ERROR_ACCESS_DENIED;
        if !token.is_null() {
            CloseHandle(token);
        }
        CloseHandle(p);
        denied
    }
}

/// Pastes with Ctrl+V into the window you are in. Nowhere to type there: your words are only copied.
pub fn put(text: &str, t: Target) -> Put {
    let up = keys_up();
    let h = settle(t);
    let why = if !up || !typable(h) || (slipped(h) && h as isize != t.0) {
        Some(Why::NoBox)
    } else if out_of_reach(h) {
        Some(Why::Admin)
    } else if !has_field(h) {
        Some(Why::NoBox)
    } else {
        None
    };
    if let Some(why) = why {
        log(&format!("nowhere to paste ({why:?}, focus on {}): copied instead", class_of(h)));
        return if copy(text) { Put::Copied } else { Put::Failed };
    }
    if !set_text(text, true) {
        return Put::Failed;
    }
    press(&[(VK_CONTROL, false), (0x56, false), (0x56, true), (VK_CONTROL, true)]);
    Put::Pasted
}

/// Presses keys (true: lets one go), marked as ours.
pub fn press(keys: &[(u16, bool)]) {
    let seq: Vec<INPUT> = keys
        .iter()
        .map(|&(vk, up)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: 0, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: OURS } },
        })
        .collect();
    unsafe { SendInput(seq.len() as u32, seq.as_ptr(), size_of::<INPUT>() as i32) };
}

// ------------------------------------------------------------------ is there a text box

/// Is a text box focused in this window? A blinking cursor says yes (classic apps, Chrome, Edge, Electron). Without one,
/// UI Automation is asked what has focus: an edit field, or anything with a value you can change. If the app does not
/// answer in time, yes: paste as before.
pub fn has_field(h: HWND) -> bool {
    if h.is_null() {
        return false;
    }
    if matches!(class_of(h).as_str(), "ConsoleWindowClass" | "CASCADIA_HOSTING_WINDOW_CLASS" | "mintty" | "VirtualConsoleClass") {
        return true; // terminals take typing anywhere
    }
    unsafe {
        let mut gi: GUITHREADINFO = std::mem::zeroed();
        gi.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(GetWindowThreadProcessId(h, std::ptr::null_mut()), &mut gi) != 0 && !gi.hwndCaret.is_null() {
            return true;
        }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(focused_is_text());
    });
    !matches!(rx.recv_timeout(Duration::from_millis(300)), Ok(Some(false)))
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

/// `--focus-check`: what would happen to a paste right now, written to the log.
pub fn check() {
    let h = front();
    log(&format!("focus check: {}, typable {}, administrator {}, text box {}", class_of(h), typable(h), out_of_reach(h), has_field(h)));
}

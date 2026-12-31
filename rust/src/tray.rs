//! The tray icon of the background part: plain Windows calls only, no drawing library, so it costs almost nothing.
//! Click: open the dashboard (a separate small process that frees all its memory when closed). Right-click: menu.
//! Its hidden window is also where Windows says that the PC gets locked or goes to sleep.
use std::sync::atomic::{AtomicU8, Ordering};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const CLASS: &str = "SondarTray";
pub const WM_OPEN: u32 = WM_APP + 2;
const WM_TRAY: u32 = WM_APP + 1;
static mut TASKBAR_CREATED: u32 = 0;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// An icon from one of the PNG files built into the program, at the nearest size.
pub fn icon(px: i32) -> HICON {
    let png: &[u8] = match px {
        ..=16 => include_bytes!("../assets/icon-16.png"),
        ..=20 => include_bytes!("../assets/icon-20.png"),
        ..=24 => include_bytes!("../assets/icon-24.png"),
        ..=32 => include_bytes!("../assets/icon-32.png"),
        ..=40 => include_bytes!("../assets/icon-40.png"),
        ..=48 => include_bytes!("../assets/icon-48.png"),
        ..=64 => include_bytes!("../assets/icon-64.png"),
        _ => include_bytes!("../assets/icon-256.png"),
    };
    unsafe { CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, px, px, LR_DEFAULTCOLOR) }
}

/// Opens the dashboard, or brings it forward if it is already open. `page`: the one it shows then.
pub fn open_dashboard(page: Option<i32>) {
    if crate::window::bring_forward(crate::dashboard::CLASS, page) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let page = page.map(|p| ["--page".to_string(), p.to_string()]);
        if let Ok(new) = std::process::Command::new(exe).arg("--dashboard").args(page.into_iter().flatten()).spawn() {
            unsafe { AllowSetForegroundWindow(new.id()) }; // you clicked here, so it may come to the front
        }
    }
}

unsafe fn add(hwnd: HWND) {
    let mut n: NOTIFYICONDATAW = std::mem::zeroed();
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    n.uCallbackMessage = WM_TRAY;
    n.hIcon = icon(GetSystemMetrics(SM_CXSMICON));
    let tip = wide("Sondar: press Ctrl + Win to talk");
    n.szTip[..tip.len()].copy_from_slice(&tip);
    // right after sign-in the taskbar can be too busy to take it: once more in 3 s
    if Shell_NotifyIconW(NIM_ADD, &n) != 0 || Shell_NotifyIconW(NIM_MODIFY, &n) != 0 {
        KillTimer(hwnd, 1);
    } else {
        SetTimer(hwnd, 1, 3000, None);
    }
    DestroyIcon(n.hIcon); // the taskbar has its own copy
}

unsafe fn remove(hwnd: HWND) {
    let mut n: NOTIFYICONDATAW = std::mem::zeroed();
    n.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    n.hWnd = hwnd;
    n.uID = 1;
    Shell_NotifyIconW(NIM_DELETE, &n);
}

unsafe fn menu(hwnd: HWND) {
    let m = CreatePopupMenu();
    let (open, quit) = (wide("Open Sondar"), wide("Quit Sondar"));
    AppendMenuW(m, MF_STRING, 1, open.as_ptr());
    AppendMenuW(m, MF_SEPARATOR, 0, std::ptr::null());
    AppendMenuW(m, MF_STRING, 2, quit.as_ptr());
    SetMenuDefaultItem(m, 1, 0);
    let mut p = POINT { x: 0, y: 0 };
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let pick = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, 0, hwnd, std::ptr::null());
    PostMessageW(hwnd, WM_NULL, 0, 0); // Windows' own advice: else the next click outside does not close the menu
    DestroyMenu(m);
    match pick {
        1 => open_dashboard(None),
        2 => {
            remove(hwnd);
            crate::hook::send(crate::Event::Quit); // what is being written right now is finished first
        }
        _ => {}
    }
}

const LOCKED: u8 = 1;
const ASLEEP: u8 = 2;
static AWAY: AtomicU8 = AtomicU8::new(0);

/// A microphone that goes on listening in an empty room helps nobody: the recording ends, and the pill keeps what it has
/// to say until you are back.
fn away(why: u8, yes: bool) {
    let before = if yes { AWAY.fetch_or(why, Ordering::SeqCst) } else { AWAY.fetch_and(!why, Ordering::SeqCst) };
    let now = if yes { before | why } else { before & !why };
    if before == 0 && now != 0 {
        crate::pill::away(true);
        crate::hook::send(crate::Event::Away);
    } else if before != 0 && now == 0 {
        crate::hook::again();
        crate::pill::away(false);
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match (msg, wp as u32) {
        // locked, or you switched to another account; unlocked, or switched back
        (WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK | WTS_CONSOLE_DISCONNECT | WTS_REMOTE_DISCONNECT) => away(LOCKED, true),
        (WM_WTSSESSION_CHANGE, WTS_SESSION_UNLOCK | WTS_CONSOLE_CONNECT | WTS_REMOTE_CONNECT) => away(LOCKED, false),
        (WM_POWERBROADCAST, PBT_APMSUSPEND) => away(ASLEEP, true),
        (WM_POWERBROADCAST, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) => away(ASLEEP, false),
        (WM_TIMER, 1) => add(hwnd),
        _ => {}
    }
    if msg == WM_TRAY {
        match (lp & 0xffff) as u32 {
            WM_LBUTTONUP => open_dashboard(None),
            WM_RBUTTONUP => menu(hwnd),
            _ => {}
        }
        return 0;
    }
    if msg == WM_OPEN {
        open_dashboard(None);
        return 0;
    }
    if msg == TASKBAR_CREATED && msg != 0 {
        add(hwnd); // Explorer restarted: put the icon back
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Starts the tray on its own small thread.
/// Comes back once the tray part is there: the dashboard looks for it the moment it opens, and would say that Sondar is off.
pub fn start() {
    let (there, ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); // a sharp icon and menu
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wide(CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: cls.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        TASKBAR_CREATED = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let hwnd = CreateWindowExW(0, cls.as_ptr(), cls.as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        let _ = there.send(());
        add(hwnd);
        WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    let _ = ready.recv();
}

/// If Sondar is already running, asks that copy to open the dashboard (when `open`) and returns true.
pub fn already_running(open: bool) -> bool {
    unsafe {
        let name = wide("Local\\SondarNativeOnce");
        windows_sys::Win32::System::Threading::CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        if open {
            let cls = wide(CLASS);
            let h = FindWindowW(cls.as_ptr(), std::ptr::null());
            if !h.is_null() {
                PostMessageW(h, WM_OPEN, 0, 0);
            }
        }
        true
    }
}

//! The tray icon of the background part: plain Windows calls only, no drawing library, so it costs almost nothing.
//! Click: open the dashboard (a separate small process that frees all its memory when closed). Right-click: menu.
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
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

/// Opens the dashboard, or brings it forward if it is already open.
pub fn open_dashboard() {
    unsafe {
        let cls = wide(crate::dashboard::CLASS);
        let h = FindWindowW(cls.as_ptr(), std::ptr::null());
        if !h.is_null() {
            ShowWindow(h, SW_RESTORE);
            SetForegroundWindow(h);
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args(["--dashboard", "--bg", &std::process::id().to_string()]).spawn();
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
    Shell_NotifyIconW(NIM_ADD, &n);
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
    DestroyMenu(m);
    match pick {
        1 => open_dashboard(),
        2 => {
            remove(hwnd);
            crate::hook::send(crate::Event::Quit); // what is being written right now is finished first
        }
        _ => {}
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_TRAY {
        match (lp & 0xffff) as u32 {
            WM_LBUTTONUP => open_dashboard(),
            WM_RBUTTONUP => menu(hwnd),
            _ => {}
        }
        return 0;
    }
    if msg == WM_OPEN {
        open_dashboard();
        return 0;
    }
    if msg == TASKBAR_CREATED && msg != 0 {
        add(hwnd); // Explorer restarted: put the icon back
        return 0;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

/// Starts the tray on its own small thread.
pub fn start() {
    std::thread::spawn(|| unsafe {
        let inst = GetModuleHandleW(std::ptr::null());
        let cls = wide(CLASS);
        let wc = WNDCLASSW { lpfnWndProc: Some(proc_), hInstance: inst, lpszClassName: cls.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&wc);
        TASKBAR_CREATED = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let hwnd = CreateWindowExW(0, cls.as_ptr(), cls.as_ptr(), 0, 0, 0, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null());
        add(hwnd);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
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

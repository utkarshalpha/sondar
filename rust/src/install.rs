//! A downloaded Sondar.exe installs itself on first run: it copies itself into
//! %LOCALAPPDATA%\Programs\Sondar\native, adds a Start menu entry, starts with Windows, and shows up in
//! Settings > Apps with an Uninstall. No admin rights, no separate installer to trust.
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

const HIDDEN: u32 = 0x0800_0000; // CREATE_NO_WINDOW
const UNINSTALL_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Sondar";

fn home() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("Programs").join("Sondar")
}

pub fn target() -> PathBuf {
    home().join("native").join("sondar-native.exe")
}

fn menu() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join(r"Microsoft\Windows\Start Menu\Programs")
}

fn hidden(cmd: &str, args: &[&str]) {
    let _ = Command::new(cmd).args(args).creation_flags(HIDDEN).status();
}

fn shortcut(link: &PathBuf, exe: &PathBuf, args: &str) {
    let ps = format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{}');$s.TargetPath='{}';$s.Arguments='{}';$s.IconLocation='{},0';$s.Save()",
        link.display(), exe.display(), args, exe.display()
    );
    hidden("powershell", &["-NoProfile", "-NonInteractive", "-Command", &ps]);
}

fn at_start() -> PathBuf {
    menu().join(r"Startup\Sondar.lnk")
}

/// Does Sondar start with Windows?
pub fn starts_with_windows() -> bool {
    at_start().exists()
}

/// Switches that on or off. false: it did not work.
pub fn start_with_windows(on: bool) -> bool {
    if on {
        shortcut(&at_start(), &target(), "");
    } else {
        let _ = std::fs::remove_file(at_start());
    }
    starts_with_windows() == on
}

/// True when this copy is already the installed one (or lives anywhere in Sondar's folder).
fn installed_here() -> bool {
    let me = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    let home = home().canonicalize().ok();
    matches!((me, home), (Some(m), Some(h)) if m.starts_with(&h))
}

/// Run from Downloads or anywhere else: install, start the installed copy, and tell the caller to quit.
pub fn install_if_needed() -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    if installed_here() || !me.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("setup")) {
        return false;
    }
    let exe = target();
    let _ = std::fs::create_dir_all(exe.parent().unwrap());
    // an older Sondar still running (the Python one, or an earlier copy) holds its files and the keys: stop it
    let not_me = format!("PID ne {}", std::process::id()); // the download is called Sondar.exe too
    hidden("taskkill", &["/F", "/IM", "Sondar.exe", "/FI", &not_me]);
    hidden("taskkill", &["/F", "/IM", "sondar-native.exe", "/FI", &not_me]);
    std::thread::sleep(std::time::Duration::from_millis(600));
    if exe.exists() {
        let _ = std::fs::rename(&exe, exe.with_extension("exe.old"));
    }
    if std::fs::copy(&me, &exe).is_err() {
        crate::util::log("install: could not copy into Programs, running from here");
        return false;
    }
    shortcut(&menu().join("Sondar.lnk"), &exe, "--open");
    shortcut(&at_start(), &exe, "");
    let e = exe.display().to_string();
    for (name, kind, val) in [
        ("DisplayName", "REG_SZ", "Sondar".to_string()),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION").to_string()),
        ("Publisher", "REG_SZ", "Sondar (open source)".to_string()),
        ("DisplayIcon", "REG_SZ", e.clone()),
        ("UninstallString", "REG_SZ", format!("\"{e}\" --uninstall")),
        ("InstallLocation", "REG_SZ", home().display().to_string()),
        ("URLInfoAbout", "REG_SZ", "https://github.com/utkarshalpha/sondar".to_string()),
        ("NoModify", "REG_DWORD", "1".to_string()),
        ("NoRepair", "REG_DWORD", "1".to_string()),
    ] {
        hidden("reg", &["add", UNINSTALL_KEY, "/v", name, "/t", kind, "/d", &val, "/f"]);
    }
    crate::util::log(&format!("installed into {e}"));
    let _ = Command::new(&exe).arg("--open").spawn();
    true
}

/// Settings > Apps > Uninstall: shortcuts and the Apps entry go, the program folder is removed once this copy
/// has closed. Your settings, keys and history in .sondar stay, in case you come back.
pub fn uninstall() {
    hidden("taskkill", &["/F", "/IM", "sondar-native.exe", "/FI", &format!("PID ne {}", std::process::id())]);
    let _ = std::fs::remove_file(menu().join("Sondar.lnk"));
    let _ = std::fs::remove_file(at_start());
    hidden("reg", &["delete", UNINSTALL_KEY, "/f"]);
    let dir = home().join("native");
    let _ = Command::new("cmd")
        .args(["/C", &format!("ping -n 3 127.0.0.1 >nul & rmdir /S /Q \"{}\"", dir.display())])
        .creation_flags(HIDDEN)
        .spawn();
    unsafe {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONINFORMATION, MB_OK};
        let w = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        MessageBoxW(
            std::ptr::null_mut(),
            w("Sondar has been removed.\n\nYour settings and history are kept in the .sondar folder in your user folder, in case you come back.").as_ptr(),
            w("Sondar").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

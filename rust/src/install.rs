//! What setup really does to the PC. Sondar goes into %LOCALAPPDATA%\Programs\Sondar\native, with a Start menu entry, the
//! start with Windows if you want it, and an entry in Settings > Apps that removes it again. No admin rights.
use std::cmp::Ordering;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::{tray::wide, util};

const HIDDEN: u32 = 0x0800_0000; // CREATE_NO_WINDOW

/// The Sondar that is installed, compared with this one.
pub enum Found {
    Nothing,
    Older(String),
    Same,
    Newer(String),
}

/// A test has folders of its own. It must not stop the Sondar you use, nor touch its entry in Settings > Apps.
fn testing() -> bool {
    std::env::var_os("SONDAR_HOME").is_some()
}

fn apps_entry() -> String {
    format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Sondar{}", if testing() { " test" } else { "" })
}

/// A folder of Windows, by the name of its variable. In a test it is one beside SONDAR_HOME, whatever Windows says.
fn place(name: &str) -> PathBuf {
    match std::env::var_os("SONDAR_HOME") {
        Some(test) => PathBuf::from(test).with_file_name(name),
        None => PathBuf::from(std::env::var(name).unwrap_or_default()),
    }
}

fn home() -> PathBuf {
    place("LOCALAPPDATA").join("Programs").join("Sondar")
}

fn target() -> PathBuf {
    home().join("native").join("sondar-native.exe")
}

fn menu() -> PathBuf {
    place("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs")
}

fn at_start() -> PathBuf {
    menu().join(r"Startup\Sondar.lnk")
}

fn hidden(cmd: &str, args: &[&str]) {
    let _ = Command::new(cmd).args(args).creation_flags(HIDDEN).status();
}

fn shortcut(link: &Path, args: &str) {
    let quoted = |p: &Path| p.display().to_string().replace('\'', "''"); // a name like O'Brien
    let (link, exe) = (quoted(link), quoted(&target()));
    hidden("powershell", &["-NoProfile", "-NonInteractive", "-Command", &format!(
        "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{link}');$s.TargetPath='{exe}';$s.Arguments='{args}';$s.IconLocation='{exe},0';$s.Save()"
    )]);
}

/// Does Sondar start with Windows?
pub fn starts_with_windows() -> bool {
    at_start().exists()
}

/// Switches that on or off. false: it did not work.
pub fn start_with_windows(on: bool) -> bool {
    if on {
        shortcut(&at_start(), "");
    } else {
        let _ = std::fs::remove_file(at_start());
    }
    starts_with_windows() == on
}

/// Is this file the downloaded setup, and not the installed program?
pub fn is_setup() -> bool {
    let Ok(me) = std::env::current_exe() else { return false };
    let inside = matches!((me.canonicalize(), home().canonicalize()), (Ok(m), Ok(h)) if m.starts_with(&h));
    !inside && me.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains("setup"))
}

pub fn found() -> Found {
    if !target().exists() {
        return Found::Nothing;
    }
    let there = installed_version();
    match compare(&there, env!("CARGO_PKG_VERSION")) {
        _ if there.is_empty() => Found::Same,
        Ordering::Less => Found::Older(there),
        Ordering::Equal => Found::Same,
        Ordering::Greater => Found::Newer(there),
    }
}

fn compare(a: &str, b: &str) -> Ordering {
    let numbers = |v: &str| v.split('.').map(|n| n.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    numbers(a).cmp(&numbers(b))
}

fn installed_version() -> String {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let (key, name, mut text) = (wide(&apps_entry()), wide("DisplayVersion"), [0u16; 32]);
    let mut bytes = std::mem::size_of_val(&text) as u32;
    let no = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr() as _, &mut bytes)
    };
    if no == 0 { String::from_utf16_lossy(&text).trim_end_matches('\0').into() } else { String::new() }
}

/// Every other Sondar on this PC closes, version 1 too: it holds the file and the shortcut keys.
fn stop_the_others() {
    if testing() {
        return;
    }
    let not_me = format!("PID ne {}", std::process::id());
    for name in ["Sondar.exe", "sondar-native.exe"] {
        hidden("taskkill", &["/F", "/IM", name, "/FI", &not_me]);
    }
    std::thread::sleep(std::time::Duration::from_millis(600));
}

/// The Sondar that is there stays as it is until the new one has arrived whole.
pub fn install(with_windows: bool) -> Result<(), String> {
    let exe = target();
    let (new, old) = (exe.with_extension("exe.new"), exe.with_extension("exe.old"));
    // only what is in the file: a copy would keep the mark "from the internet", and Windows would ask at every start
    let copied = std::fs::create_dir_all(home().join("native")).and_then(|_| std::env::current_exe()).and_then(std::fs::read).and_then(|me| std::fs::write(&new, me));
    if let Err(e) = copied {
        let _ = std::fs::remove_file(&new);
        return Err(format!("Sondar could not be copied to {}. {e}", home().display()));
    }
    stop_the_others();
    let _ = std::fs::remove_file(&old);
    if exe.exists() && std::fs::rename(&exe, &old).is_err() {
        let _ = std::fs::remove_file(&new);
        return Err("The Sondar that is there is still in use. Close it, then try again.".into());
    }
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("The new file could not be put in place. {e}"));
    }
    let _ = std::fs::remove_file(&old);
    shortcut(&menu().join("Sondar.lnk"), "--open");
    start_with_windows(with_windows);
    let (key, e) = (format!(r"HKCU\{}", apps_entry()), exe.display().to_string());
    for (name, kind, value) in [
        ("DisplayName", "REG_SZ", "Sondar"),
        ("DisplayVersion", "REG_SZ", env!("CARGO_PKG_VERSION")),
        ("Publisher", "REG_SZ", "Utkarsh Tiwari"),
        ("DisplayIcon", "REG_SZ", &e),
        ("UninstallString", "REG_SZ", &format!("\"{e}\" --uninstall")),
        ("InstallLocation", "REG_SZ", &home().display().to_string()),
        ("URLInfoAbout", "REG_SZ", "https://github.com/utkarshalpha/sondar"),
        ("NoModify", "REG_DWORD", "1"),
        ("NoRepair", "REG_DWORD", "1"),
    ] {
        hidden("reg", &["add", &key, "/v", name, "/t", kind, "/d", value, "/f"]);
    }
    util::log(&format!("installed into {e}"));
    Ok(())
}

pub fn open_installed() {
    if crate::window::pretend(|p| p.opened.push("Sondar".into())).is_some() {
        return;
    }
    let _ = Command::new(target()).arg("--open").spawn();
}

/// Takes Sondar off this PC, and with `data` everything it has kept. Its own file is still running: that goes in leave().
pub fn remove(data: bool) -> Result<(), String> {
    stop_the_others();
    let kept = util::home();
    // only ever the folder of that name, whatever the path says
    if data && kept.file_name().is_some_and(|n| n == ".sondar") && kept.exists() && std::fs::remove_dir_all(&kept).is_err() {
        return Err(format!("Some of your files are still open in another program. Close it, then try again. They are in {}", kept.display()));
    }
    for link in [menu().join("Sondar.lnk"), at_start()] {
        let _ = std::fs::remove_file(link);
    }
    hidden("reg", &["delete", &format!(r"HKCU\{}", apps_entry()), "/f"]);
    Ok(())
}

/// The last thing this process does: as soon as it has closed, its own folder goes too.
pub fn leave() {
    let (all, own) = (home(), home().join("native"));
    let _ = Command::new("cmd")
        .raw_arg(format!(
            "/D /C \"(for /L %i in (1,1,15) do @if exist \"{0}\" (ping -n 2 127.0.0.1 >nul & rmdir /S /Q \"{0}\" 2>nul)) & rmdir \"{1}\" 2>nul\"",
            own.display(), all.display()
        ))
        .current_dir(std::env::temp_dir()) // never in the folder that goes
        .creation_flags(HIDDEN)
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(compare("1.0.3", "2.0.0"), Ordering::Less);
        assert_eq!(compare("2.0.10", "2.0.9"), Ordering::Greater);
        assert_eq!(compare("2.0.0", "2.0.0"), Ordering::Equal);
    }
}

// Puts the Sondar icon and version into the .exe, so Explorer, the taskbar and shortcuts show them.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // Windows' own libraries are taken from the Windows folder only, never from the folder Sondar was downloaded to
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/sondar.ico");
        r.set("FileDescription", "Sondar");
        r.set("ProductName", "Sondar");
        r.compile().expect("icon resource");
    }
}

// Puts the Sondar icon into the .exe, so Explorer, the taskbar and shortcuts show it.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/sondar.ico");
        r.set("FileDescription", "Sondar");
        r.set("ProductName", "Sondar");
        r.compile().expect("icon resource");
    }
}

//! Puts the logo and version details inside `rustyard.exe`, which is where
//! Windows looks for them (Start menu, taskbar, Explorer).

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=assets/rustyard.ico");
    #[cfg(windows)]
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/rustyard.ico")
            .set("ProductName", "Rustyard")
            .set("FileDescription", "Rustyard");
        // Without the Windows SDK the program still works, only plainer.
        if let Err(e) = res.compile() {
            println!("cargo:warning=building without an icon: {e}");
        }
    }
}

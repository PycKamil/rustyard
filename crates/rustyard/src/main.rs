mod cli;
#[cfg(feature = "gui")]
mod gui;

use clap::Parser;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = cli::Cli::parse();
    match args.command {
        None | Some(cli::Command::Gui) => run_gui(),
        Some(cmd) => {
            stop_quietly_when_output_closes();
            match cli::run(cmd) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("error: {e}");
                    ExitCode::FAILURE
                }
            }
        }
    }
}

/// `rustyard list | head -1`: the reader leaves before everything is
/// printed. `println!` panics then; end like other command-line tools do.
fn stop_quietly_when_output_closes() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let closed = info
            .payload()
            .downcast_ref::<String>()
            .is_some_and(|m| m.starts_with("failed printing to stdout"));
        if closed {
            std::process::exit(0);
        }
        report(info);
    }));
}

#[cfg(feature = "gui")]
fn run_gui() -> ExitCode {
    #[cfg(windows)]
    {
        detach_own_console();
        report_in_a_box_on_panic();
    }
    // wgpu picks Vulkan first on Windows. Measured on an affected machine,
    // every Vulkan swapchain resize stalled about 2 s (60 resize steps:
    // 60-120 s), against about 50 ms per step on DX12. Prefer DX12 unless
    // the user chose a backend; iced still falls back to software rendering
    // if no GPU backend works.
    #[cfg(windows)]
    if std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: set before the GUI starts any other thread.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }
    #[cfg(target_os = "macos")]
    extend_launchd_path();
    match gui::run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            #[cfg(windows)]
            if !has_console() {
                show_error(&format!("Rustyard could not open its window.\n\n{e}"));
            }
            ExitCode::FAILURE
        }
    }
}

/// An app opened from Finder or the Dock gets launchd's PATH
/// (`/usr/bin:/bin:/usr/sbin:/sbin`), so Homebrew, Cargo and Rustyard's own
/// bin directory would look missing. Append the usual user directories that
/// exist and are not already listed; a terminal's PATH keeps its order.
#[cfg(all(target_os = "macos", feature = "gui"))]
fn extend_launchd_path() {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<std::path::PathBuf> = std::env::split_paths(&current).collect();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let mut extra: Vec<std::path::PathBuf> = Vec::new();
    if let Some(home) = &home {
        extra.push(home.join(".local/bin"));
        extra.push(home.join(".cargo/bin"));
    }
    for d in [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        "/usr/local/bin",
        "/usr/local/sbin",
    ] {
        extra.push(d.into());
    }
    let before = dirs.len();
    for d in extra {
        if d.is_dir() && !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    if dirs.len() == before {
        return;
    }
    if let Ok(path) = std::env::join_paths(dirs) {
        // SAFETY: set before the GUI starts any other thread.
        unsafe { std::env::set_var("PATH", path) };
    }
}

#[cfg(not(feature = "gui"))]
fn run_gui() -> ExitCode {
    use clap::CommandFactory;
    let _ = cli::Cli::command().print_help();
    ExitCode::SUCCESS
}

/// Rustyard is one console-subsystem binary, so the CLI behaves normally in
/// terminals. When the GUI is started from Explorer, Windows creates a
/// console just for this process; release it so no empty window lingers.
#[cfg(all(windows, feature = "gui"))]
fn detach_own_console() {
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
        fn SetStdHandle(which: u32, handle: *mut std::ffi::c_void) -> i32;
    }
    let mut pids = [0u32; 2];
    // SAFETY: the buffer is valid for `count` entries; the calls have no other preconditions.
    unsafe {
        if GetConsoleProcessList(pids.as_mut_ptr(), pids.len() as u32) == 1 {
            FreeConsole();
            // The standard handles still name the closed console. Left like
            // that, starting a setup program, a package manager or Rustyard
            // itself fails with "The request is not supported".
            for which in [-10i32, -11, -12] {
                SetStdHandle(which as u32, std::ptr::null_mut());
            }
        }
    }
}

#[cfg(all(windows, feature = "gui"))]
fn has_console() -> bool {
    unsafe extern "system" {
        fn GetConsoleWindow() -> *mut std::ffi::c_void;
    }
    // SAFETY: no preconditions.
    !unsafe { GetConsoleWindow() }.is_null()
}

/// Without a console, a panic message goes nowhere and the window just
/// vanishes. Release builds abort on panic, so say why before that.
#[cfg(all(windows, feature = "gui"))]
fn report_in_a_box_on_panic() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(info);
        if !has_console() {
            show_error(&format!("Rustyard stopped unexpectedly.\n\n{info}"));
        }
    }));
}

/// A message box, for errors no console is left to show.
#[cfg(all(windows, feature = "gui"))]
fn show_error(message: &str) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut std::ffi::c_void, text: *const u16, caption: *const u16, kind: u32) -> i32;
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, caption) = (wide(message), wide("Rustyard"));
    const MB_ICONERROR: u32 = 0x10;
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), text.as_ptr(), caption.as_ptr(), MB_ICONERROR) };
}

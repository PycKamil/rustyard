//! Windows Start menu entries: one per windowed app Rustyard installs, and
//! one for Rustyard itself if the user wants it. Shortcuts are made through
//! the system's own `IShellLink`, so paths are passed as data.

use crate::Result;
use crate::paths::Paths;
use std::path::{Path, PathBuf};

/// Where the shortcut for an app called `name` goes.
pub fn entry(paths: &Paths, name: &str) -> PathBuf {
    let clean: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .collect();
    let clean = clean.trim().trim_end_matches('.');
    let clean = if clean.is_empty() { "App" } else { clean };
    paths.desktop_entries.join(format!("{clean}.lnk"))
}

/// Rustyard's own entry sits next to the folder with the apps it installed.
pub fn own_entry(paths: &Paths) -> PathBuf {
    paths.desktop_entries.with_file_name("Rustyard.lnk")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Own {
    Missing,
    /// Opens the copy of Rustyard that is running now.
    Here,
    /// Opens another copy, which still exists.
    Elsewhere,
    /// Opens a copy that is gone.
    Broken,
}

pub fn own_state(paths: &Paths) -> Own {
    let entry = own_entry(paths);
    if !entry.exists() {
        return Own::Missing;
    }
    match target(&entry) {
        Ok(t) if !t.exists() => Own::Broken,
        Ok(t) if std::env::current_exe().is_ok_and(|e| same_file(&e, &t)) => Own::Here,
        _ => Own::Elsewhere,
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Make Rustyard's entry open the running copy.
pub fn add_own(paths: &Paths) -> Result<()> {
    create(&own_entry(paths), &std::env::current_exe()?, "The Rust app store")
}

pub fn remove_own(paths: &Paths) -> Result<()> {
    let entry = own_entry(paths);
    if entry.exists() {
        std::fs::remove_file(entry)?;
    }
    Ok(())
}

#[cfg(windows)]
mod com {
    use crate::{Error, Result};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile,
        STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    use windows::core::{Interface, PCWSTR};

    fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
        s.as_ref().encode_wide().chain([0]).collect()
    }

    /// Run `f` on a thread of its own, so COM's per-thread setup never
    /// meets the one the window toolkit made.
    fn with_link<T: Send>(f: impl FnOnce(&IShellLinkW) -> windows::core::Result<T> + Send) -> Result<T> {
        std::thread::scope(|s| {
            s.spawn(|| {
                // SAFETY: COM is initialised and released on this thread, and
                // the interface is dropped before it is released.
                unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
                    let r = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER)
                        .and_then(|link| f(&link));
                    CoUninitialize();
                    r
                }
            })
            .join()
            .map_err(|_| Error::new("the Start menu helper stopped unexpectedly"))?
            .map_err(|e| {
                Error::new(format!(
                    "Windows could not handle the Start menu shortcut: {}",
                    e.message()
                ))
            })
        })
    }

    pub fn create(entry: &Path, program: &Path, description: &str) -> Result<()> {
        if let Some(dir) = entry.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let (file, exe, about) = (wide(entry), wide(program), wide(description));
        let dir = wide(program.parent().unwrap_or(Path::new("")));
        // SAFETY: every pointer is a NUL-terminated buffer that outlives the call.
        with_link(|link| unsafe {
            link.SetPath(PCWSTR(exe.as_ptr()))?;
            link.SetWorkingDirectory(PCWSTR(dir.as_ptr()))?;
            link.SetDescription(PCWSTR(about.as_ptr()))?;
            link.cast::<IPersistFile>()?.Save(PCWSTR(file.as_ptr()), true)
        })
    }

    pub fn target(entry: &Path) -> Result<PathBuf> {
        let file = wide(entry);
        // SAFETY: as above; the buffer's length is passed with it.
        with_link(|link| unsafe {
            link.cast::<IPersistFile>()?.Load(PCWSTR(file.as_ptr()), STGM_READ)?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0)?;
            let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
            Ok(PathBuf::from(std::ffi::OsString::from_wide(&buf[..len])))
        })
    }
}

#[cfg(windows)]
pub use com::{create, target};

#[cfg(not(windows))]
pub fn create(_: &Path, _: &Path, _: &str) -> Result<()> {
    crate::bail!("the Start menu only exists on Windows")
}

#[cfg(not(windows))]
pub fn target(_: &Path) -> Result<PathBuf> {
    crate::bail!("the Start menu only exists on Windows")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stay_inside_the_folder() {
        let paths = Paths::under(PathBuf::from("/r"));
        for (name, file) in [
            ("Zed", "Zed.lnk"),
            (r"..\..\evil", "....evil.lnk"),
            ("a: b?", "a b.lnk"),
            ("...", "App.lnk"),
        ] {
            let e = entry(&paths, name);
            assert_eq!(e, paths.desktop_entries.join(file));
            assert!(paths.is_managed(&e));
        }
    }

    #[cfg(windows)]
    #[test]
    fn shortcut_round_trip() {
        let dir = crate::archive::tests::temp_dir("start menu æ 日本");
        let paths = Paths::under(dir.clone());
        assert_eq!(own_state(&paths), Own::Missing);
        add_own(&paths).unwrap();
        assert_eq!(own_state(&paths), Own::Here);

        let other = dir.join("ø.exe");
        std::fs::write(&other, "x").unwrap();
        create(&own_entry(&paths), &other, "test").unwrap();
        assert!(same_file(&target(&own_entry(&paths)).unwrap(), &other));
        assert_eq!(own_state(&paths), Own::Elsewhere);
        std::fs::remove_file(&other).unwrap();
        assert_eq!(own_state(&paths), Own::Broken);

        remove_own(&paths).unwrap();
        assert_eq!(own_state(&paths), Own::Missing);
        std::fs::remove_dir_all(dir).ok();
    }
}

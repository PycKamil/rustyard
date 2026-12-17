//! Where Rustyard keeps things. Everything lives in per-user directories;
//! Rustyard never needs administrator rights for the files it manages.
//!
//! | what        | Windows                       | macOS                                  | Linux                  |
//! |-------------|-------------------------------|----------------------------------------|------------------------|
//! | data        | `%LOCALAPPDATA%\rustyard`     | `~/Library/Application Support/rustyard` | `~/.local/share/rustyard` |
//! | executables | `<data>\bin`                  | `~/.local/bin`                         | `~/.local/bin`         |
//! | app bundles | –                             | `~/Applications`                       | –                      |
//! | launchers   | `Rustyard Apps` in the Start menu | –                                  | `~/.local/share/applications` |
//!
//! Setting `RUSTYARD_HOME` puts everything under one directory (portable
//! mode, and what the tests use).

use crate::Result;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Paths {
    pub data: PathBuf,
    pub cache: PathBuf,
    pub config_file: PathBuf,
    pub bin: PathBuf,
    pub apps: PathBuf,
    pub receipts: PathBuf,
    pub staging: PathBuf,
    pub downloads: PathBuf,
    /// macOS `.app` bundles.
    pub mac_apps: PathBuf,
    /// Launcher entries: Linux `.desktop` files, Windows Start menu shortcuts.
    pub desktop_entries: PathBuf,
}

impl Paths {
    pub fn detect() -> Result<Paths> {
        if let Some(home) = std::env::var_os("RUSTYARD_HOME").filter(|v| !v.is_empty()) {
            return Ok(Paths::under(PathBuf::from(home)));
        }
        let home = dirs::home_dir().ok_or_else(|| crate::Error::new("cannot find the home directory"))?;
        let data = dirs::data_local_dir()
            .unwrap_or_else(|| home.join(".local/share"))
            .join("rustyard");
        let cache = dirs::cache_dir().unwrap_or_else(|| data.join("cache")).join("rustyard");
        let config_dir = dirs::config_dir().unwrap_or_else(|| data.clone()).join("rustyard");
        let bin = if cfg!(windows) {
            data.join("bin")
        } else {
            home.join(".local").join("bin")
        };
        Ok(Paths {
            config_file: config_dir.join("config.toml"),
            apps: data.join("apps"),
            receipts: data.join("receipts"),
            staging: data.join("staging"),
            downloads: data.join("downloads"),
            mac_apps: home.join("Applications"),
            desktop_entries: if cfg!(windows) {
                dirs::config_dir()
                    .unwrap_or_else(|| data.clone())
                    .join(r"Microsoft\Windows\Start Menu\Programs\Rustyard Apps")
            } else {
                dirs::data_dir()
                    .unwrap_or_else(|| home.join(".local/share"))
                    .join("applications")
            },
            bin,
            data,
            cache,
        })
    }

    pub fn under(root: PathBuf) -> Paths {
        Paths {
            cache: root.join("cache"),
            config_file: root.join("config.toml"),
            bin: root.join("bin"),
            apps: root.join("apps"),
            receipts: root.join("receipts"),
            staging: root.join("staging"),
            downloads: root.join("downloads"),
            mac_apps: root.join("Applications"),
            desktop_entries: root.join("applications"),
            data: root,
        }
    }

    /// Roots inside which Rustyard may create and delete files. A receipt
    /// path outside these roots is never deleted, whatever the receipt says.
    pub fn managed_roots(&self) -> [&Path; 5] {
        [
            &self.bin,
            &self.apps,
            &self.mac_apps,
            &self.desktop_entries,
            &self.downloads,
        ]
    }

    /// `path` is strictly inside a managed root and has no `..` components.
    pub fn is_managed(&self, path: &Path) -> bool {
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return false;
        }
        self.managed_roots()
            .iter()
            .any(|root| path.starts_with(root) && path != *root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn managed_roots() {
        let p = Paths::under(PathBuf::from("/r"));
        assert!(p.is_managed(Path::new("/r/bin/rg")));
        assert!(p.is_managed(Path::new("/r/apps/zed/zed")));
        assert!(!p.is_managed(Path::new("/r/bin")));
        assert!(!p.is_managed(Path::new("/r/bin/../../etc/passwd")));
        assert!(!p.is_managed(Path::new("/usr/bin/grep")));
        assert!(!p.is_managed(Path::new("/r/receipts/x.toml")));
    }
}

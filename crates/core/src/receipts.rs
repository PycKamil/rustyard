//! Installation receipts: one small TOML file per managed application,
//! recording what was installed, how, and exactly which files Rustyard
//! created. Uninstall removes those files and nothing else.

use crate::assets::Format;
use crate::paths::Paths;
use crate::pkgmgr::Manager;
use crate::{Result, bail};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Receipt {
    pub id: String,
    pub name: String,
    pub version: String,
    pub method: Method,
    /// Download URL, or `<manager>:<package>`.
    pub source: String,
    pub verification: Verification,
    /// Seconds since the Unix epoch.
    pub installed_at: u64,
    /// Files and directories Rustyard created and owns.
    #[serde(default)]
    pub files: Vec<PathBuf>,
    /// Program links/copies placed in the bin directory.
    #[serde(default)]
    pub executables: Vec<PathBuf>,
    /// What "Open" starts.
    #[serde(default)]
    pub launch: Option<PathBuf>,
    #[serde(default)]
    pub gui: bool,
    /// Old command names this app has taken over.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub replaces: Vec<crate::replace::Takeover>,
    /// SHA-256 of each copied program in the bin directory, by file name, as
    /// Rustyard left it. Links need none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub copies: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Method {
    /// Rustyard placed the files itself and can update and remove them.
    Managed { format: Format },
    /// The OS installer did the work; Rustyard only kept the verified download.
    Assisted { format: Format },
    /// Delegated to a package manager.
    Package { manager: Manager, package: String },
}

impl Method {
    pub fn label(&self) -> String {
        match self {
            Method::Managed { format } => format!("Managed by Rustyard ({})", format.label()),
            Method::Assisted { format } => format!("Installed with the system installer ({})", format.label()),
            Method::Package { manager, package } => format!("{} package `{package}`", manager.label()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verification {
    /// Matched a checksum file published by the project.
    PublisherChecksum,
    /// Matched a SHA-256 pinned in the reviewed registry manifest.
    RegistryPin,
    /// Matched the SHA-256 GitHub recorded when the asset was uploaded.
    GithubDigest,
    /// Delegated to a package manager, which does its own verification.
    PackageManager,
    /// No checksum was available.
    Unverified,
}

impl Verification {
    pub fn is_verified(self) -> bool {
        !matches!(self, Verification::Unverified)
    }

    pub fn label(self) -> &'static str {
        match self {
            Verification::PublisherChecksum => "Verified: publisher checksum",
            Verification::RegistryPin => "Verified: registry checksum",
            Verification::GithubDigest => "Verified: GitHub upload digest",
            Verification::PackageManager => "Verified by package manager",
            Verification::Unverified => "Unverified: no checksum published",
        }
    }

    pub fn explain(self) -> &'static str {
        match self {
            Verification::PublisherChecksum => {
                "The download matched the SHA-256 checksum the project published with the release."
            }
            Verification::RegistryPin => {
                "The download matched the SHA-256 checksum recorded in the reviewed registry manifest."
            }
            Verification::GithubDigest => {
                "The download matched the SHA-256 digest GitHub computed when the file was uploaded to the release. \
                 This proves the file was not altered in transit; it does not prove who built it."
            }
            Verification::PackageManager => "The package manager verified the package with its own mechanisms.",
            Verification::Unverified => {
                "The project published no checksum, so Rustyard could not confirm the file's integrity beyond HTTPS."
            }
        }
    }
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Write via a temporary file and rename, so readers never see half a file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })?;
    Ok(())
}

fn file(paths: &Paths, id: &str) -> Result<PathBuf> {
    if !crate::manifest::is_valid_id(id) {
        bail!("invalid application id `{id}`");
    }
    Ok(paths.receipts.join(format!("{id}.toml")))
}

pub fn load(paths: &Paths, id: &str) -> Option<Receipt> {
    let text = std::fs::read_to_string(file(paths, id).ok()?).ok()?;
    toml::from_str(&text).ok()
}

pub fn load_all(paths: &Paths) -> Vec<Receipt> {
    let Ok(dir) = std::fs::read_dir(&paths.receipts) else {
        return Vec::new();
    };
    let mut v: Vec<Receipt> = dir
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|x| x == "toml"))
        .filter_map(|e| toml::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
        .collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

pub fn save(paths: &Paths, r: &Receipt) -> Result<()> {
    write_atomic(&file(paths, &r.id)?, toml::to_string_pretty(r)?.as_bytes())
}

pub fn delete(paths: &Paths, id: &str) -> Result<()> {
    let f = file(paths, id)?;
    if f.exists() {
        std::fs::remove_file(f)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = crate::archive::tests::temp_dir("receipt");
        let paths = Paths::under(dir.clone());
        let r = Receipt {
            id: "ripgrep".into(),
            name: "ripgrep".into(),
            version: "14.1.1".into(),
            method: Method::Managed { format: Format::Zip },
            source: "https://example.com/rg.zip".into(),
            verification: Verification::PublisherChecksum,
            installed_at: 1,
            files: vec![paths.apps.join("ripgrep")],
            executables: vec![paths.bin.join("rg")],
            launch: Some(paths.bin.join("rg")),
            gui: false,
            replaces: vec![crate::replace::Takeover {
                command: "grep".into(),
                mode: crate::replace::Mode::Retire,
                program: "rg".into(),
            }],
            copies: [("rg.exe".to_string(), "ab".to_string())].into(),
        };
        save(&paths, &r).unwrap();
        assert_eq!(load(&paths, "ripgrep").unwrap(), r);
        assert_eq!(load_all(&paths), vec![r.clone()]);
        let pkg = Receipt {
            id: "zed".into(),
            method: Method::Package {
                manager: Manager::Homebrew,
                package: "zed".into(),
            },
            ..r
        };
        save(&paths, &pkg).unwrap();
        assert_eq!(load(&paths, "zed").unwrap(), pkg);
        delete(&paths, "zed").unwrap();
        assert!(load(&paths, "zed").is_none());
        assert!(load(&paths, "../evil").is_none());
        std::fs::remove_dir_all(dir).ok();
    }
}

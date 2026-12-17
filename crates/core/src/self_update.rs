//! Rustyard updating itself: the registry index names the newest release, and
//! the program replaces its own file with the one from that release.
//!
//! Stricter than installing an application: the files must come from
//! Rustyard's own releases whatever the index says, must match a published
//! checksum, and the new program must start before it takes over.

use crate::assets::{self, Asset, Filter, Resolution};
use crate::install::{self, Action, Cleanup, Progress};
use crate::paths::Paths;
use crate::platform::Platform;
use crate::registry::Index;
use crate::{Error, Result, archive, bail, net, receipts, version};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const OWNER: &str = "rustyardorg";
pub const REPO: &str = "rustyard";
/// Stands for Rustyard itself where an application id is expected.
pub const ID: &str = "rustyard";
const DOWNLOADS: &str = "https://github.com/rustyardorg/rustyard/releases/download/";

/// Rustyard's newest release, as recorded in the index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub assets: Vec<Asset>,
}

/// The release in the index, when it is newer than `current`.
pub fn available<'a>(index: &'a Index, current: &str) -> Option<&'a Release> {
    index
        .rustyard
        .as_ref()
        .filter(|r| version::is_newer(&r.version, current))
}

/// This program's file. Homebrew starts it through a link, which an update
/// must not replace. Ask once, at start: after an update Linux answers with
/// the old file's new name.
pub fn this_program() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(windows) {
        Some(exe)
    } else {
        exe.canonicalize().ok()
    }
}

/// What to do instead, when something else put this copy here and would lose
/// track of it.
pub fn managed_elsewhere(exe: &Path) -> Option<&'static str> {
    let parts: Vec<String> = exe
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect();
    let has = |name: &str| parts.iter().any(|p| p == name);
    if parts.iter().any(|p| p.ends_with(".app")) {
        // Changing a file inside the bundle would break its signature.
        Some("Update it with `brew upgrade --cask rustyard`, or download the new Rustyard.app.")
    } else if has(".cargo") {
        Some("It was installed with Cargo. Run the same `cargo install` command again to update it.")
    } else if has("cellar") || has("scoop") || has("winget") || exe.starts_with("/nix") || exe.starts_with("/usr/bin") {
        Some("It was installed with a package manager. Update it there.")
    } else {
        None
    }
}

fn exe_name(exe: &Path) -> String {
    exe.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Windows cannot delete a running program, so an update leaves the old one
/// beside the new under this name until the next start.
fn aside_prefix(exe: &Path) -> String {
    format!(".{}.old-", exe_name(exe))
}

/// Delete what earlier updates left behind. Copies still running stay.
pub fn clean_up(exe: &Path) {
    let prefix = aside_prefix(exe);
    let Some(entries) = exe.parent().and_then(|d| fs::read_dir(d).ok()) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = fs::remove_file(e.path());
        }
    }
}

/// Put `new` where `exe` is. `exe` is always either fully old or fully new.
fn swap(new: &Path, exe: &Path) -> Result<()> {
    let denied = |e: std::io::Error| Error::new(format!("Rustyard cannot change {}: {e}", exe.display()));
    let stamp = format!("{}-{}", std::process::id(), receipts::now());
    // First into the same folder, so that what remains is two renames.
    let next = exe.with_file_name(format!(".{}.new-{stamp}", exe_name(exe)));
    let aside = exe.with_file_name(format!("{}{stamp}", aside_prefix(exe)));
    let placed = fs::copy(new, &next)
        .map_err(denied)
        .and_then(|_| install::make_executable(&next))
        .and_then(|()| fs::rename(exe, &aside).map_err(denied))
        .and_then(|()| {
            fs::rename(&next, exe).map_err(|e| {
                let _ = fs::rename(&aside, exe);
                denied(e)
            })
        });
    if placed.is_err() {
        let _ = fs::remove_file(&next);
        return placed;
    }
    let _ = fs::remove_file(&aside);
    Ok(())
}

/// Start the program and check that it is the version it should be.
fn check_runs(program: &Path, expected: &str) -> Result<()> {
    let mut cmd = std::process::Command::new(program);
    cmd.arg("--version").stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| Error::new(format!("the new version does not start on this computer: {e}")))?;
    let said = String::from_utf8_lossy(&out.stdout);
    if !out.status.success() || said.trim() != format!("rustyard {}", version::display(expected)) {
        bail!("the new version does not run correctly on this computer, so nothing was changed");
    }
    Ok(())
}

fn programs(release: &Release) -> Vec<Asset> {
    release
        .assets
        .iter()
        .filter(|a| a.url.starts_with(DOWNLOADS))
        // The plain program, not the `Rustyard-…-macos-universal` app bundle.
        .filter(|a| a.name.starts_with("rustyard-"))
        .cloned()
        .collect()
}

/// Download `release`, check it and put it where `exe` is. The running
/// program carries on as the old version until it is started again.
pub fn update(
    release: &Release,
    platform: Platform,
    exe: &Path,
    paths: &Paths,
    progress: &mut dyn FnMut(Progress),
) -> Result<()> {
    if let Some(why) = managed_elsewhere(exe) {
        bail!("{why}");
    }
    clean_up(exe);
    let own = programs(release);
    let (asset, format) = match assets::resolve(&own, platform, Filter::default()) {
        Resolution::Selected { asset, format, .. } if format.is_archive() => (asset, format),
        _ => bail!(
            "Rustyard {} has no download for {platform}",
            version::display(&release.version)
        ),
    };
    let (action, _) = install::download_action(&own, asset, format, &mut Vec::new());
    let Action::Download {
        url, file_name, check, ..
    } = action
    else {
        bail!("not a download");
    };

    let stage = paths
        .staging
        .join(format!("{ID}-{}-{}", std::process::id(), receipts::now()));
    fs::create_dir_all(&stage)?;
    let _cleanup = Cleanup(stage.clone());
    let dl = stage.join("download");
    let sha = net::download(&url, &dl, &mut |done, total| {
        progress(Progress::Download { done, total })
    })?;
    progress(Progress::Verify);
    if !install::verify(&check, &file_name, &sha)?.is_verified() {
        bail!("{file_name} has no published checksum to check it against, so nothing was changed");
    }
    progress(Progress::Extract);
    let content = stage.join("content");
    let wanted = format!("rustyard{}", platform.exe_suffix());
    let new: PathBuf = archive::extract(&dl, format, &content)?
        .iter()
        .find(|f| f.path.file_name().is_some_and(|n| n == wanted.as_str()))
        .map(|f| content.join(&f.path))
        .ok_or_else(|| Error::new(format!("{file_name} does not contain {wanted}")))?;
    install::make_executable(&new)?;
    check_runs(&new, &release.version)?;
    progress(Progress::Install);
    swap(&new, exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::tests::temp_dir;
    use crate::registry::BUNDLED;

    fn release(version: &str, url: &str) -> Release {
        Release {
            version: version.into(),
            assets: vec![Asset {
                name: "rustyard-v9.0.0-x86_64-pc-windows-msvc.zip".into(),
                url: url.into(),
                size: 1,
                digest: None,
            }],
        }
    }

    #[test]
    fn offers_only_newer_versions() {
        let mut index = Index::parse(BUNDLED.as_bytes()).unwrap();
        index.rustyard = Some(release("v0.4.0", "https://example.com/a.zip"));
        assert!(available(&index, "0.3.9").is_some());
        assert!(available(&index, "0.4.0").is_none());
        assert!(available(&index, "0.5.0").is_none());
        index.rustyard = None;
        assert!(available(&index, "0.0.1").is_none());
    }

    #[test]
    fn refuses_files_from_elsewhere() {
        let dir = temp_dir("self-elsewhere");
        let exe = dir.join("rustyard.exe");
        fs::write(&exe, "old").unwrap();
        let paths = Paths::under(dir.join("home"));
        let r = release(
            "v9.0.0",
            "https://github.com/someone/rustyard/releases/download/v9/x.zip",
        );
        let err = update(&r, Platform::TARGETS[0], &exe, &paths, &mut |_| {}).unwrap_err();
        assert!(err.0.contains("no download"), "{err}");
        assert_eq!(fs::read_to_string(&exe).unwrap(), "old");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_the_program_for_every_platform() {
        let mut r = release("v1.0.0", "");
        let targets = [
            "aarch64-apple-darwin.tar.gz",
            "x86_64-apple-darwin.tar.gz",
            "aarch64-pc-windows-msvc.zip",
            "x86_64-pc-windows-msvc.zip",
            "aarch64-unknown-linux-gnu.tar.gz",
            "x86_64-unknown-linux-gnu.tar.gz",
        ];
        r.assets = targets
            .iter()
            .map(|t| format!("rustyard-v1.0.0-{t}"))
            .chain(["Rustyard-v1.0.0-macos-universal.zip".to_string()])
            .flat_map(|n| [n.clone(), format!("{n}.sha256")])
            .map(|name| Asset {
                url: format!("{DOWNLOADS}v1.0.0/{name}"),
                name,
                size: 1,
                digest: None,
            })
            .collect();
        let own = programs(&r);
        for p in Platform::TARGETS {
            match assets::resolve(&own, p, Filter::default()) {
                Resolution::Selected { asset, emulated, .. } => {
                    assert!(
                        asset.name.starts_with("rustyard-v1.0.0-") && !emulated,
                        "{p}: {}",
                        asset.name
                    );
                }
                other => panic!("{p}: {other:?}"),
            }
        }
    }

    #[test]
    fn leaves_managed_copies_alone() {
        assert!(managed_elsewhere(Path::new("/home/a/.cargo/bin/rustyard")).is_some());
        assert!(managed_elsewhere(Path::new("/opt/homebrew/Cellar/rustyard/1/bin/rustyard")).is_some());
        assert!(managed_elsewhere(Path::new("/Applications/Rustyard.app/Contents/MacOS/rustyard")).is_some());
        assert!(managed_elsewhere(Path::new("/home/a/Downloads/rustyard")).is_none());
    }

    #[test]
    fn swaps_and_cleans_up() {
        let dir = temp_dir("self-swap");
        let (exe, new) = (dir.join("rustyard"), dir.join("fresh"));
        fs::write(&exe, "old").unwrap();
        fs::write(&new, "new").unwrap();
        swap(&new, &exe).unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");

        fs::write(dir.join(".rustyard.old-1-2"), "older").unwrap();
        fs::write(dir.join("rustyard.old-mine"), "keep").unwrap();
        clean_up(&exe);
        assert!(!dir.join(".rustyard.old-1-2").exists());
        assert!(dir.join("rustyard.old-mine").exists());

        // A failed swap leaves the program as it was.
        assert!(swap(&dir.join("missing"), &exe).is_err());
        assert_eq!(fs::read_to_string(&exe).unwrap(), "new");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(dir).unwrap();
    }
}

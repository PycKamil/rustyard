//! The installation engine: one plan → execute → receipt pipeline behind a
//! single Install / Update / Open / Uninstall interface, whatever the
//! underlying distribution mechanism is.
//!
//! 1. [`plan`] decides *how* to install on this machine, deterministically:
//!    manifest override → best GitHub release asset → an installed package
//!    manager → building from source with Cargo. Nothing is downloaded or
//!    changed yet; the plan is shown to the user for explicit approval.
//! 2. [`execute`] downloads into a private staging directory, verifies the
//!    checksum, extracts safely, swaps the result into place atomically and
//!    writes a receipt listing every file it created.
//! 3. [`uninstall`] removes exactly the files in the receipt, and only if
//!    they are inside Rustyard's own directories.

mod launch;
mod place;
mod plan;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unattended_tests;

pub use launch::launch;
use launch::open_installer;
pub(crate) use place::make_executable;
use place::*;
pub(crate) use plan::download_action;
pub use plan::{Action, Check, Host, Plan, plan};

use crate::archive::{self, Extracted};
use crate::assets::{self, Asset, Filter, Format, Resolution};
use crate::config::Config;
use crate::manifest::{Kind, Source, url_file_name};
use crate::paths::Paths;
use crate::pkgmgr::{Manager, which};
use crate::platform::{Os, Platform};
use crate::receipts::{self, Method, Receipt, Verification};
use crate::registry::{App, Index};
use crate::{Error, Result, bail, github, net, start_menu, version};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    Download { done: u64, total: u64 },
    Verify,
    Extract,
    Install,
    Run(String),
}

/// Removes the staging directory however `execute` ends.
pub(crate) struct Cleanup(pub(crate) PathBuf);
impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sanitize_file_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "._+-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    let s = s.trim_start_matches('.').to_string();
    if s.is_empty() { "download".into() } else { s }
}

pub(crate) fn verify(check: &Check, original_name: &str, actual: &str) -> Result<Verification> {
    let mismatch = || {
        Error::new(format!(
            "{original_name} does not match its published checksum. It may have been corrupted or tampered with, so it was deleted and nothing was installed."
        ))
    };
    if let Some(pin) = &check.pinned {
        return if pin.eq_ignore_ascii_case(actual) {
            Ok(Verification::RegistryPin)
        } else {
            Err(mismatch())
        };
    }
    let mut result = Verification::Unverified;
    if let Some((url, single)) = &check.checksum_file
        && let Some(expected) = net::get_text(url)
            .ok()
            .and_then(|t| assets::parse_checksum(&t, original_name, *single))
    {
        if !expected.eq_ignore_ascii_case(actual) {
            return Err(mismatch());
        }
        result = Verification::PublisherChecksum;
    }
    if let Some(d) = check.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        if !d.eq_ignore_ascii_case(actual) {
            return Err(mismatch());
        }
        if result == Verification::Unverified {
            result = Verification::GithubDigest;
        }
    }
    Ok(result)
}

/// The user, or the rule for automatic updates, agreed to a download that
/// would be checked. Without the check it is a different agreement.
fn keeps_promise(planned: Verification, actual: Verification, file_name: &str) -> Result<()> {
    if planned.is_verified() && !actual.is_verified() {
        bail!(
            "The published checksum for {file_name} could not be read, so the download was not checked and nothing was installed. Try again later."
        );
    }
    Ok(())
}

/// Run the plan. `interactive` is true when a terminal is attached (CLI).
pub fn execute(
    plan: &Plan,
    app: &App,
    host: &Host,
    paths: &Paths,
    interactive: bool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Receipt> {
    let base = Receipt {
        id: plan.id.clone(),
        name: plan.name.clone(),
        version: plan.version.clone(),
        method: Method::Managed { format: Format::Binary },
        source: String::new(),
        verification: plan.verification,
        installed_at: receipts::now(),
        files: Vec::new(),
        executables: Vec::new(),
        launch: None,
        gui: app.manifest.gui,
        // Updating keeps the names the app has taken over.
        replaces: receipts::load(paths, &plan.id).map(|r| r.replaces).unwrap_or_default(),
        copies: Default::default(),
    };

    let receipt = match &plan.action {
        Action::Package { manager, package } => {
            let cmd = manager.command(true, package)?;
            progress(Progress::Run(cmd.display()));
            cmd.run(interactive)?;
            Receipt {
                method: Method::Package {
                    manager: *manager,
                    package: package.clone(),
                },
                source: format!("{}:{package}", manager.key()),
                verification: Verification::PackageManager,
                ..base
            }
        }
        Action::Download {
            url,
            file_name,
            format,
            check,
            ..
        } => {
            let stage = paths
                .staging
                .join(format!("{}-{}-{}", plan.id, std::process::id(), receipts::now()));
            fs::create_dir_all(&stage)?;
            let _cleanup = Cleanup(stage.clone());
            let dl = stage.join("dl").join(sanitize_file_name(file_name));
            let sha = net::download(url, &dl, &mut |done, total| {
                progress(Progress::Download { done, total })
            })?;
            progress(Progress::Verify);
            let verification = verify(check, file_name, &sha)?;
            keeps_promise(plan.verification, verification, file_name)?;
            let base = Receipt {
                source: url.clone(),
                verification,
                ..base
            };
            let content = stage.join("content");
            match format {
                f if f.is_archive() => {
                    progress(Progress::Extract);
                    let files = archive::extract(&dl, *f, &content)?;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &files,
                        Receipt {
                            method: Method::Managed { format: *f },
                            ..base
                        },
                    )?
                }
                Format::Binary | Format::AppImage => {
                    let name = if *format == Format::AppImage {
                        format!("{}.AppImage", plan.id)
                    } else {
                        let stem = app.manifest.binaries.first().map(String::as_str).unwrap_or(&plan.id);
                        format!("{stem}{}", host.platform.exe_suffix())
                    };
                    fs::create_dir_all(&content)?;
                    fs::rename(&dl, content.join(&name))?;
                    make_executable(&content.join(&name))?;
                    let files = [Extracted {
                        path: PathBuf::from(name),
                        executable: true,
                    }];
                    let gui = base.gui || *format == Format::AppImage;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &files,
                        Receipt {
                            method: Method::Managed { format: *format },
                            gui,
                            ..base
                        },
                    )?
                }
                Format::Dmg => {
                    progress(Progress::Extract);
                    copy_app_from_dmg(&dl, &stage.join("mnt"), &content)?;
                    progress(Progress::Install);
                    place(
                        app,
                        host,
                        paths,
                        &content,
                        &[],
                        Receipt {
                            method: Method::Managed { format: Format::Dmg },
                            ..base
                        },
                    )?
                }
                Format::Msi | Format::Installer | Format::Pkg | Format::Deb | Format::Rpm => {
                    let dir = paths.downloads.join(&plan.id);
                    let _ = fs::remove_dir_all(&dir);
                    fs::create_dir_all(&dir)?;
                    let dest = dir.join(sanitize_file_name(file_name));
                    move_path(&dl, &dest)?;
                    progress(Progress::Run(format!("Opening {}", format.label())));
                    open_installer(&dest, *format)?;
                    Receipt {
                        method: Method::Assisted { format: *format },
                        files: vec![dir],
                        ..base
                    }
                }
                _ => bail!("unsupported format"),
            }
        }
    };
    let mut receipt = receipt;
    let moved = crate::replace::refresh(&mut receipt, app);
    receipts::save(paths, &receipt)?;
    if moved {
        crate::replace::sync(paths)?;
    }
    Ok(receipt)
}

/// What uninstalling did, for the user.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Removal {
    pub removed: Vec<PathBuf>,
    /// Paths in the receipt that Rustyard refused to touch.
    pub kept: Vec<PathBuf>,
    pub message: Option<String>,
}

pub fn uninstall(r: &Receipt, paths: &Paths, interactive: bool) -> Result<Removal> {
    let mut out = Removal::default();
    match &r.method {
        Method::Package { manager, package } => {
            manager.command(false, package)?.run(interactive)?;
        }
        Method::Assisted { format } => {
            if cfg!(windows) && matches!(format, Format::Msi | Format::Installer) {
                // Only opens the page; removing it there is up to the user.
                let _ = Command::new("explorer").arg("ms-settings:appsfeatures").spawn();
            }
            out.message = Some(format!(
                "{} was installed by the system installer ({}). Remove it from {}.",
                r.name,
                format.label(),
                match format {
                    Format::Msi | Format::Installer => "the list of installed apps, which Rustyard opened",
                    Format::Pkg => "the location the installer chose",
                    _ => "your distribution's software manager",
                }
            ));
        }
        Method::Managed { .. } => {}
    }
    let (own, kept) = own_files(r, paths);
    out.kept = kept;
    for p in &own {
        clear_left_behind(p.parent(), &aside_prefix(p), 1);
        if fs::symlink_metadata(p).is_ok() {
            remove_path(p)
                .map_err(|e| Error::new(format!("could not remove {} (is it running?): {e}", p.display())))?;
            out.removed.push(p.clone());
        }
    }
    if cfg!(windows) {
        // Only succeeds when the last shortcut in it is gone.
        let _ = fs::remove_dir(&paths.desktop_entries);
    }
    receipts::delete(paths, &r.id)?;
    if !r.replaces.is_empty() {
        crate::replace::sync(paths)?;
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub id: String,
    pub name: String,
    pub installed: String,
    pub latest: String,
}

/// Whether a plan may run without the user approving it: an update the user
/// turned auto-update on for. Only verified, portable downloads that need no
/// administrator rights and open no installer qualify; anything else waits
/// for the user.
pub fn unattended(plan: &Plan) -> bool {
    !plan.elevated
        && plan.verification.is_verified()
        && matches!(
            plan.action,
            Action::Download {
                format: Format::Zip | Format::TarGz | Format::TarXz | Format::Binary | Format::AppImage,
                ..
            }
        )
}

/// Updates known from the (synced) index; costs no network requests.
/// Package-manager installs are updated by their package manager.
pub fn updates(index: &Index, installed: &[Receipt]) -> Vec<Update> {
    installed
        .iter()
        .filter(|r| !matches!(r.method, Method::Package { .. }))
        .filter_map(|r| {
            let latest = index.app(&r.id)?.meta.latest_version.clone()?;
            version::is_newer(&latest, &r.version).then(|| Update {
                id: r.id.clone(),
                name: r.name.clone(),
                installed: r.version.clone(),
                latest,
            })
        })
        .collect()
}

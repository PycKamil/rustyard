//! Deciding how to install an application on this machine.

use super::*;

/// What Rustyard knows about the machine it runs on.
#[derive(Debug, Clone)]
pub struct Host {
    pub platform: Platform,
    pub managers: Vec<Manager>,
    pub dpkg: bool,
    pub rpm: bool,
}

impl Host {
    pub fn detect() -> Option<Host> {
        let platform = Platform::current()?;
        let linux = platform.os == Os::Linux;
        let dpkg = linux && which("dpkg").is_some();
        Some(Host {
            platform,
            managers: Manager::detect(platform.os),
            dpkg,
            rpm: linux && !dpkg && which("rpm").is_some(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub id: String,
    pub name: String,
    pub version: String,
    pub action: Action,
    /// The verification the plan expects to achieve.
    pub verification: Verification,
    /// Things the user should know before approving.
    pub notes: Vec<String>,
    /// The OS will ask for an administrator password.
    pub elevated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Download {
        url: String,
        file_name: String,
        size: u64,
        format: Format,
        check: Check,
    },
    Package {
        manager: Manager,
        package: String,
    },
}

/// Ways to verify a download, strongest first.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Check {
    pub pinned: Option<String>,
    /// URL of a publisher checksum file, and whether it covers a single file.
    pub checksum_file: Option<(String, bool)>,
    /// GitHub's `sha256:<hex>` asset digest.
    pub digest: Option<String>,
}

impl Plan {
    /// One line for confirmation dialogs.
    pub fn summary(&self) -> String {
        match &self.action {
            Action::Download {
                format,
                file_name,
                size,
                url,
                ..
            } => {
                let host = url.split('/').nth(2).unwrap_or(url);
                let mb = if *size > 0 {
                    format!(" ({:.1} MB)", *size as f64 / 1_048_576.0)
                } else {
                    String::new()
                };
                if format.is_managed() {
                    format!("Download {file_name}{mb} from {host} and install it for your user account.")
                } else {
                    format!("Download {file_name}{mb} from {host} and open it in the system installer.")
                }
            }
            Action::Package { manager, package } => format!("Install `{package}` with {}.", manager.label()),
        }
    }

    pub fn method_label(&self) -> String {
        match &self.action {
            Action::Download { format, .. } => format.label().to_string(),
            Action::Package { manager, .. } => manager.label().to_string(),
        }
    }

    /// Rustyard completes the installation by itself.
    pub fn is_automatic(&self) -> bool {
        match &self.action {
            Action::Download { format, .. } => format.is_managed(),
            Action::Package { .. } => true,
        }
    }
}

/// Assets and version of the latest release: from the index, or (only if
/// the index has none) from one GitHub API call.
pub(super) fn release_data(app: &App) -> Result<(String, Vec<Asset>)> {
    if let (Some(v), false) = (&app.meta.latest_version, app.meta.assets.is_empty()) {
        return Ok((v.clone(), app.meta.assets.clone()));
    }
    let (owner, repo) = app
        .manifest
        .github()
        .ok_or_else(|| Error::new("not a GitHub repository"))?;
    match github::latest_release(owner, repo)? {
        Some(r) => Ok((r.tag_name.clone(), r.assets())),
        None => Ok((String::new(), Vec::new())),
    }
}

pub(crate) fn download_action(
    assets: &[Asset],
    asset: &Asset,
    format: Format,
    notes: &mut Vec<String>,
) -> (Action, Verification) {
    let mut check = Check::default();
    if let Some(c) = assets::checksum_candidates(assets, &asset.name).first() {
        let single = c.name.to_lowercase().starts_with(&asset.name.to_lowercase());
        check.checksum_file = Some((c.url.clone(), single));
    }
    check.digest = asset.digest.clone().filter(|d| d.starts_with("sha256:"));
    if let Some(sig) = assets::signature_for(assets, &asset.name) {
        notes.push(format!(
            "The project also publishes a signature ({}); Rustyard verifies checksums, not signatures.",
            sig.name
        ));
    }
    let verification = if check.checksum_file.is_some() {
        Verification::PublisherChecksum
    } else if check.digest.is_some() {
        Verification::GithubDigest
    } else {
        Verification::Unverified
    };
    let action = Action::Download {
        url: asset.url.clone(),
        file_name: asset.name.clone(),
        size: asset.size,
        format,
        check,
    };
    (action, verification)
}

pub(super) fn finish(
    app: &App,
    version: String,
    action: Action,
    verification: Verification,
    mut notes: Vec<String>,
) -> Plan {
    let elevated = match &action {
        Action::Package { manager, .. } => manager.needs_pkexec(),
        Action::Download { format, .. } => matches!(format, Format::Pkg | Format::Deb | Format::Rpm),
    };
    if let Action::Download { format, .. } = &action
        && !format.is_managed()
    {
        notes.push(format!(
            "This is a {}. Rustyard verifies and opens it; you finish the installation in the installer, \
                 and uninstall it from your system settings.",
            format.label()
        ));
    }
    if let Action::Package {
        manager: Manager::Cargo,
        ..
    } = &action
    {
        notes.push("No prebuilt download fits this computer, so Cargo will compile it from source. This can take several minutes.".into());
    }
    Plan {
        id: app.manifest.id.clone(),
        name: app.manifest.name.clone(),
        version,
        action,
        verification,
        notes,
        elevated,
    }
}

pub(super) fn package_plan(app: &App, host: &Host, version: &str) -> Option<Plan> {
    for &m in Manager::preference(host.platform.os) {
        if !host.managers.contains(&m) {
            continue;
        }
        let pkg = app.manifest.packages.get(m.key()).cloned().or_else(|| match m {
            Manager::Cargo | Manager::CargoBinstall => app.meta.crate_name.clone(),
            _ => None,
        });
        if let Some(package) = pkg {
            let action = Action::Package { manager: m, package };
            return Some(finish(
                app,
                version.to_string(),
                action,
                Verification::PackageManager,
                Vec::new(),
            ));
        }
    }
    None
}

/// Decide how to install `app` on this machine. May make one GitHub API
/// call if the index lacks release data; makes no changes.
pub fn plan(app: &App, host: &Host, config: &Config) -> Result<Plan> {
    if app.manifest.kind != Kind::Application {
        let crate_name = app.meta.crate_name.as_deref().unwrap_or(app.id());
        bail!(
            "{} is a {}, not an application. Add it to a Rust project with `cargo add {crate_name}`.",
            app.manifest.name,
            app.manifest.kind.label().to_lowercase()
        );
    }
    let os = host.platform.os;
    let mut notes = Vec::new();

    if let Some(ov) = app.manifest.install.get(&os) {
        match ov.source().map_err(Error::new)? {
            Source::Package(m) => {
                if !host.managers.contains(&m) {
                    bail!(
                        "On {} {} is installed with {}, which is not available on this computer.",
                        os.label(),
                        app.manifest.name,
                        m.label()
                    );
                }
                let package = ov.package.clone().unwrap_or_default();
                let v = app.meta.latest_version.clone().unwrap_or_default();
                return Ok(finish(
                    app,
                    v,
                    Action::Package { manager: m, package },
                    Verification::PackageManager,
                    notes,
                ));
            }
            Source::Url(format) => {
                let url = ov.url.clone().unwrap_or_default();
                let check = Check {
                    pinned: ov.sha256.clone(),
                    ..Check::default()
                };
                let verification = if check.pinned.is_some() {
                    Verification::RegistryPin
                } else {
                    Verification::Unverified
                };
                let action = Action::Download {
                    file_name: url_file_name(&url).to_string(),
                    url,
                    size: 0,
                    format,
                    check,
                };
                let v = app.meta.latest_version.clone().unwrap_or_else(|| "latest".into());
                return Ok(finish(app, v, action, verification, notes));
            }
            Source::Release(format) => {
                let (version, assets) = release_data(app)?;
                let filter = Filter {
                    pattern: ov.asset_pattern.as_deref(),
                    arches: &ov.arches,
                    format,
                    allow_deb: host.dpkg,
                    allow_rpm: host.rpm,
                };
                return match assets::resolve(&assets, host.platform, filter) {
                    Resolution::Selected {
                        asset,
                        format,
                        emulated,
                    } => {
                        if emulated {
                            notes.push(format!(
                                "No native {} build is published; this one runs under emulation.",
                                host.platform
                            ));
                        }
                        let (action, verification) = download_action(&assets, asset, format, &mut notes);
                        Ok(finish(app, version, action, verification, notes))
                    }
                    Resolution::Ambiguous(c) => bail!(
                        "The registry entry for {} matches {} files for {}; it needs a more specific asset_pattern.",
                        app.manifest.name,
                        c.len(),
                        host.platform
                    ),
                    Resolution::NoMatch(why) => bail!("{} cannot be installed here: {why}.", app.manifest.name),
                };
            }
        }
    }

    let (version, assets) = release_data(app)?;
    let filter = Filter {
        allow_deb: host.dpkg,
        allow_rpm: host.rpm,
        ..Filter::default()
    };
    let failure = match assets::resolve(&assets, host.platform, filter) {
        Resolution::Selected {
            asset,
            format,
            emulated,
        } => {
            if emulated {
                notes.push(format!(
                    "No native {} build is published; this one runs under emulation.",
                    host.platform
                ));
            }
            let (action, verification) = download_action(&assets, asset, format, &mut notes);
            return Ok(finish(app, version, action, verification, notes));
        }
        Resolution::Ambiguous(c) => format!(
            "its latest release has {} files that could fit {} and Rustyard will not guess between them",
            c.len(),
            host.platform
        ),
        Resolution::NoMatch(why) => why,
    };
    if config.use_package_managers
        && let Some(p) = package_plan(app, host, &version)
    {
        return Ok(p);
    }
    bail!("{} cannot be installed automatically: {failure}.", app.manifest.name)
}

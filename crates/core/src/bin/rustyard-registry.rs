//! Registry maintenance tool, run by GitHub Actions (and by maintainers).
//!
//!   rustyard-registry validate <registry-dir>
//!       Offline checks: every manifest parses and validates, ids match file
//!       names, no duplicate applications, incumbents are well-formed.
//!
//!   rustyard-registry build <registry-dir> <out.json>
//!       Everything `validate` does, plus for each application: confirm the
//!       repository exists and is mainly Rust, fetch its metadata and latest
//!       release, check that release-asset matching is unambiguous on every
//!       target platform, and write the compact index clients download.
//!
//! Set GITHUB_TOKEN to avoid the anonymous API rate limit.

use rustyard_core::assets::{self, Filter, Resolution};
use rustyard_core::manifest::{Manifest, Source};
use rustyard_core::pkgmgr::Manager;
use rustyard_core::platform::{Os, Platform};
use rustyard_core::registry::{App, Incumbent, Index, Meta, SCHEMA, normalize};
use rustyard_core::{github, self_update, version};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;

/// Rust must be the repository's largest language and at least this share.
const MIN_RUST_PERCENT: u8 = 30;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["validate", dir] => validate(Path::new(dir)).map(|(apps, inc)| {
            println!("{} manifests and {} incumbents are valid.", apps.len(), inc.len());
        }),
        ["build", dir, out] => build(Path::new(dir), Path::new(out)),
        _ => Err(vec![
            "usage: rustyard-registry validate <dir> | build <dir> <out.json>".into(),
        ]),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(errors) => {
            for e in &errors {
                eprintln!("error: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IncumbentsFile {
    incumbent: Vec<Incumbent>,
}

fn validate(dir: &Path) -> Result<(Vec<Manifest>, Vec<Incumbent>), Vec<String>> {
    let mut errors = Vec::new();
    let mut manifests = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir.join("apps"))
        .map_err(|e| vec![format!("{}: {e}", dir.join("apps").display())])?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    for path in files {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                errors.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        match Manifest::parse(&text, &stem) {
            Ok(m) if m.id != stem => errors.push(format!("apps/{stem}.toml: id `{}` must match the file name", m.id)),
            Ok(m) if m.id == self_update::ID => {
                errors.push(format!("apps/{stem}.toml: `{stem}` means Rustyard itself"))
            }
            Ok(m) => manifests.push(m),
            Err(e) => errors.push(format!("apps/{stem}.toml: {e}")),
        }
    }

    // Duplicates: same repository, or names that normalise the same.
    let mut repos: BTreeMap<String, &str> = BTreeMap::new();
    let mut names: BTreeMap<String, &str> = BTreeMap::new();
    for m in &manifests {
        let repo = m
            .repository
            .trim_end_matches('/')
            .trim_end_matches(".git")
            .to_lowercase();
        if let Some(other) = repos.insert(repo, &m.id) {
            errors.push(format!("`{}` and `{other}` list the same repository", m.id));
        }
        if let Some(other) = names.insert(normalize(&m.name), &m.id) {
            errors.push(format!("`{}` and `{other}` have the same name", m.id));
        }
    }

    let incumbents = match std::fs::read_to_string(dir.join("incumbents.toml")) {
        Ok(t) => match toml::from_str::<IncumbentsFile>(&t) {
            Ok(f) => f.incumbent,
            Err(e) => {
                errors.push(format!("incumbents.toml: {e}"));
                Vec::new()
            }
        },
        Err(e) => {
            errors.push(format!("incumbents.toml: {e}"));
            Vec::new()
        }
    };
    let mut seen = BTreeMap::new();
    for inc in &incumbents {
        if !rustyard_core::manifest::is_valid_id(&inc.id) {
            errors.push(format!("incumbents.toml: invalid id `{}`", inc.id));
        }
        if seen.insert(inc.id.clone(), ()).is_some() {
            errors.push(format!("incumbents.toml: duplicate id `{}`", inc.id));
        }
        for c in &inc.commands {
            if !rustyard_core::manifest::is_valid_binary(c) {
                errors.push(format!("incumbents.toml: invalid command `{c}`"));
            }
        }
        for a in &inc.apps {
            if rustyard_core::registry::normalize(a).is_empty() {
                errors.push(format!("incumbents.toml: empty app name in `{}`", inc.id));
            }
        }
    }
    for m in &manifests {
        for alt in &m.alternatives_to {
            if !incumbents.iter().any(|i| i.matches(alt.name())) {
                eprintln!(
                    "note: {}: `{}` is not in incumbents.toml (searchable, but not detected by Oxidize)",
                    m.id,
                    alt.name()
                );
            }
        }
    }
    if errors.is_empty() {
        Ok((manifests, incumbents))
    } else {
        Err(errors)
    }
}

/// Fetch everything the index needs for one application.
fn enrich(m: Manifest) -> Result<(App, Vec<String>), String> {
    let (owner, repo) = m.github().ok_or("not a GitHub repository")?;
    let at = |e: rustyard_core::Error| format!("{}: {e}", m.id);
    let info = github::repo(owner, repo)
        .map_err(at)?
        .ok_or_else(|| format!("{}: repository not found", m.id))?;
    let mut report = Vec::new();
    if info.archived {
        report.push("repository is archived".to_string());
    }

    let langs = github::languages(owner, repo).map_err(at)?;
    let total: u64 = langs.values().sum();
    let rust = langs.get("Rust").copied().unwrap_or(0);
    let largest = langs.iter().max_by_key(|(_, b)| **b).map(|(l, _)| l.as_str());
    let rust_percent = (rust * 100).checked_div(total).unwrap_or(0) as u8;
    if largest != Some("Rust") || rust_percent < MIN_RUST_PERCENT {
        return Err(format!(
            "{}: not mainly Rust (Rust is {rust_percent}% of the code; largest language {largest:?})",
            m.id
        ));
    }

    let crate_name = match m.packages.get("cargo") {
        Some(c) => Some(c.clone()),
        None => github::raw_file(owner, repo, &info.default_branch, "Cargo.toml")
            .ok()
            .flatten()
            .and_then(|t| toml::from_str::<toml::Value>(&t).ok())
            .and_then(|v| {
                let pkg = v.get("package")?;
                let publish = pkg.get("publish").and_then(|p| p.as_bool()).unwrap_or(true);
                publish.then(|| pkg.get("name")?.as_str().map(str::to_string)).flatten()
            }),
    };

    let release = github::latest_release(owner, repo).map_err(at)?;
    let all_assets = release.as_ref().map(|r| r.assets()).unwrap_or_default();

    // Keep installable assets and the checksum/signature files that cover them.
    let mut assets_kept: Vec<_> = all_assets
        .iter()
        .filter(|a| {
            let t = assets::classify(&a.name);
            !t.excluded && t.os.is_some()
        })
        .cloned()
        .collect();
    let mut extra = Vec::new();
    for a in &assets_kept {
        for c in assets::checksum_candidates(&all_assets, &a.name) {
            extra.push(c.clone());
        }
        if let Some(s) = assets::signature_for(&all_assets, &a.name) {
            extra.push(s.clone());
        }
    }
    for e in extra {
        if !assets_kept.contains(&e) {
            assets_kept.push(e);
        }
    }
    // Explicit patterns may select assets that automatic matching excluded.
    for o in m.install.values() {
        if let Some(p) = &o.asset_pattern {
            for a in &all_assets {
                if rustyard_core::wildcard::matches(p, &a.name) && !assets_kept.contains(a) {
                    assets_kept.push(a.clone());
                }
            }
        }
    }

    let mut platforms = Vec::new();
    for os in Os::ALL {
        let mut ok = false;
        for target in Platform::TARGETS.iter().filter(|p| p.os == os) {
            let line = match m.install.get(&os).map(|o| (o, o.source())) {
                Some((_, Ok(Source::Package(mgr)))) => {
                    ok = true;
                    format!("{target}: {}", mgr.label())
                }
                Some((_, Ok(Source::Url(_)))) => {
                    ok = true;
                    format!("{target}: fixed URL")
                }
                other => {
                    let filter = match other {
                        Some((o, Ok(Source::Release(format)))) => Filter {
                            pattern: o.asset_pattern.as_deref(),
                            arches: &o.arches,
                            format,
                            allow_deb: true,
                            allow_rpm: false,
                        },
                        _ => Filter::default(),
                    };
                    match assets::resolve(&assets_kept, *target, filter) {
                        Resolution::Selected { asset, emulated, .. } => {
                            ok = true;
                            format!("{target}: {}{}", asset.name, if emulated { " (emulated)" } else { "" })
                        }
                        Resolution::Ambiguous(c) => {
                            return Err(format!(
                                "{}: ambiguous on {target}: {} — add an asset_pattern under [install.{}]",
                                m.id,
                                c.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", "),
                                os.key()
                            ));
                        }
                        Resolution::NoMatch(_) => format!("{target}: no release asset"),
                    }
                }
            };
            report.push(line);
        }
        let via_package = m
            .packages
            .keys()
            .filter_map(|k| Manager::from_key(k))
            .any(|mgr| mgr.available_on(os) && !matches!(mgr, Manager::Cargo | Manager::CargoBinstall));
        if ok || via_package {
            platforms.push(os);
        }
    }

    let app = App {
        meta: Meta {
            description: info.description.unwrap_or_default(),
            stars: info.stargazers_count,
            license: info.license.and_then(|l| l.spdx_id).filter(|s| s != "NOASSERTION"),
            homepage: info.homepage.filter(|h| h.starts_with("https://")),
            archived: info.archived,
            pushed_at: info.pushed_at,
            rust_percent,
            crate_name,
            latest_version: release.as_ref().map(|r| r.tag_name.clone()),
            released_at: release.and_then(|r| r.published_at),
            assets: assets_kept,
            platforms,
            icon: m.icon.clone().or_else(|| {
                (info.owner.kind == "Organization")
                    .then(|| format!("https://avatars.githubusercontent.com/u/{}?s=128&v=4", info.owner.id))
            }),
        },
        manifest: m,
    };
    Ok((app, report))
}

fn build(dir: &Path, out: &Path) -> Result<(), Vec<String>> {
    let (manifests, incumbents) = validate(dir)?;
    // A few requests per application, eight applications at a time.
    let mut results: Vec<Result<(App, Vec<String>), String>> = Vec::new();
    for chunk in manifests.chunks(8) {
        let batch: Vec<_> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk.iter().cloned().map(|m| s.spawn(move || enrich(m))).collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_else(|_| Err("worker panicked".into())))
                .collect()
        });
        results.extend(batch);
    }
    let mut apps = Vec::new();
    let mut errors = Vec::new();
    for r in results {
        match r {
            Ok((app, report)) => {
                println!(
                    "{} {} ({}★, {}% Rust)",
                    app.manifest.id,
                    app.meta
                        .latest_version
                        .as_deref()
                        .map(version::display)
                        .unwrap_or("no release"),
                    app.meta.stars,
                    app.meta.rust_percent
                );
                for line in report {
                    println!("    {line}");
                }
                if app.meta.platforms.is_empty() && app.manifest.kind == rustyard_core::manifest::Kind::Application {
                    errors.push(format!("{}: no installation method on any platform", app.manifest.id));
                }
                apps.push(app);
            }
            Err(e) => errors.push(e),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let rustyard = github::latest_release(self_update::OWNER, self_update::REPO)
        .map_err(|e| vec![format!("Rustyard's own release: {e}")])?
        .map(|r| self_update::Release {
            version: r.tag_name.clone(),
            assets: r.assets(),
        });
    apps.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
    let index = Index {
        schema: SCHEMA,
        generated_at: now_rfc3339(),
        apps,
        incumbents,
        rustyard,
    };
    index.validate().map_err(|e| vec![e.to_string()])?;
    let json = serde_json::to_string(&index).map_err(|e| vec![e.to_string()])?;
    std::fs::write(out, json + "\n").map_err(|e| vec![format!("{}: {e}", out.display())])?;
    println!("wrote {} applications to {}", index.apps.len(), out.display());
    Ok(())
}

fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

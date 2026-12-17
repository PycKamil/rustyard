//! The compact registry index: every manifest plus the repository and
//! release data CI gathered for it. Clients download this one file (with
//! `If-None-Match`, so an unchanged index costs one empty response) instead
//! of calling the GitHub API per application. A snapshot is compiled into
//! the binary, so Rustyard is browsable on first start without a network.

use crate::assets::Asset;
use crate::manifest::{Manifest, Relation};
use crate::paths::Paths;
use crate::platform::Os;
use crate::{Error, Result, bail, net, receipts, self_update};
use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;

/// Published by the registry workflow as a release asset of the registry repository.
pub const DEFAULT_URL: &str = "https://github.com/rustyardorg/rustyard/releases/download/registry/index.json";

/// Snapshot of `registry/index.json` at build time.
pub const BUNDLED: &str = include_str!("../../../registry/index.json");

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub schema: u32,
    /// RFC 3339 UTC timestamp. Used to refuse rollbacks to older indexes.
    pub generated_at: String,
    pub apps: Vec<App>,
    #[serde(default)]
    pub incumbents: Vec<Incumbent>,
    /// Rustyard's own newest release, so it can update itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rustyard: Option<self_update::Release>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub manifest: Manifest,
    #[serde(default)]
    pub meta: Meta,
}

/// Data derived from GitHub by the registry builder.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub description: String,
    pub stars: u64,
    pub license: Option<String>,
    pub homepage: Option<String>,
    pub archived: bool,
    pub pushed_at: Option<String>,
    /// Share of the repository's code that is Rust, 0–100.
    pub rust_percent: u8,
    pub crate_name: Option<String>,
    pub latest_version: Option<String>,
    pub released_at: Option<String>,
    /// Installable assets of the latest release, plus checksum and signature files.
    pub assets: Vec<Asset>,
    /// Operating systems with a resolvable installation method.
    pub platforms: Vec<Os>,
    /// Logo: the manifest's `icon`, else the owning organisation's avatar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// Well-known existing software that Rust applications can replace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Incumbent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Executable names that reveal it is installed.
    #[serde(default)]
    pub commands: Vec<String>,
    /// Names it has in the Start menu, /Applications or a Linux app menu.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub apps: Vec<String>,
    /// Limit detection to these systems (a `find.exe` on Windows is not GNU find).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub os: Vec<Os>,
}

impl App {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn description(&self) -> &str {
        self.manifest.description.as_deref().unwrap_or(&self.meta.description)
    }
    pub fn supports(&self, os: Os) -> bool {
        self.meta.platforms.contains(&os)
    }
}

/// Lowercase alphanumerics only: "VS Code" and "vscode" compare equal.
pub fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Incumbent {
    pub fn matches(&self, name: &str) -> bool {
        let n = normalize(name);
        !n.is_empty()
            && (normalize(&self.id) == n
                || normalize(&self.name) == n
                || self.aliases.iter().any(|a| normalize(a) == n))
    }
}

impl Index {
    pub fn parse(bytes: &[u8]) -> Result<Index> {
        let index: Index = serde_json::from_slice(bytes)?;
        index.validate()?;
        Ok(index)
    }

    /// Client-side checks on a downloaded index: supported schema, and
    /// every manifest passes the same validation CI applies.
    pub fn validate(&self) -> Result<()> {
        if self.schema != SCHEMA {
            bail!(
                "registry schema {} is not supported by this version of Rustyard; please update",
                self.schema
            );
        }
        for app in &self.apps {
            let problems = app.manifest.validate();
            if !problems.is_empty() {
                bail!(
                    "registry entry `{}` is invalid: {}",
                    app.manifest.id,
                    problems.join("; ")
                );
            }
            for a in &app.meta.assets {
                if !a.url.starts_with("https://") {
                    bail!("registry entry `{}` has a non-HTTPS asset URL", app.manifest.id);
                }
            }
        }
        Ok(())
    }

    pub fn app(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|a| a.manifest.id == id)
    }

    pub fn incumbent(&self, name: &str) -> Option<&Incumbent> {
        self.incumbents.iter().find(|i| i.matches(name))
    }

    /// Display name of what an `alternatives_to` entry refers to.
    pub fn incumbent_name<'a>(&'a self, alt: &'a str) -> &'a str {
        self.incumbent(alt).map(|i| i.name.as_str()).unwrap_or(alt)
    }

    /// Rust applications that replace the given incumbent.
    pub fn alternatives_for(&self, inc: &Incumbent) -> Vec<(&App, Relation, Option<&str>)> {
        let mut out: Vec<_> = self
            .apps
            .iter()
            .filter_map(|app| {
                app.manifest
                    .alternatives_to
                    .iter()
                    .find(|alt| inc.matches(alt.name()))
                    .map(|alt| (app, alt.relation(), alt.notes()))
            })
            .collect();
        out.sort_by(|a, b| a.1.cmp(&b.1).then(b.0.meta.stars.cmp(&a.0.meta.stars)));
        out
    }
}

/// Load the newest index available locally: the cached download, or the
/// snapshot compiled into the binary.
pub fn load(paths: &Paths) -> Index {
    let bundled = Index::parse(BUNDLED.as_bytes()).expect("bundled registry index is valid");
    match std::fs::read(cache_file(paths))
        .ok()
        .and_then(|b| Index::parse(&b).ok())
    {
        Some(cached) if cached.generated_at >= bundled.generated_at => cached,
        _ => bundled,
    }
}

fn cache_file(paths: &Paths) -> std::path::PathBuf {
    paths.cache.join("index.json")
}

fn etag_file(paths: &Paths) -> std::path::PathBuf {
    paths.cache.join("index.etag")
}

pub enum SyncOutcome {
    Unchanged,
    Updated(Index),
}

/// Download the index if it changed. Refuses indexes that fail validation
/// or that are older than the one already in use (rollback protection).
pub fn sync(paths: &Paths, url: &str, current: &Index) -> Result<SyncOutcome> {
    let etag = std::fs::read_to_string(etag_file(paths)).ok();
    let have_cache = cache_file(paths).exists();
    match net::get_if_changed(url, etag.as_deref().filter(|_| have_cache))? {
        net::Fetched::NotModified => Ok(SyncOutcome::Unchanged),
        net::Fetched::Body { bytes, etag } => {
            let index = Index::parse(&bytes).map_err(|e| Error::new(format!("registry rejected: {e}")))?;
            if index.generated_at < current.generated_at {
                bail!("registry rejected: it is older than the registry already in use");
            }
            receipts::write_atomic(&cache_file(paths), &bytes)?;
            if let Some(tag) = etag {
                receipts::write_atomic(&etag_file(paths), tag.as_bytes())?;
            }
            if index.generated_at == current.generated_at && index == *current {
                return Ok(SyncOutcome::Unchanged);
            }
            Ok(SyncOutcome::Updated(index))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_index_is_valid() {
        let index = Index::parse(BUNDLED.as_bytes()).unwrap();
        assert!(!index.apps.is_empty());
        let mut ids: Vec<_> = index.apps.iter().map(|a| a.id()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), index.apps.len(), "duplicate ids");
    }

    #[test]
    fn normalize_names() {
        assert_eq!(normalize("VS Code"), "vscode");
        assert_eq!(normalize("Visual-Studio Code"), "visualstudiocode");
    }

    #[test]
    fn rejects_bad_schema() {
        let bad = r#"{"schema": 99, "generated_at": "2030-01-01T00:00:00Z", "apps": []}"#;
        assert!(Index::parse(bad.as_bytes()).is_err());
    }
}

//! User settings, stored as a small TOML file.

use crate::paths::Paths;
use crate::{Result, registry};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeChoice {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: ThemeChoice,
    /// Where the compact registry index is downloaded from.
    pub registry_url: String,
    /// Allow installing through package managers already on this machine
    /// (Homebrew, WinGet, Scoop, Flatpak, Cargo, ...) when no direct
    /// download fits. Rustyard never installs a package manager itself.
    pub use_package_managers: bool,
    /// Applications (by id) updated without asking, when the update is a
    /// verified portable download that needs no administrator rights.
    /// Off for every application unless the user turns it on.
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub auto_update: BTreeSet<String>,
    /// The user has answered whether Rustyard should be in the Start menu.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub start_menu_answered: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: ThemeChoice::System,
            registry_url: registry::DEFAULT_URL.to_string(),
            use_package_managers: true,
            auto_update: BTreeSet::new(),
            start_menu_answered: false,
        }
    }
}

impl Config {
    pub fn load(paths: &Paths) -> Config {
        std::fs::read_to_string(&paths.config_file)
            .ok()
            .and_then(|t| toml::from_str(&t).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, paths: &Paths) -> Result<()> {
        crate::receipts::write_atomic(&paths.config_file, toml::to_string_pretty(self)?.as_bytes())
    }
}

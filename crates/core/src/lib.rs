//! Rustyard core: registry, search, release-asset resolution and the
//! installation engine. The GUI and CLI are thin layers over this crate.

pub mod archive;
pub mod assets;
pub mod config;
pub mod github;
pub mod install;
pub mod manifest;
pub mod net;
pub mod oxidize;
pub mod pathenv;
pub mod paths;
pub mod pkgmgr;
pub mod platform;
pub mod receipts;
pub mod registry;
pub mod replace;
pub mod search;
pub mod self_update;
pub mod start_menu;
pub mod version;
pub mod wildcard;

use std::fmt;

/// One error type for the whole crate: a human-readable message.
/// Rustyard reports errors to people, not to other programs, so a
/// message is all callers need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl Error {
    pub fn new(msg: impl Into<String>) -> Self {
        Error(msg.into())
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        Error(format!("network error: {e}"))
    }
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error(format!("invalid JSON: {e}"))
    }
}

impl From<toml::de::Error> for Error {
    fn from(e: toml::de::Error) -> Self {
        Error(format!("invalid TOML: {e}"))
    }
}

impl From<toml::ser::Error> for Error {
    fn from(e: toml::ser::Error) -> Self {
        Error(format!("could not write TOML: {e}"))
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Shorthand for `Err(Error::new(format!(...)))`.
#[macro_export]
macro_rules! bail {
    ($($arg:tt)*) => { return Err($crate::Error::new(format!($($arg)*))) };
}

//! "Oxidize your stack": find well-known software on this machine and
//! suggest Rust alternatives. Detection looks for executables on PATH and for
//! applications in the system's app menu; nothing leaves the machine and
//! nothing is ever uninstalled.

use crate::manifest::Relation;
use crate::pkgmgr::which;
use crate::registry::{App, Incumbent, Index, normalize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Finding<'a> {
    pub incumbent: &'a Incumbent,
    pub found_at: PathBuf,
    /// The commands it was found under, such as `pip` and `pip3`. Empty for
    /// an application that was only found in the app menu.
    pub commands: Vec<String>,
    pub alternatives: Vec<(&'a App, Relation, Option<&'a str>)>,
}

pub fn scan(index: &Index) -> Vec<Finding<'_>> {
    let os = crate::platform::Os::current();
    let menu = installed_apps();
    scan_with(
        index,
        |c| which(c).or_else(|| built_in(c)),
        |a| menu.get(&normalize(a)).cloned(),
    )
    .into_iter()
    .filter(|f| f.incumbent.os.is_empty() || os.is_some_and(|o| f.incumbent.os.contains(&o)))
    .collect()
}

/// Names PowerShell itself answers to, without a program on PATH.
fn built_in(command: &str) -> Option<PathBuf> {
    (cfg!(windows) && ["ls", "cat", "diff", "man"].contains(&command))
        .then(|| which("powershell"))
        .flatten()
}

/// Applications in the Start menu, in /Applications or with a `.desktop`
/// file, by normalized name. Only names are read; nothing is opened or run.
fn installed_apps() -> HashMap<String, PathBuf> {
    let home = dirs::home_dir().unwrap_or_default();
    let (dirs, ext): (Vec<PathBuf>, &str) = if cfg!(windows) {
        let menu = r"Microsoft\Windows\Start Menu\Programs";
        let all_users = std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join(menu));
        let own = dirs::config_dir().map(|d| d.join(menu));
        (all_users.into_iter().chain(own).collect(), "lnk")
    } else if cfg!(target_os = "macos") {
        (vec!["/Applications".into(), home.join("Applications")], "app")
    } else {
        let dirs = vec![
            "/usr/share/applications".into(),
            "/usr/local/share/applications".into(),
            home.join(".local/share/applications"),
            "/var/lib/flatpak/exports/share/applications".into(),
            home.join(".local/share/flatpak/exports/share/applications"),
            "/var/lib/snapd/desktop/applications".into(),
        ];
        (dirs, "desktop")
    };
    let mut found = HashMap::new();
    for d in dirs {
        collect(&d, ext, 3, &mut found);
    }
    found
}

/// Entries ending in `ext` in `dir` and, at most `depth` levels deep, its folders.
fn collect(dir: &Path, ext: &str, depth: u8, found: &mut HashMap<String, PathBuf>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if path.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) {
            let name = if ext == "desktop" {
                std::fs::read_to_string(&path).ok().and_then(|t| desktop_name(&t))
            } else {
                path.file_stem().map(|s| s.to_string_lossy().into_owned())
            };
            if let Some(name) = name {
                found.entry(normalize(&name)).or_insert(path);
            }
        } else if depth > 1 && e.file_type().is_ok_and(|t| t.is_dir()) {
            collect(&path, ext, depth - 1, found);
        }
    }
}

/// The untranslated name in a `.desktop` file, unless it is hidden from menus.
fn desktop_name(text: &str) -> Option<String> {
    let entry = || {
        text.lines()
            .map(str::trim)
            .skip_while(|l| *l != "[Desktop Entry]")
            .skip(1)
            .take_while(|l| !l.starts_with('['))
    };
    if entry().any(|l| l == "NoDisplay=true" || l == "Hidden=true") {
        return None;
    }
    entry().find_map(|l| l.strip_prefix("Name=").map(str::to_string))
}

/// `locate` maps a command name, and `menu` an application's name, to where
/// it is installed.
pub fn scan_with(
    index: &Index,
    locate: impl Fn(&str) -> Option<PathBuf>,
    menu: impl Fn(&str) -> Option<PathBuf>,
) -> Vec<Finding<'_>> {
    index
        .incumbents
        .iter()
        .filter_map(|inc| {
            let mut found_at = None;
            let mut commands = Vec::new();
            for c in &inc.commands {
                if let Some(p) = locate(c) {
                    found_at.get_or_insert(p);
                    commands.push(c.clone());
                }
            }
            let found_at = found_at.or_else(|| inc.apps.iter().find_map(|a| menu(a)))?;
            let alternatives = index.alternatives_for(inc);
            (!alternatives.is_empty()).then_some(Finding {
                incumbent: inc,
                found_at,
                commands,
                alternatives,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::BUNDLED;

    #[test]
    fn detects_from_fake_path() {
        let index = Index::parse(BUNDLED.as_bytes()).unwrap();
        let found = scan_with(
            &index,
            |c| (c == "grep" || c == "code").then(|| PathBuf::from(format!("/usr/bin/{c}"))),
            |_| None,
        );
        let ids: Vec<&str> = found.iter().map(|f| f.incumbent.id.as_str()).collect();
        assert!(ids.contains(&"grep") && ids.contains(&"vscode"), "{ids:?}");
        let grep = found.iter().find(|f| f.incumbent.id == "grep").unwrap();
        assert_eq!(grep.alternatives[0].0.id(), "ripgrep");
    }

    #[test]
    fn detects_apps_that_are_not_on_path() {
        let mut index = Index::parse(BUNDLED.as_bytes()).unwrap();
        let inc = index.incumbents.iter_mut().find(|i| i.id == "teamviewer").unwrap();
        inc.apps = vec!["TeamViewer".into()];
        let found = scan_with(
            &index,
            |_| None,
            |a| (a == "TeamViewer").then(|| PathBuf::from("/Applications/TeamViewer.app")),
        );
        assert_eq!(found.len(), 1);
        assert!(found[0].commands.is_empty());
        assert_eq!(found[0].alternatives[0].0.id(), "rustdesk");
    }

    #[test]
    fn reads_app_menus() {
        let dir = crate::archive::tests::temp_dir("app menu");
        std::fs::create_dir_all(dir.join("Vendor/Deep/Deeper")).unwrap();
        for f in [
            "Visual Studio Code.lnk",
            "Vendor/OneNote.LNK",
            "Vendor/Deep/Deeper/no.lnk",
            "x.txt",
        ] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        let mut found = HashMap::new();
        collect(&dir, "lnk", 3, &mut found);
        let mut names: Vec<_> = found.into_keys().collect();
        names.sort();
        assert_eq!(names, ["onenote", "visualstudiocode"]);
        std::fs::remove_dir_all(dir).ok();

        let entry = "[Desktop Entry]\nName[nb]=Kode\nName=Code\n[Desktop Action new]\nName=New Window\n";
        assert_eq!(desktop_name(entry).as_deref(), Some("Code"));
        assert_eq!(desktop_name("[Desktop Entry]\nName=X\nNoDisplay=true\n"), None);
    }
}

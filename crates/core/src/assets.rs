//! Release-asset classification and selection.
//!
//! Every asset name is classified into OS, architecture, libc and file
//! format using common naming conventions (Rust target triples, `amd64`,
//! `arm64`, `darwin`, `win64`, ...). Selection is deterministic: it either
//! picks exactly one best asset or reports why it cannot. It never guesses
//! an architecture or OS that the asset name does not state.

use crate::platform::{Arch, Os, Platform};
use crate::wildcard;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub size: u64,
    /// `sha256:<hex>` as reported by GitHub for release assets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    Zip,
    TarGz,
    TarXz,
    /// A bare executable.
    Binary,
    AppImage,
    Dmg,
    Pkg,
    Msi,
    /// A Windows `.exe` installer (setup program).
    Installer,
    Deb,
    Rpm,
}

impl Format {
    pub fn from_key(key: &str) -> Option<Format> {
        Some(match key {
            "zip" => Format::Zip,
            "tar.gz" | "tgz" | "tar-gz" => Format::TarGz,
            "tar.xz" | "txz" | "tar-xz" => Format::TarXz,
            "binary" => Format::Binary,
            "appimage" => Format::AppImage,
            "dmg" | "app" => Format::Dmg,
            "pkg" => Format::Pkg,
            "msi" => Format::Msi,
            "exe" | "installer" => Format::Installer,
            "deb" => Format::Deb,
            "rpm" => Format::Rpm,
            _ => return None,
        })
    }

    /// Format from a file name, or `None` for anything that is not an
    /// installable artifact (checksums, signatures, docs, unknown archives).
    pub fn detect(name: &str) -> Option<Format> {
        let n = name.to_lowercase();
        let ends = |s: &str| n.ends_with(s);
        if ends(".tar.gz") || ends(".tgz") {
            return Some(Format::TarGz);
        }
        if ends(".tar.xz") || ends(".txz") {
            return Some(Format::TarXz);
        }
        for (ext, f) in [
            (".zip", Format::Zip),
            (".appimage", Format::AppImage),
            (".dmg", Format::Dmg),
            (".pkg", Format::Pkg),
            (".msi", Format::Msi),
            (".deb", Format::Deb),
            (".rpm", Format::Rpm),
        ] {
            if ends(ext) {
                return Some(f);
            }
        }
        if ends(".exe") {
            let installer = tokens(&n).any(|t| matches!(t, "setup" | "installer" | "install"));
            return Some(if installer { Format::Installer } else { Format::Binary });
        }
        // No recognised extension: a bare binary if the part after the last
        // dot is clearly not an extension (`tool-1.2.3-x86_64-linux`).
        match n.rsplit_once('.') {
            None => Some(Format::Binary),
            Some((_, ext)) if ext.contains(['-', '_']) || ext.chars().all(|c| c.is_ascii_digit()) => {
                Some(Format::Binary)
            }
            Some(_) => None,
        }
    }

    pub fn os(self) -> Option<Os> {
        match self {
            Format::AppImage | Format::Deb | Format::Rpm => Some(Os::Linux),
            Format::Dmg | Format::Pkg => Some(Os::Macos),
            Format::Msi | Format::Installer => Some(Os::Windows),
            Format::Zip | Format::TarGz | Format::TarXz | Format::Binary => None,
        }
    }

    pub fn is_archive(self) -> bool {
        matches!(self, Format::Zip | Format::TarGz | Format::TarXz)
    }

    /// Rustyard can install, update and remove this format by itself.
    /// The rest are handed to the operating system's own installer.
    pub fn is_managed(self) -> bool {
        matches!(
            self,
            Format::Zip | Format::TarGz | Format::TarXz | Format::Binary | Format::AppImage | Format::Dmg
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Zip => "ZIP archive",
            Format::TarGz => "tar.gz archive",
            Format::TarXz => "tar.xz archive",
            Format::Binary => "standalone executable",
            Format::AppImage => "AppImage",
            Format::Dmg => "disk image (DMG)",
            Format::Pkg => "macOS installer package",
            Format::Msi => "Windows Installer (MSI)",
            Format::Installer => "Windows setup program",
            Format::Deb => "Debian package",
            Format::Rpm => "RPM package",
        }
    }

    /// Preference among compatible assets: portable, fully managed formats
    /// first, then OS installers, then distro packages.
    fn preference(self) -> i32 {
        match self {
            Format::TarGz | Format::Zip => 30,
            // The same build is often published twice; gzip is faster to unpack.
            Format::TarXz => 29,
            Format::Binary => 25,
            Format::AppImage => 22,
            Format::Dmg => 18,
            Format::Msi => 10,
            Format::Installer | Format::Pkg => 8,
            Format::Deb | Format::Rpm => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Libc {
    Gnu,
    Musl,
    Msvc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Traits {
    pub os: Option<Os>,
    pub arch: Option<Arch>,
    pub universal: bool,
    pub libc: Option<Libc>,
    pub format: Option<Format>,
    /// Source code, debug symbols, checksums, signatures, metadata.
    pub excluded: bool,
}

fn tokens(n: &str) -> impl Iterator<Item = &str> {
    n.split(|c: char| !c.is_ascii_alphanumeric()).filter(|t| !t.is_empty())
}

pub fn classify(name: &str) -> Traits {
    let n = name.to_lowercase();
    let toks: Vec<&str> = tokens(&n).collect();
    let has = |t: &str| toks.contains(&t);
    let format = Format::detect(&n);

    let excluded = format.is_none()
        || toks.iter().any(|t| {
            matches!(
                *t,
                "src"
                    | "source"
                    | "sources"
                    | "debug"
                    | "dbg"
                    | "debuginfo"
                    | "symbols"
                    | "dsym"
                    | "pdb"
                    | "checksums"
                    | "sha256sums"
                    | "sha512sums"
                    | "sbom"
                    | "provenance"
                    | "vendor"
            )
        });

    let os = if n.contains("windows")
        || ["win", "win32", "win64", "msvc", "mingw", "mingw32", "mingw64"]
            .iter()
            .any(|t| has(t))
    {
        Some(Os::Windows)
    } else if n.contains("darwin") || n.contains("macos") || n.contains("apple") || has("osx") || has("mac") {
        Some(Os::Macos)
    } else if n.contains("android") {
        // `aarch64-linux-android` names Linux, but needs Android's libc.
        None
    } else if n.contains("linux") {
        Some(Os::Linux)
    } else if format == Some(Format::Binary) && n.ends_with(".exe") {
        Some(Os::Windows)
    } else {
        format.and_then(Format::os)
    };

    let arch = if n.contains("x86_64")
        || n.contains("x86-64")
        || n.contains("amd64")
        || has("x64")
        || has("win64")
        || has("linux64")
        || has("intel")
    {
        Some(Arch::X86_64)
    } else if n.contains("aarch64") || n.contains("arm64") || has("armv8") || n.contains("apple-silicon") {
        Some(Arch::Aarch64)
    } else if n.contains("armv7") || n.contains("armv6") || n.contains("armhf") || n.contains("armel") || has("arm") {
        Some(Arch::Arm)
    } else if n.contains("i686")
        || n.contains("i586")
        || n.contains("i386")
        || has("x86")
        || has("386")
        || has("win32")
        || has("ia32")
        || has("linux32")
    {
        Some(Arch::X86)
    } else {
        None
    };

    let libc = if n.contains("musl") {
        Some(Libc::Musl)
    } else if n.contains("msvc") {
        Some(Libc::Msvc)
    } else if has("gnu") || n.contains("gnu") || n.contains("mingw") {
        Some(Libc::Gnu)
    } else {
        None
    };

    Traits {
        os,
        arch,
        universal: n.contains("universal"),
        libc,
        format,
        excluded,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution<'a> {
    Selected {
        asset: &'a Asset,
        format: Format,
        /// Runs through the OS's x86-64 emulation (Rosetta 2, Windows on ARM).
        emulated: bool,
    },
    /// Several assets fit equally well, or none states its architecture.
    /// A maintainer must add an `asset_pattern` to the manifest.
    Ambiguous(Vec<&'a Asset>),
    NoMatch(String),
}

/// Constraints a manifest can place on selection.
#[derive(Debug, Clone, Copy, Default)]
pub struct Filter<'a> {
    pub pattern: Option<&'a str>,
    pub format: Option<Format>,
    /// Architectures the maintainer states the pattern's assets are built
    /// for, when their names do not say. Empty: any architecture.
    pub arches: &'a [Arch],
    /// Allow `.deb` / `.rpm` (only when the host has dpkg / rpm).
    pub allow_deb: bool,
    pub allow_rpm: bool,
}

pub fn resolve<'a>(assets: &'a [Asset], platform: Platform, filter: Filter<'_>) -> Resolution<'a> {
    let arches = platform.runnable_arches();
    let mut scored: Vec<(i32, &Asset, Format, bool)> = Vec::new();
    let mut unstated: Vec<&Asset> = Vec::new();

    for asset in assets {
        if let Some(p) = filter.pattern
            && !wildcard::matches(p, &asset.name)
        {
            continue;
        }
        let t = classify(&asset.name);
        // A maintainer's pattern plus type settles the format (an `.exe`
        // that is really an installer, say).
        let format = match (filter.pattern, filter.format, t.format) {
            (Some(_), Some(f), _) => f,
            (_, _, Some(f)) => f,
            (_, _, None) => continue,
        };
        if t.excluded && filter.pattern.is_none() {
            continue;
        }
        if let Some(f) = filter.format {
            if f != format {
                continue;
            }
        } else if (format == Format::Deb && !filter.allow_deb) || (format == Format::Rpm && !filter.allow_rpm) {
            continue;
        }
        if format.os().is_some_and(|o| o != platform.os) {
            continue;
        }
        match t.os {
            Some(o) if o != platform.os => continue,
            // An explicit pattern is the maintainer stating compatibility.
            None if filter.pattern.is_none() => continue,
            _ => {}
        }

        let rank = |a: Arch| arches.iter().position(|&x| x == a);
        let arch_score = match t.arch {
            Some(a) => match rank(a) {
                Some(0) => Some((100, false)),
                Some(_) => Some((40, true)),
                None => continue,
            },
            None if t.universal && platform.os == Os::Macos => Some((100, false)),
            None if filter.pattern.is_some() && !filter.arches.is_empty() => {
                match filter.arches.iter().filter_map(|&a| rank(a)).min() {
                    Some(0) => Some((100, false)),
                    Some(_) => Some((40, true)),
                    None => continue,
                }
            }
            None if filter.pattern.is_some() => Some((100, false)),
            None => None,
        };
        let Some((arch_score, emulated)) = arch_score else {
            unstated.push(asset);
            continue;
        };
        let libc_score = match (platform.os, t.libc) {
            (Os::Linux, Some(Libc::Musl)) => 3,
            (Os::Linux, Some(Libc::Gnu)) => 2,
            (Os::Windows, Some(Libc::Msvc)) => 3,
            (Os::Windows, Some(Libc::Gnu)) => 1,
            _ => 2,
        };
        // Windows ships zip natively; prefer it over a same-build tarball.
        let native = i32::from(platform.os == Os::Windows && format == Format::Zip);
        scored.push((
            arch_score + format.preference() + native + libc_score,
            asset,
            format,
            emulated,
        ));
    }

    // Equal scores: the shortest name is the base variant (`deno` over
    // `denort`, `zellij` over `zellij-no-web`). Equal lengths stay ambiguous.
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(a.1.name.len().cmp(&b.1.name.len()))
            .then_with(|| a.1.name.cmp(&b.1.name))
    });
    match scored.as_slice() {
        [] if !unstated.is_empty() => Resolution::Ambiguous(unstated),
        [] => Resolution::NoMatch(format!("no release asset for {platform}")),
        [(s0, a0, ..), (s1, a1, ..), ..] if s0 == s1 && a0.name.len() == a1.name.len() => Resolution::Ambiguous(
            scored
                .iter()
                .filter(|c| c.0 == *s0 && c.1.name.len() == a0.name.len())
                .map(|c| c.1)
                .collect(),
        ),
        [(_, asset, format, emulated), ..] => Resolution::Selected {
            asset,
            format: *format,
            emulated: *emulated,
        },
    }
}

/// Publisher checksum files that may cover `asset_name`, most specific first.
pub fn checksum_candidates<'a>(assets: &'a [Asset], asset_name: &str) -> Vec<&'a Asset> {
    let lower = asset_name.to_lowercase();
    let mut exact: Vec<&Asset> = Vec::new();
    let mut sums: Vec<&Asset> = Vec::new();
    for a in assets {
        let n = a.name.to_lowercase();
        if n == format!("{lower}.sha256") || n == format!("{lower}.sha256sum") {
            exact.push(a);
        } else if (n.contains("sha256") || n.contains("checksums"))
            && !n.contains("sha512")
            && !n.ends_with(".sig")
            && !n.ends_with(".asc")
            && !n.ends_with(".minisig")
            && classify(&n).excluded
        {
            sums.push(a);
        }
    }
    exact.extend(sums);
    exact
}

/// Signature files published next to `asset_name` (reported, not verified).
pub fn signature_for<'a>(assets: &'a [Asset], asset_name: &str) -> Option<&'a Asset> {
    let lower = asset_name.to_lowercase();
    assets.iter().find(|a| {
        let n = a.name.to_lowercase();
        [".sig", ".asc", ".minisig", ".sigstore", ".sigstore.json", ".bundle"]
            .iter()
            .any(|ext| n == format!("{lower}{ext}"))
    })
}

/// Find the SHA-256 for `asset_name` in a checksum file's text. Accepts
/// `<hex>  <name>`, `<hex> *<name>`, `SHA256 (<name>) = <hex>` and a bare
/// `<hex>` (for single-file `.sha256` files).
pub fn parse_checksum(text: &str, asset_name: &str, single: bool) -> Option<String> {
    let is_hex = |s: &str| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit());
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("SHA256 (") {
            if let Some((name, hex)) = rest.split_once(") = ")
                && name == asset_name
                && is_hex(hex.trim())
            {
                return Some(hex.trim().to_lowercase());
            }
            continue;
        }
        let mut parts = line.split_whitespace();
        let (Some(first), second) = (parts.next(), parts.next()) else {
            continue;
        };
        if !is_hex(first) {
            continue;
        }
        match second {
            Some(name) => {
                let name = name.trim_start_matches('*');
                let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
                if base == asset_name {
                    return Some(first.to_lowercase());
                }
            }
            None if single => return Some(first.to_lowercase()),
            None => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assets(names: &[&str]) -> Vec<Asset> {
        names
            .iter()
            .map(|n| Asset {
                name: n.to_string(),
                url: format!("https://example.com/{n}"),
                size: 1,
                digest: None,
            })
            .collect()
    }

    fn pick(names: &[&str], os: Os, arch: Arch) -> Option<String> {
        let a = assets(names);
        match resolve(&a, Platform { os, arch }, Filter::default()) {
            Resolution::Selected { asset, .. } => Some(asset.name.clone()),
            _ => None,
        }
    }

    const SPEC: [&str; 3] = [
        "application-x86_64-pc-windows-msvc.zip",
        "application-aarch64-apple-darwin.tar.gz",
        "application-x86_64-unknown-linux-gnu.tar.gz",
    ];

    #[test]
    fn spec_example() {
        assert_eq!(pick(&SPEC, Os::Windows, Arch::X86_64).unwrap(), SPEC[0]);
        assert_eq!(pick(&SPEC, Os::Macos, Arch::Aarch64).unwrap(), SPEC[1]);
        assert_eq!(pick(&SPEC, Os::Linux, Arch::X86_64).unwrap(), SPEC[2]);
        // No Intel macOS or ARM Linux build: refuse rather than guess.
        assert_eq!(pick(&SPEC, Os::Macos, Arch::X86_64), None);
        assert_eq!(pick(&SPEC, Os::Linux, Arch::Aarch64), None);
    }

    #[test]
    fn ripgrep_style_release() {
        let names = [
            "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz",
            "ripgrep-14.1.1-aarch64-apple-darwin.tar.gz.sha256",
            "ripgrep-14.1.1-x86_64-apple-darwin.tar.gz",
            "ripgrep-14.1.1-x86_64-pc-windows-gnu.zip",
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip",
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip.sha256",
            "ripgrep-14.1.1-i686-pc-windows-msvc.zip",
            "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz",
            "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz",
            "ripgrep-14.1.1-armv7-unknown-linux-gnueabihf.tar.gz",
            "ripgrep_14.1.1-1_amd64.deb",
            "ripgrep-14.1.1.tar.gz",
        ];
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip"
        );
        assert_eq!(
            pick(&names, Os::Linux, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-unknown-linux-musl.tar.gz"
        );
        assert_eq!(
            pick(&names, Os::Linux, Arch::Aarch64).unwrap(),
            "ripgrep-14.1.1-aarch64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            pick(&names, Os::Macos, Arch::X86_64).unwrap(),
            "ripgrep-14.1.1-x86_64-apple-darwin.tar.gz"
        );
        // Windows on ARM falls back to x86-64 emulation.
        let a = assets(&names);
        match resolve(
            &a,
            Platform {
                os: Os::Windows,
                arch: Arch::Aarch64,
            },
            Filter::default(),
        ) {
            Resolution::Selected { asset, emulated, .. } => {
                assert!(emulated);
                assert_eq!(asset.name, "ripgrep-14.1.1-x86_64-pc-windows-msvc.zip");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn aliases_and_formats() {
        let names = [
            "tool-linux-amd64.AppImage",
            "tool-macos-arm64.dmg",
            "tool-windows-x64-setup.exe",
            "tool-macos-universal.zip",
        ];
        assert_eq!(
            pick(&names, Os::Linux, Arch::X86_64).unwrap(),
            "tool-linux-amd64.AppImage"
        );
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "tool-windows-x64-setup.exe"
        );
        // A universal build is native on both; the portable zip beats the dmg.
        assert_eq!(
            pick(&names, Os::Macos, Arch::Aarch64).unwrap(),
            "tool-macos-universal.zip"
        );
        assert_eq!(
            pick(&names, Os::Macos, Arch::X86_64).unwrap(),
            "tool-macos-universal.zip"
        );
    }

    #[test]
    fn excludes_non_installables() {
        for n in [
            "app-1.0-x86_64-linux.tar.gz.sha256",
            "app-1.0-x86_64-linux.tar.gz.sig",
            "app-x86_64-pc-windows-msvc.pdb",
            "app-debug-x86_64-linux.tar.gz",
            "app-src.tar.gz",
            "checksums.txt",
            "app.vsix",
        ] {
            assert!(classify(n).excluded, "{n} should be excluded");
        }
    }

    #[test]
    fn unstated_arch_is_ambiguous_not_guessed() {
        let a = assets(&["tool-linux.tar.gz", "tool-windows.zip"]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::Ambiguous(_)));
        // A maintainer pattern settles it.
        let f = Filter {
            pattern: Some("*linux*"),
            ..Filter::default()
        };
        assert!(matches!(resolve(&a, p, f), Resolution::Selected { .. }));
    }

    #[test]
    fn same_build_in_two_archive_formats_is_not_ambiguous() {
        let pick = |names: &[&str], os| {
            let a = assets(names);
            match resolve(&a, Platform { os, arch: Arch::X86_64 }, Filter::default()) {
                Resolution::Selected { asset, .. } => asset.name.clone(),
                r => panic!("{r:?}"),
            }
        };
        assert_eq!(
            pick(
                &[
                    "t-x86_64-unknown-linux-musl.tar.xz",
                    "t-x86_64-unknown-linux-musl.tar.gz"
                ],
                Os::Linux
            ),
            "t-x86_64-unknown-linux-musl.tar.gz"
        );
        assert_eq!(
            pick(&["t.x86_64-windows.tgz", "t.x86_64-windows.zip"], Os::Windows),
            "t.x86_64-windows.zip"
        );
    }

    #[test]
    fn equal_candidates_are_ambiguous() {
        let a = assets(&[
            "cli-x86_64-unknown-linux-musl.tar.gz",
            "gui-x86_64-unknown-linux-musl.tar.gz",
        ]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::Ambiguous(v) if v.len() == 2));
    }

    #[test]
    fn base_variant_wins_ties() {
        let names = [
            "libdenort-x86_64-pc-windows-msvc.zip",
            "deno-x86_64-pc-windows-msvc.zip",
            "denort-x86_64-pc-windows-msvc.zip",
        ];
        assert_eq!(
            pick(&names, Os::Windows, Arch::X86_64).unwrap(),
            "deno-x86_64-pc-windows-msvc.zip"
        );
    }

    #[test]
    fn android_builds_are_not_linux() {
        // navi v2.24.0: the Android triple is shorter than the GNU one.
        let names = [
            "navi-v2.24.0-aarch64-linux-android.tar.gz",
            "navi-v2.24.0-aarch64-unknown-linux-gnu.tar.gz",
            "navi-v2.24.0-armv7-linux-androideabi.tar.gz",
            "navi-v2.24.0-x86_64-unknown-linux-musl.tar.gz",
        ];
        assert_eq!(
            pick(&names, Os::Linux, Arch::Aarch64).unwrap(),
            "navi-v2.24.0-aarch64-unknown-linux-gnu.tar.gz"
        );
        assert_eq!(
            pick(&["t-aarch64-linux-android.tar.gz"], Os::Linux, Arch::Aarch64),
            None
        );
    }

    #[test]
    fn stated_arches_for_unlabelled_assets() {
        let a = assets(&["Tool-Ubuntu20.04.AppImage"]);
        let arches = [Arch::X86_64];
        let f = Filter {
            pattern: Some("*.AppImage"),
            arches: &arches,
            ..Filter::default()
        };
        let x64 = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        let arm = Platform {
            os: Os::Linux,
            arch: Arch::Aarch64,
        };
        assert!(matches!(resolve(&a, x64, f), Resolution::Selected { .. }));
        assert!(matches!(resolve(&a, arm, f), Resolution::NoMatch(_)));
    }

    #[test]
    fn distro_packages_need_permission() {
        let a = assets(&["tool_1.0_amd64.deb", "tool-1.0.x86_64.rpm"]);
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert!(matches!(resolve(&a, p, Filter::default()), Resolution::NoMatch(_)));
        let f = Filter {
            allow_deb: true,
            ..Filter::default()
        };
        assert!(matches!(
            resolve(&a, p, f),
            Resolution::Selected {
                format: Format::Deb,
                ..
            }
        ));
    }

    #[test]
    fn checksums() {
        let text = "abc\n0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  dir/app.zip\n";
        assert_eq!(
            parse_checksum(text, "app.zip", false).unwrap(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        );
        assert_eq!(parse_checksum(text, "other.zip", false), None);
        let bsd = "SHA256 (app.zip) = 0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF";
        assert!(parse_checksum(bsd, "app.zip", false).is_some());
        let single = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";
        assert!(parse_checksum(single, "app.zip", true).is_some());
        let a = assets(&["app.zip", "app.zip.sha256", "SHA256SUMS", "app.zip.sig"]);
        let c = checksum_candidates(&a, "app.zip");
        assert_eq!(
            c.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(),
            ["app.zip.sha256", "SHA256SUMS"]
        );
        assert_eq!(signature_for(&a, "app.zip").unwrap().name, "app.zip.sig");
    }
}

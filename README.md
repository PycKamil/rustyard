<p align="center">
  <a href="https://rustyard.store"><picture>
    <source media="(prefers-reduced-motion: reduce)" srcset="docs/assets/hero.png">
    <img src="docs/assets/hero.gif" width="800" alt="Containers labelled VS Code, grep and TeamViewer flip to Zed, ripgrep and RustDesk, then come together as the Rustyard logo. There's a Rust alternative for that.">
  </picture></a>
</p>

<h1 align="center">Rustyard</h1>

<p align="center"><a href="https://rustyard.store"><b>rustyard.store</b></a>: browse the apps and download</p>

<p align="center">
<a href="https://github.com/rustyardorg/rustyard/releases"><img src="https://img.shields.io/github/v/release/rustyardorg/rustyard?style=flat&colorA=111111&colorB=2ea44f&label=release" alt="Latest release"></a>
<a href="https://github.com/rustyardorg/rustyard/stargazers"><img src="https://img.shields.io/github/stars/rustyardorg/rustyard?style=flat&colorA=111111&colorB=dfb317&label=stars" alt="GitHub stars"></a>
<a href="registry/apps"><img src="https://img.shields.io/badge/apps-172-111111?style=flat&colorA=111111&colorB=2ea44f" alt="Applications in the registry"></a>
<a href="#building"><img src="https://img.shields.io/badge/platforms-windows%20%7C%20macos%20%7C%20linux-111111?style=flat&colorA=111111&colorB=007ec6" alt="Windows, macOS and Linux"></a>
<a href="#license"><img src="https://img.shields.io/badge/license-MIT-111111?style=flat&colorA=111111&colorB=007ec6" alt="MIT license"></a>
</p>

Rustyard is a small, native, open-source app store for applications written in Rust. Search for software you already use ("VS Code", "grep", "tmux"), see the Rust alternatives, and click Install. You do not need to know how an application is packaged, where its releases live, or what Rust is.

- One native binary for Windows, macOS and Linux. No Electron, no embedded browser.
- No accounts, no telemetry, no background service, no database.
- Works offline from a cached registry; a registry snapshot ships inside the binary.
- Installs into your user account. No administrator rights unless a system installer needs them.

**What "verified" means.** A download is marked verified when it matches a checksum the project published, a SHA-256 pinned in the reviewed registry, or the digest GitHub recorded at upload. That shows the file is the one the project released; it does not show the software is safe. Unverified downloads are labelled as such before you approve them.

## Install

### macOS (Homebrew)

```sh
brew install --cask rustyardorg/tap/rustyard
```

This installs `Rustyard.app` in `/Applications` and the `rustyard` command for the terminal. It is one universal app for Apple silicon and Intel Macs, macOS 11 or later. Update with `brew upgrade --cask rustyard`; uninstall with `brew uninstall --cask rustyard`.

The app is ad-hoc signed but not notarized by Apple, so the cask clears the quarantine flag after installing. If you download the zip from Releases yourself, right-click `Rustyard.app` and choose **Open** the first time.

### Windows and Linux

Download it from [rustyard.store](https://rustyard.store/get/), or pick a file yourself under [Releases](https://github.com/rustyardorg/rustyard/releases), and run it.

### From source

```sh
cargo install --git https://github.com/rustyardorg/rustyard rustyard
```

Rustyard tells you when a new version is out, and **Update** replaces it with the one from [Releases](https://github.com/rustyardorg/rustyard/releases) after checking its checksum and that it starts. To have that happen without asking, turn on "Update Rustyard automatically" in Settings (off by default). Versions before 0.3.2 cannot do this, so download 0.3.2 or later yourself. Copies installed with Homebrew or Cargo are updated there instead.

## Use

```
rustyard                  # open the app
rustyard search vscode
rustyard install zed
rustyard update --all
rustyard auto-update ripgrep     # off by default; --off to undo
rustyard update rustyard         # update Rustyard itself
rustyard update --auto          # for a scheduled task
rustyard uninstall zed
rustyard list
rustyard oxidize
rustyard replace eza
```

Auto-update is per application and off unless you turn it on (the Installed page has a checkbox). Only updates that are a verified, portable download needing no administrator rights install on their own; installers, unverified downloads and package-manager installs still ask. Rustyard runs no background service, so automatic updates happen when the app starts and syncs, or when a scheduler you set up runs `rustyard update --auto`.

## How it works

```
registry/apps/*.toml ──(GitHub Actions, daily)──▶ index.json ──(one conditional GET)──▶ Rustyard
   community manifests        resolve repos,           compact,            search, install,
   (declarative data)         releases, assets         attested            update, uninstall
```

1. **Registry.** Each application is a few lines of TOML in [`registry/apps`](registry/apps). The `Registry` workflow validates every manifest, confirms the repository exists and is mainly Rust, fetches its metadata and latest release, checks that release-asset matching is unambiguous on all six target platforms, and publishes one compact `index.json` with a build-provenance attestation. Clients download only that file, with `If-None-Match`, so an unchanged registry costs one empty response and nobody's client calls the GitHub API per application.
2. **Resolution.** For your OS and CPU, Rustyard picks a release asset by naming conventions: Rust target triples (`x86_64-pc-windows-msvc`), aliases (`amd64`, `arm64`, `darwin`, `win64`, `apple-silicon`), and formats. It skips checksums, signatures, source archives and debug symbols. When it cannot establish compatibility (for example an asset that does not state its architecture), it refuses to guess; CI then fails until a maintainer adds an `asset_pattern`.
3. **Installation.** Downloads go to a private staging directory, are checked against a checksum, extracted with path-traversal and symlink protection, and moved into place atomically. A receipt records every file Rustyard created. Uninstall removes those files, and only if they are inside Rustyard's own directories.

### Installation methods

| Source | What Rustyard does | Update | Uninstall |
|---|---|---|---|
| ZIP, tar.gz, tar.xz, standalone executable | Installs to your user account, puts programs on PATH | Automatic | Automatic |
| AppImage (Linux) | Same, plus a desktop launcher for windowed apps | Automatic | Automatic |
| DMG / `.app` (macOS) | Copies the app to `~/Applications` | Automatic | Automatic |
| MSI, setup `.exe`, PKG, DEB, RPM | Verifies the download and opens the system installer | Re-runs the installer | Assisted: you remove it in system settings, which Rustyard opens on Windows |
| WinGet, Scoop, Homebrew, Flatpak, APT, DNF, pacman | Runs the package manager (only if already installed) | By that package manager | Automatic |
| cargo-binstall, Cargo | Last resort when no prebuilt download fits; Cargo compiles from source | By re-install | Automatic |

Rustyard never installs a package manager, and never asks you to.

On Windows, windowed apps get a Start menu entry under "Rustyard Apps", and programs that need the files next to them (like Helix) get a small `.cmd` launcher on PATH instead of a copy.

### Oxidize

Finds programs you already have that a Rust application can replace. It looks for commands on PATH and for names in the Start menu, `/Applications` or the Linux app menu. The scan runs on your computer and sends nothing.

### Where files go

| | Windows | macOS | Linux |
|---|---|---|---|
| Programs on PATH | `%LOCALAPPDATA%\rustyard\bin` | `~/.local/bin` | `~/.local/bin` |
| Application files | `%LOCALAPPDATA%\rustyard\apps` | `~/Library/Application Support/rustyard/apps` | `~/.local/share/rustyard/apps` |
| App bundles | – | `~/Applications` | – |
| Receipts | `…\rustyard\receipts` | `…/rustyard/receipts` | `…/rustyard/receipts` |

Set `RUSTYARD_HOME` to keep everything in one directory (portable mode). `rustyard path --add`, or **Add to PATH** in Settings, adds the bin directory to your PATH when it is not there yet; Rustyard never edits PATH without being asked.

## Security

- Downloads only over HTTPS from the sources in the reviewed registry; redirects to plain HTTP are refused.
- Every download is checked, strongest evidence first, and the result is shown before and after installing:
  - **Publisher checksum**: matched a checksum file the project published with the release.
  - **Registry checksum**: matched a SHA-256 pinned in the manifest (for fixed-URL downloads).
  - **GitHub upload digest**: matched the SHA-256 GitHub recorded at upload. This proves the file was not changed in transit; it does not prove who built it.
  - **Unverified**: no checksum exists. You are told so before you approve.
  
  A mismatch deletes the download and installs nothing. Signature files (`.sig`, `.minisig`, `.asc`) are reported but not verified yet.
- Archives: entries with `..`, absolute paths or drive prefixes are rejected; symlinks are created only on Unix, only relative, only pointing inside the archive, and nothing is written through them; setuid/setgid bits are stripped; size and entry count are capped.
- Manifests are data. Unknown fields are rejected. There is no field for scripts or commands. Package names go to fixed command templates as one argument, without a shell, and must match a strict character set.
- Nothing is installed without your explicit confirmation (a dialog in the app, a prompt or `--yes` in the CLI). Rustyard never removes or changes a program it did not install, and never overwrites a file it did not create.
- **Replace** changes what an old *name* opens, and only when you choose it. It writes one marked line to your shell profile, which loads a file Rustyard generates. If PowerShell's execution policy blocks profiles, Rustyard says so and leaves the policy alone.
- Elevation only happens where the platform requires it (system installers, `pkexec` for system package managers), through the operating system's own prompt.
- The registry index is validated on download (schema, every manifest, HTTPS URLs), and an index older than the one in use is refused (rollback protection). CI attaches a GitHub build-provenance attestation to every published index; verify it with `gh attestation verify index.json --repo <registry repo>`.

Rustyard checks where software comes from, not what it does. Being open source, or written in Rust, does not make software safe.

## Replace, or install a copy

When the old program is on your computer, you choose how the Rust app arrives:

- **Replace** installs it and changes the old name in terminals you type in. Either the old name opens the new app (the default: `ls` opens eza), or the old name is retired and tells you what to use instead.
- **Install copy** installs it next to the old program and changes nothing else.

```
rustyard replace eza            # `ls` opens eza
rustyard replace eza --retire   # `ls` stops working and points to eza
rustyard restore eza            # undo; eza stays installed
rustyard install eza            # just a copy
```

The old program is never removed, and programs that use it keep getting it. Uninstalling the new app also gives the name back. "Replace all" skips partial alternatives and those with a caveat.

It works in PowerShell, Bash, Zsh and Fish, in newly opened terminals, but not in Command Prompt. A PowerShell script you run from an open window shares that window's names. The new app may take different options than the old one.

## Adding an application

Usually four lines are enough; see [CONTRIBUTING.md](CONTRIBUTING.md).

```toml
name = "ripgrep"
repository = "https://github.com/BurntSushi/ripgrep"
alternatives_to = ["grep", "ag", "ack"]
category = "terminal"
```

## Building

```
cargo build --release                               # GUI + CLI
cargo build --release -p rustyard --no-default-features   # CLI only
cargo test --workspace
```

Linux needs `libxkbcommon-dev` and `libwayland-dev` to build the GUI.

To build the macOS app bundle (universal, zipped):

```
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release -p rustyard --target aarch64-apple-darwin
cargo build --release -p rustyard --target x86_64-apple-darwin
scripts/macos-app.sh v0.3.1 target/aarch64-apple-darwin/release/rustyard target/x86_64-apple-darwin/release/rustyard dist
```

The bundle is ad-hoc signed unless `MACOS_SIGN_IDENTITY` names a Developer ID Application identity in your keychain. With it, the script also notarizes and staples the app when it has credentials: `NOTARY_PROFILE` (saved with `xcrun notarytool store-credentials`), or an App Store Connect API key in `NOTARY_KEY_PATH`, `NOTARY_KEY_ID` and `NOTARY_ISSUER_ID`. The Release workflow takes these from the `MACOS_CERTIFICATE_P12` (base64), `MACOS_CERTIFICATE_PASSWORD`, `APPLE_API_KEY_P8`, `APPLE_API_KEY_ID` and `APPLE_API_ISSUER_ID` secrets, and ad-hoc signs when they are missing.

Pushing a `v*` tag runs the Release workflow, which builds every platform, attaches `Rustyard-<tag>-macos-universal.zip` to the release, and updates the cask in [rustyardorg/homebrew-tap](https://github.com/rustyardorg/homebrew-tap).

The workspace has two crates: `rustyard-core` (registry, search, asset resolution, installation engine, and the `rustyard-registry` CI tool) and `rustyard` (CLI and iced GUI). The GUI draws with the GPU (wgpu) so scrolling stays smooth, and falls back to iced's software renderer (tiny-skia) where no GPU is available. The GPU path costs about 200 MB of mostly driver memory; see [docs/PERFORMANCE.md](docs/PERFORMANCE.md).

Dependencies and why each is here: `iced` (native UI), `reqwest` with rustls (HTTPS), `serde`/`serde_json`/`toml` (index, manifests, receipts), `clap` (CLI), `sha2` (checksums), `zip`, `tar`, `flate2`, `lzma-rust2` (archives, pure Rust), `dirs` (platform directories), `image` (logos, PNG and JPEG only), `windows` (Start menu shortcuts, Windows only). Tokio is not a direct dependency; background work in the GUI runs on short-lived threads.

## Performance

Targets. CI checks the binary size and times CLI `search` on every platform; the GUI numbers are measured by hand (see [docs/PERFORMANCE.md](docs/PERFORMANCE.md)):

| Metric | Target |
|---|---|
| Release binary | < 30 MiB |
| CLI `search` cold start | < 150 ms |
| GUI first frame | < 500 ms |
| Idle memory (GUI) | < 80 MiB with the software renderer; about 200 MB with the GPU renderer |
| Idle CPU | ~0% (no timers, no polling, no background process) |
| Network on start | one conditional request for the registry; logos are fetched once, then cached |

## Known limitations

- **Signatures are not verified**, only checksums. Few projects in the registry publish signatures, and those use several different systems.
- **Setup programs finish outside Rustyard.** For MSI, setup `.exe`, PKG, DEB and RPM you complete the installation, and later the removal, in the system's own windows.
- **Rustyard itself is not signed** with a Windows certificate or notarized by Apple, so the system may warn you the first time you open a downloaded copy.
- **Not tested automatically:** Macs with Apple silicon, the window itself, and package managers that ask for an administrator password on Linux. CI installs, updates, replaces and removes real applications on Windows, Intel Macs and Linux (x86-64 and ARM) with [`scripts/e2e.sh`](scripts/e2e.sh); `replace` in PowerShell has its own test.
- **Oxidize can miss programs**, such as Microsoft Store apps and ones its [list](registry/incumbents.toml) does not name.
- **Some logos are missing.** Logos come from GitHub, and an app owned by a personal account shows a letter until its manifest names an `icon`.

## License

MIT. See [LICENSE](LICENSE).

The Rust logo in `crates/rustyard/assets/rust-logo.png` is © the Rust Foundation, from [rust-lang/rust-artwork](https://github.com/rust-lang/rust-artwork), under [CC-BY 4.0](https://creativecommons.org/licenses/by/4.0/). It is the project's artwork converted to a 128 px PNG; the app fills it with its orange accent and shows it as the "R" of "Rust" on Discover. Rustyard is an independent project, not affiliated with or endorsed by the Rust Foundation. See the [Rust trademark policy](https://rustfoundation.org/policy/rust-trademark-policy/).

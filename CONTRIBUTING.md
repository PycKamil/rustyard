# Contributing

## Add an application

1. Create `registry/apps/<id>.toml`. The file name is the application's id: lowercase letters, digits, `-`, `_`, `.`, starting with a letter or digit.
2. Write the minimum:

   ```toml
   name = "ripgrep"
   repository = "https://github.com/BurntSushi/ripgrep"
   alternatives_to = ["grep", "ag", "ack"]
   category = "terminal"
   ```

3. Check it locally (optional; CI does the same):

   ```
   cargo run -p rustyard-core --bin rustyard-registry -- validate registry
   GITHUB_TOKEN=... cargo run -p rustyard-core --bin rustyard-registry -- build registry /tmp/index.json
   ```

   `build` prints, for every platform, which release asset will be installed. Read it: that is what users will get.
4. Open a pull request.

Everything else (description, license, stars, latest release, assets, checksums, supported platforms, crate name) is derived from GitHub.

### Acceptance rules

CI rejects a manifest when:

- it has unknown fields (there is deliberately no way to run scripts or commands);
- the repository does not exist, or Rust is not its largest language and at least 30% of its code;
- another manifest already lists the same repository or a name that differs only in case and punctuation;
- release-asset matching is ambiguous on any platform;
- no platform has any installation method.

### Describing alternatives honestly

`alternatives_to` entries refer to ids in [`registry/incumbents.toml`](registry/incumbents.toml) (add an incumbent there if needed, with the executable names, and for windowed programs the app menu names, that reveal it is installed). Plain strings mean a direct replacement. Use the detailed form whenever the replacement is partial, and say what differs:

```toml
alternatives_to = [
  "httpie",
  { name = "curl", relation = "partial", notes = "Covers HTTP requests; curl supports many more protocols." },
]
```

Do not claim an application is better because it is written in Rust. Notes should help someone decide, including when they should keep what they have.

Libraries and frameworks are listed with `kind = "library"` or `kind = "framework"`. They appear in search but are never installed.

### Optional fields

```toml
id = "jj"                    # when it should differ from the file name
description = "..."          # overrides the GitHub description
icon = "https://raw.githubusercontent.com/<owner>/<repo>/HEAD/logo.png"
                             # square PNG/JPEG logo; organisation-owned repos get
                             # their avatar automatically, so only personal repos need it
binaries = ["rg"]            # programs to put on PATH (detected when omitted)
gui = true                   # a windowed app: Open starts it directly
kind = "application"         # or "library", "framework"

[packages]                   # used only when no direct download fits
homebrew = "ripgrep"
homebrew-cask = "zed"
winget = "BurntSushi.ripgrep.MSVC"
scoop = "ripgrep"
flatpak = "org.wezfurlong.wezterm"
apt = "ripgrep"
dnf = "ripgrep"
pacman = "ripgrep"
cargo = "ripgrep"            # crate name, normally read from Cargo.toml
cargo-binstall = "ripgrep"
```

### Unusual distribution: platform overrides

Add `[install.windows]`, `[install.macos]` or `[install.linux]`:

| `type` | Meaning |
|---|---|
| `github-release` | Pick from the latest release (with `asset_pattern` to narrow it) |
| `zip`, `tar.gz`, `tar.xz`, `binary`, `appimage`, `dmg`, `pkg`, `msi`, `exe`, `deb`, `rpm` | Same, but the asset must be this format. `exe` means a setup program. |
| `url` (or any format above with `url`) | Download a fixed HTTPS URL. Add `sha256` to pin it. |
| `homebrew`, `homebrew-cask`, `winget`, `scoop`, `flatpak`, `apt`, `dnf`, `pacman`, `cargo`, `cargo-binstall` | Use that package manager, with `package` |

`asset_pattern` is a case-insensitive wildcard (`*`, `?`). When the matched assets do not name their architecture, say which they are built for with `arches = ["x86_64"]` (or `"aarch64"`); otherwise the pattern is trusted for every architecture of that OS, which is right for universal macOS builds.

```toml
[install.windows]
type = "binary"
asset_pattern = "Alacritty-*-portable.exe"
arches = ["x86_64"]

[install.macos]
type = "homebrew"
package = "gitui"
```

## Work on Rustyard itself

- `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` must pass; CI runs them on Windows, macOS and Linux.
- Keep it small. A new dependency, module or abstraction needs a reason that a reviewer can check: say it in the pull request.
- Discovery and installation are deterministic rules. No AI or remote services decide what gets installed.
- Prefer teaching the asset matcher a general naming convention (with a test in `crates/core/src/assets.rs`) over per-application code. Adding an application should never need a change to Rust code.
- Report outcomes honestly in the UI: if Rustyard cannot verify, automate or undo something, it says so.

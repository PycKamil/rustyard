//! Starting installers and installed applications.

use super::*;

pub(super) fn open_installer(file: &Path, format: Format) -> Result<()> {
    let mut cmd = match format {
        Format::Msi => {
            let mut c = Command::new("msiexec");
            c.arg("/i").arg(file);
            c
        }
        Format::Installer => Command::new(file),
        Format::Pkg => {
            let mut c = Command::new("open");
            c.arg(file);
            c
        }
        _ => {
            let mut c = Command::new("xdg-open");
            c.arg(file);
            c
        }
    };
    cmd.stdin(Stdio::null()).spawn()?;
    Ok(())
}

/// Start an installed application. Windowed apps open directly; terminal
/// tools open in a new terminal window showing their version.
pub fn launch(r: &Receipt, app: Option<&App>) -> Result<()> {
    let target = match &r.launch {
        Some(p) => p.clone(),
        None => {
            let names: Vec<String> = app
                .map(|a| a.manifest.binaries.clone())
                .filter(|b| !b.is_empty())
                .unwrap_or_else(|| vec![r.id.clone()]);
            names
                .iter()
                .find_map(|n| which(n))
                .ok_or_else(|| Error::new(format!("Rustyard cannot find how to start {}.", r.name)))?
        }
    };
    let detached = |c: &mut Command| -> Result<()> {
        c.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    };
    if r.gui {
        if target.extension().is_some_and(|x| x == "app") {
            return detached(Command::new("open").arg(&target));
        }
        return detached(&mut Command::new(&target));
    }
    open_in_terminal(&target, detached)
}

pub(super) fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub(super) fn open_in_terminal(exe: &Path, detached: impl Fn(&mut Command) -> Result<()>) -> Result<()> {
    let p = exe.to_string_lossy();
    if cfg!(windows) {
        let mut c = Command::new("cmd");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.raw_arg(format!("/C start \"Rustyard\" cmd /K \"\"{p}\" --version\""));
        }
        return detached(&mut c);
    }
    let script = format!("{} --version; exec \"${{SHELL:-sh}}\"", sh_quote(&p));
    if cfg!(target_os = "macos") {
        let apple = script.replace('\\', "\\\\").replace('"', "\\\"");
        return detached(Command::new("osascript").args([
            "-e",
            &format!("tell application \"Terminal\" to do script \"{apple}\""),
            "-e",
            "tell application \"Terminal\" to activate",
        ]));
    }
    for term in [
        "x-terminal-emulator",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "kitty",
        "alacritty",
        "wezterm",
        "xterm",
    ] {
        if let Some(t) = which(term) {
            let mut c = Command::new(t);
            if term == "gnome-terminal" {
                c.arg("--");
            } else if term == "wezterm" {
                c.args(["start", "--"]);
            } else {
                c.arg("-e");
            }
            c.args(["sh", "-c", &script]);
            return detached(&mut c);
        }
    }
    bail!("No terminal emulator found. Run {} from a terminal.", p)
}

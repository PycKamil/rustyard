//! Putting files in place and taking them away again, without touching
//! anything that is not Rustyard's.

use super::*;

pub(crate) fn make_executable(_path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(_path, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}

/// Rename, falling back to copy + delete across filesystems.
pub(super) fn move_path(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    copy_recursive(from, to)?;
    remove_path(from)?;
    Ok(())
}

pub(super) fn copy_recursive(from: &Path, to: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(from)?;
    if meta.is_dir() {
        fs::create_dir_all(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy_recursive(&e.path(), &to.join(e.file_name()))?;
        }
    } else if meta.file_type().is_symlink() {
        #[cfg(unix)]
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else {
        fs::copy(from, to)?;
    }
    Ok(())
}

pub(super) fn remove_path(p: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => fs::remove_dir_all(p),
        Ok(_) => fs::remove_file(p),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Delete copies an earlier change had to leave because they were running:
/// `prefix` followed by a number of at least `digits` digits, in `dir`.
pub(super) fn clear_left_behind(dir: Option<&Path>, prefix: &str, digits: usize) {
    for e in dir.and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten() {
        let name = e.file_name();
        let number = name.to_str().and_then(|n| n.strip_prefix(prefix));
        if number.is_some_and(|n| n.len() >= digits && n.chars().all(|c| c.is_ascii_digit())) {
            let _ = remove_path(&e.path());
        }
    }
}

pub(super) fn aside_prefix(dst: &Path) -> String {
    format!(".{}.old-", dst.file_name().unwrap_or_default().to_string_lossy())
}

/// Whether what is at `link` in the bin directory is still what Rustyard put
/// there for the app `r`, which lives in `app_dir`. Someone may have installed
/// their own program under the same name since.
pub(super) fn still_ours(r: &Receipt, link: &Path, app_dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(link) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return fs::read_link(link).is_ok_and(|to| to.starts_with(app_dir));
    }
    if link.extension().is_some_and(|x| x == "cmd") {
        let start = format!("@echo off\r\n\"{}", app_dir.display());
        return meta.is_file() && fs::read_to_string(link).is_ok_and(|t| t.starts_with(&start));
    }
    let name = link.file_name().unwrap_or_default().to_string_lossy();
    if let Some(sha) = r.copies.get(name.as_ref()) {
        return net::sha256_file(link).is_ok_and(|now| now == *sha);
    }
    // Receipts from before 0.3.5 have no hash; compare with the app's copy.
    let mut stack = vec![app_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                stack.push(e.path());
            } else if Some(e.file_name().as_os_str()) == link.file_name()
                && m.len() == meta.len()
                && net::sha256_file(&e.path()).ok() == net::sha256_file(link).ok()
            {
                return true;
            }
        }
    }
    false
}

/// The paths in a receipt that Rustyard may remove, programs first, and those
/// it must leave alone.
pub(super) fn own_files(r: &Receipt, paths: &Paths) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let app_dir = paths.apps.join(&r.id);
    r.executables.iter().chain(&r.files).cloned().partition(|p| {
        let replaced = r.executables.contains(p) && fs::symlink_metadata(p).is_ok() && !still_ours(r, p, &app_dir);
        paths.is_managed(p) && !replaced
    })
}

/// Replace `dst` with `src` so that `dst` is either fully old or fully new.
pub(super) fn swap_into(src: &Path, dst: &Path) -> Result<()> {
    let prefix = aside_prefix(dst);
    clear_left_behind(dst.parent(), &prefix, 1);
    let aside = dst.with_file_name(format!("{prefix}{}", std::process::id()));
    let had_old = fs::symlink_metadata(dst).is_ok();
    if had_old {
        fs::rename(dst, &aside).map_err(|e| {
            Error::new(format!(
                "cannot replace {} (is it running? close it and try again): {e}",
                dst.display()
            ))
        })?;
    }
    if let Err(e) = move_path(src, dst) {
        if had_old {
            let _ = fs::rename(&aside, dst);
        }
        return Err(e);
    }
    if had_old {
        // A running program on Windows can keep the old copy locked; it is
        // harmless and removed by a later update.
        let _ = remove_path(&aside);
    }
    Ok(())
}

pub(super) fn depth(p: &Path) -> usize {
    p.components().count()
}

pub(super) fn is_program(e: &Extracted, os: Os) -> bool {
    let name = e
        .path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name.contains("uninstall") || (os == Os::Macos && e.path.to_string_lossy().contains(".app/")) {
        return false;
    }
    match os {
        Os::Windows => name.ends_with(".exe"),
        _ => {
            e.executable
                && ![
                    ".so", ".dylib", ".sh", ".bash", ".zsh", ".fish", ".ps1", ".py", ".txt", ".md",
                ]
                .iter()
                .any(|x| name.ends_with(x))
                && !name.contains(".so.")
        }
    }
}

pub(super) fn program_stem(p: &Path) -> String {
    let n = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    n.strip_suffix(".exe")
        .or_else(|| n.strip_suffix(".EXE"))
        .unwrap_or(&n)
        .to_string()
}

/// Programs in an extracted tree that should be exposed, shallowest first.
pub(super) fn find_executables(app: &App, files: &[Extracted], os: Os) -> Vec<PathBuf> {
    let wanted = &app.manifest.binaries;
    let mut cands: Vec<&Extracted> = files
        .iter()
        .filter(|e| depth(&e.path) <= 4)
        .filter(|e| is_program(e, os) || (!wanted.is_empty() && wanted.contains(&program_stem(&e.path))))
        .collect();
    cands.sort_by_key(|e| (depth(&e.path), e.path.clone()));
    let mut out: Vec<PathBuf> = Vec::new();
    for e in cands {
        let stem = program_stem(&e.path);
        if !wanted.is_empty() && !wanted.contains(&stem) {
            continue;
        }
        if out.iter().any(|p| program_stem(p) == stem) {
            continue;
        }
        out.push(e.path.clone());
    }
    out
}

pub(super) fn find_app_bundle(dir: &Path) -> Option<PathBuf> {
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, level)) = stack.pop() {
        for e in fs::read_dir(&d).ok()?.flatten() {
            let p = e.path();
            // Disk images carry a link to /Applications; what is in there
            // is not part of the download.
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            if p.extension().is_some_and(|x| x == "app") && is_dir {
                return Some(p);
            }
            if level < 1 && is_dir {
                stack.push((p, level + 1));
            }
        }
    }
    None
}

/// A Windows program that can be copied on its own: next to it are only
/// other programs, documentation and shell completions. Anything else
/// (DLLs, a `runtime` folder, resources) means it must run where it is.
pub(super) fn is_standalone_exe(exe: &Path) -> bool {
    let Some(Ok(entries)) = exe.parent().map(fs::read_dir) else {
        return false;
    };
    entries.flatten().all(|e| {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        if p.is_dir() {
            return matches!(
                name.as_str(),
                "doc" | "docs" | "man" | "complete" | "completion" | "completions" | "autocomplete" | "contrib"
            );
        }
        let ext = p
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        matches!(
            ext.as_str(),
            "exe" | "md" | "txt" | "pdf" | "html" | "1" | "bash" | "fish" | "zsh" | "ps1" | "elv"
        ) || [
            "license",
            "licence",
            "copying",
            "readme",
            "unlicense",
            "changelog",
            "authors",
        ]
        .iter()
        .any(|n| name.starts_with(n))
    })
}

/// Move extracted content into its final place and expose its programs.
pub(super) fn place(
    app: &App,
    host: &Host,
    paths: &Paths,
    content: &Path,
    files: &[Extracted],
    mut r: Receipt,
) -> Result<Receipt> {
    let old = receipts::load(paths, &r.id);
    let owned = |p: &Path| {
        old.as_ref()
            .is_some_and(|o| o.files.iter().chain(&o.executables).any(|f| f == p))
    };
    let os = host.platform.os;
    // Decided now, while the old files are there to compare with.
    let stale: Vec<PathBuf> = old.iter().flat_map(|o| own_files(o, paths).0).collect();

    // macOS application bundles go to ~/Applications, like a drag-install.
    if os == Os::Macos
        && let Some(bundle) = find_app_bundle(content)
    {
        let target = paths.mac_apps.join(bundle.file_name().unwrap_or_default());
        if target.exists() && !owned(&target) {
            bail!(
                "{} already exists and was not installed by Rustyard. Remove it first, or keep using it.",
                target.display()
            );
        }
        fs::create_dir_all(&paths.mac_apps)?;
        swap_into(&bundle, &target)?;
        r.files = vec![target.clone()];
        r.launch = Some(target);
        r.gui = true;
        remove_stale(&stale, &r);
        return Ok(r);
    }

    let exes = find_executables(app, files, os);
    if exes.is_empty() {
        bail!(
            "Rustyard could not find {}'s program in the download, so nothing was installed.",
            app.manifest.name
        );
    }
    let target = paths.apps.join(&r.id);
    if target.exists() && !owned(&target) {
        bail!(
            "{} exists but is not recorded as Rustyard's; remove it and try again.",
            target.display()
        );
    }
    let mut links = Vec::new();
    for exe in &exes {
        let file_name = exe.file_name().unwrap_or_default();
        // Windows: copy standalone programs; give the rest a `.cmd` shim
        // that runs them in place. Unix: always a symlink.
        let link = if os == Os::Windows && !is_standalone_exe(&content.join(exe)) {
            paths.bin.join(format!("{}.cmd", program_stem(exe)))
        } else {
            paths.bin.join(file_name)
        };
        if fs::symlink_metadata(&link).is_ok()
            && owned(&link)
            && old.as_ref().is_some_and(|o| !still_ours(o, &link, &target))
        {
            bail!(
                "{} was changed after Rustyard installed it, so Rustyard will not overwrite it. Move it away and try again.",
                link.display()
            );
        }
        if fs::symlink_metadata(&link).is_ok() && !owned(&link) {
            bail!(
                "{} already exists and was not installed by Rustyard, so Rustyard will not overwrite it.",
                link.display()
            );
        }
        links.push((exe.clone(), link));
    }

    fs::create_dir_all(&paths.apps)?;
    swap_into(content, &target)?;
    fs::create_dir_all(&paths.bin)?;
    for (exe, link) in &links {
        expose(&target.join(exe), link)?;
        if !fs::symlink_metadata(link)?.file_type().is_symlink() {
            let name = link.file_name().unwrap_or_default().to_string_lossy().into_owned();
            r.copies.insert(name, net::sha256_file(link)?);
        }
    }

    r.files = vec![target.clone()];
    r.executables = links.iter().map(|(_, l)| l.clone()).collect();
    let main = app
        .manifest
        .binaries
        .first()
        .and_then(|b| exes.iter().find(|e| &program_stem(e) == b))
        .unwrap_or(&exes[0]);
    r.launch = Some(target.join(main));

    if os == Os::Linux && r.gui {
        let entry = paths.desktop_entries.join(format!("rustyard-{}.desktop", r.id));
        let exec = target
            .join(main)
            .to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={}\nExec=\"{exec}\"\nTerminal=false\nComment=Installed by Rustyard\n",
            app.manifest.name.replace(['\n', '\r'], " ")
        );
        receipts::write_atomic(&entry, text.as_bytes())?;
        r.files.push(entry);
    }
    if cfg!(windows) && r.gui {
        let entry = start_menu::entry(paths, &app.manifest.name);
        // The app is installed either way; a shortcut someone else made
        // stays theirs, and one Windows refuses to make is no reason to fail.
        if (!entry.exists() || owned(&entry))
            && start_menu::create(&entry, &target.join(main), "Installed by Rustyard").is_ok()
        {
            r.files.push(entry);
        }
    }
    remove_stale(&stale, &r);
    Ok(r)
}

/// Remove files the previous version created that the new one did not.
pub(super) fn remove_stale(old: &[PathBuf], new: &Receipt) {
    for p in old {
        if !new.files.contains(p) && !new.executables.contains(p) {
            let _ = remove_path(p);
        }
    }
}

pub(super) fn expose(target: &Path, link: &Path) -> Result<()> {
    if cfg!(windows)
        && let Some(stem) = link.file_stem()
    {
        // Ten digits: the time, as written below. Shorter could be the user's.
        clear_left_behind(link.parent(), &format!("{}.old-", stem.to_string_lossy()), 10);
    }
    if fs::symlink_metadata(link).is_ok() && remove_path(link).is_err() {
        // A running .exe cannot be deleted on Windows, but can be renamed.
        let aside = link.with_extension(format!("old-{}", receipts::now()));
        fs::rename(link, &aside)?;
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link)?;
    #[cfg(not(unix))]
    if link.extension().is_some_and(|x| x == "cmd") {
        let shim = format!("@echo off\r\n\"{}\" %*\r\n", target.display());
        fs::write(link, shim)?;
    } else if fs::hard_link(target, link).is_err() {
        // A hard link costs no space; copy only across volumes.
        fs::copy(target, link)?;
    }
    Ok(())
}

pub(super) fn copy_app_from_dmg(dmg: &Path, mount: &Path, content: &Path) -> Result<()> {
    fs::create_dir_all(mount)?;
    let status = Command::new("hdiutil")
        .args(["attach", "-nobrowse", "-readonly", "-noautoopen", "-mountpoint"])
        .arg(mount)
        .arg(dmg)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()?;
    if !status.success() {
        bail!("could not open the disk image");
    }
    let result = (|| {
        let bundle = find_app_bundle(mount).ok_or_else(|| Error::new("the disk image contains no application"))?;
        fs::create_dir_all(content)?;
        let dest = content.join(bundle.file_name().unwrap_or_default());
        // `ditto` preserves bundle symlinks, extended attributes and code signatures.
        let ok = Command::new("ditto").arg(&bundle).arg(&dest).status()?.success();
        if !ok {
            bail!("could not copy the application from the disk image");
        }
        Ok(())
    })();
    let _ = Command::new("hdiutil")
        .args(["detach", "-force"])
        .arg(mount)
        .stdout(Stdio::null())
        .status();
    result
}

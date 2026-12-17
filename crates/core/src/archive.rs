//! Safe archive extraction for ZIP, tar.gz and tar.xz.
//!
//! - Entry paths must be relative and may not contain `..`, a root or a
//!   drive prefix (no path traversal).
//! - Symbolic links are created only on Unix, only with relative targets
//!   that stay inside the extraction directory, and nothing is written
//!   through them. Hard links, devices and FIFOs are skipped.
//! - Permission bits are limited to `0o777` (no setuid/setgid/sticky).
//! - Total size and entry count are capped against decompression bombs.

use crate::assets::Format;
use crate::{Error, Result, bail};
use std::fs::{self, File};
use std::io::{self, BufReader, Read};
use std::path::{Component, Path, PathBuf};

const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 200_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    /// Relative path of a regular file.
    pub path: PathBuf,
    /// The archive marked it executable (always false for ZIPs without Unix modes).
    pub executable: bool,
}

/// Relative, normal-components-only version of an entry path.
pub fn safe_relative(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            // `name:stream` would write into a hidden part of another file.
            Component::Normal(p) if cfg!(windows) && p.to_string_lossy().contains(':') => return None,
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// A symlink at `link` (relative to the root) pointing at `target` stays inside the root.
fn symlink_target_ok(link: &Path, target: &Path) -> bool {
    if target.is_absolute() || target.has_root() {
        return false;
    }
    let mut depth: i64 = link.components().count() as i64 - 1;
    for c in target.components() {
        match c {
            Component::Normal(_) => depth += 1,
            Component::CurDir => {}
            Component::ParentDir => {
                depth -= 1;
                if depth < 0 {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

#[derive(Default)]
struct Budget {
    total: u64,
    entries: usize,
    /// Symlinks created so far, checked again when everything is in place.
    links: Vec<PathBuf>,
}

impl Budget {
    /// Nothing may be written at or through a symlink, which would let a
    /// chain of in-bounds links escape the root. The disk is asked, because
    /// `Link` and `link` are the same file on most Macs.
    fn entry(&mut self, dest: &Path, rel: &Path) -> Result<()> {
        self.entries += 1;
        if self.entries > MAX_ENTRIES {
            bail!("archive has too many entries");
        }
        let mut at = dest.to_path_buf();
        for part in rel.components() {
            at.push(part);
            match fs::symlink_metadata(&at) {
                Ok(m) if m.file_type().is_symlink() => bail!(
                    "archive entry `{}` would be written through a symbolic link",
                    rel.display()
                ),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Ok(())
    }

    /// Each link is in bounds by itself, but one may lead through another.
    fn check_links(&self, dest: &Path) -> Result<()> {
        let root = dest.canonicalize()?;
        for l in &self.links {
            if dest.join(l).canonicalize().is_ok_and(|real| !real.starts_with(&root)) {
                bail!(
                    "archive contains a symbolic link `{}` pointing outside the archive",
                    l.display()
                );
            }
        }
        Ok(())
    }
}

fn write_file(reader: &mut dyn Read, dest: &Path, mode: Option<u32>, budget: &mut Budget) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = File::create(dest)?;
    let limit = MAX_TOTAL - budget.total;
    let n = io::copy(&mut reader.take(limit + 1), &mut out)?;
    if n > limit {
        bail!("archive expands to more than {} GiB", MAX_TOTAL >> 30);
    }
    budget.total += n;
    set_mode(dest, mode)?;
    Ok(())
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: Option<u32>) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(m) = mode {
        fs::set_permissions(path, fs::Permissions::from_mode(m & 0o777))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_mode(_: &Path, _: Option<u32>) -> Result<()> {
    Ok(())
}

#[cfg(unix)]
fn make_symlink(target: &Path, link: &Path) -> Result<bool> {
    if let Some(parent) = link.parent() {
        fs::create_dir_all(parent)?;
    }
    std::os::unix::fs::symlink(target, link)?;
    Ok(true)
}

#[cfg(not(unix))]
fn make_symlink(_: &Path, _: &Path) -> Result<bool> {
    // Creating symlinks on Windows needs special privileges; archives for
    // Windows practically never need them.
    Ok(false)
}

pub fn extract(archive: &Path, format: Format, dest: &Path) -> Result<Vec<Extracted>> {
    fs::create_dir_all(dest)?;
    match format {
        Format::Zip => extract_zip(archive, dest),
        Format::TarGz => extract_tar(flate2::read::GzDecoder::new(BufReader::new(File::open(archive)?)), dest),
        Format::TarXz => extract_tar(
            lzma_rust2::XzReader::new(BufReader::new(File::open(archive)?), true),
            dest,
        ),
        other => bail!("{} is not an archive", other.label()),
    }
}

fn extract_tar(reader: impl Read, dest: &Path) -> Result<Vec<Extracted>> {
    let mut ar = tar::Archive::new(reader);
    let mut out = Vec::new();
    let mut budget = Budget::default();
    for entry in ar.entries().map_err(|e| Error::new(format!("invalid archive: {e}")))? {
        let mut entry = entry.map_err(|e| Error::new(format!("invalid archive: {e}")))?;
        let raw = entry
            .path()
            .map_err(|e| Error::new(format!("invalid archive path: {e}")))?
            .into_owned();
        // A `pax_global_header` or `./` entry is not something to extract.
        let Some(rel) = safe_relative(&raw) else {
            if raw
                .components()
                .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
            {
                bail!("archive entry `{}` escapes the extraction directory", raw.display());
            }
            continue;
        };
        budget.entry(dest, &rel)?;
        let kind = entry.header().entry_type();
        let target = dest.join(&rel);
        if kind.is_dir() {
            fs::create_dir_all(&target)?;
        } else if kind.is_file() {
            let mode = entry.header().mode().ok();
            write_file(&mut entry, &target, mode, &mut budget)?;
            out.push(Extracted {
                executable: mode.is_some_and(|m| m & 0o111 != 0),
                path: rel,
            });
        } else if kind.is_symlink() {
            let Some(link) = entry.link_name().ok().flatten() else {
                continue;
            };
            if !symlink_target_ok(&rel, &link) {
                bail!(
                    "archive contains a symbolic link `{}` pointing outside the archive",
                    rel.display()
                );
            }
            if make_symlink(&link, &target)? {
                budget.links.push(rel);
            }
        }
        // Hard links, devices, FIFOs and other special entries are skipped.
    }
    budget.check_links(dest)?;
    Ok(out)
}

fn extract_zip(archive: &Path, dest: &Path) -> Result<Vec<Extracted>> {
    let mut zip = zip::ZipArchive::new(BufReader::new(File::open(archive)?))
        .map_err(|e| Error::new(format!("invalid ZIP archive: {e}")))?;
    let mut out = Vec::new();
    let mut budget = Budget::default();
    for i in 0..zip.len() {
        let mut file = zip
            .by_index(i)
            .map_err(|e| Error::new(format!("invalid ZIP entry: {e}")))?;
        let name = file.name().map(|n| n.into_owned()).unwrap_or_default();
        let Some(rel) = file.enclosed_name().and_then(|p| safe_relative(&p)) else {
            bail!("archive entry `{name}` escapes the extraction directory");
        };
        budget.entry(dest, &rel)?;
        let target = dest.join(&rel);
        let mode = file.unix_mode();
        let is_symlink = mode.is_some_and(|m| m & 0o170000 == 0o120000);
        if file.is_dir() {
            fs::create_dir_all(&target)?;
        } else if is_symlink {
            let mut link = String::new();
            file.read_to_string(&mut link)?;
            let link = PathBuf::from(link);
            if !symlink_target_ok(&rel, &link) {
                bail!("archive contains a symbolic link `{name}` pointing outside the archive");
            }
            if make_symlink(&link, &target)? {
                budget.links.push(rel);
            }
        } else {
            write_file(&mut file, &target, mode, &mut budget)?;
            out.push(Extracted {
                executable: mode.is_some_and(|m| m & 0o111 != 0),
                path: rel,
            });
        }
    }
    budget.check_links(dest)?;
    Ok(out)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    pub fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "rustyard-test-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// Build a tar.gz with raw header paths (the `tar` builder refuses `..`).
    pub fn tar_gz(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (path, data, mode) in entries {
            let mut h = tar::Header::new_gnu();
            {
                let gnu = h.as_gnu_mut().unwrap();
                gnu.name[..path.len()].copy_from_slice(path.as_bytes());
            }
            h.set_size(data.len() as u64);
            h.set_mode(*mode);
            h.set_entry_type(tar::EntryType::Regular);
            h.set_cksum();
            b.append(&h, *data).unwrap();
        }
        b.into_inner().unwrap().finish().unwrap()
    }

    #[test]
    fn extracts_tar_gz_with_modes() {
        let dir = temp_dir("tgz");
        let ar = dir.join("a.tar.gz");
        fs::write(
            &ar,
            tar_gz(&[("pkg/rg", b"bin", 0o4755), ("pkg/README.md", b"hi", 0o644)]),
        )
        .unwrap();
        let out = extract(&ar, Format::TarGz, &dir.join("x")).unwrap();
        assert_eq!(out.len(), 2);
        assert!(out[0].executable && !out[1].executable);
        assert_eq!(fs::read(dir.join("x/pkg/rg")).unwrap(), b"bin");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let m = fs::metadata(dir.join("x/pkg/rg")).unwrap().permissions().mode();
            assert_eq!(m & 0o7777, 0o755, "setuid bit must be stripped");
        }
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_tar_traversal() {
        let dir = temp_dir("trav");
        let ar = dir.join("evil.tar.gz");
        fs::write(&ar, tar_gz(&[("../../evil", b"x", 0o644)])).unwrap();
        let err = extract(&ar, Format::TarGz, &dir.join("x")).unwrap_err();
        assert!(err.0.contains("escapes"), "{err}");
        assert!(!dir.join("evil").exists() && !dir.parent().unwrap().join("evil").exists());
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rejects_zip_traversal_and_extracts_zip() {
        let dir = temp_dir("zip");
        let make = |name: &str| {
            let mut w = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
            let opts = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
            w.start_file(name, opts).unwrap();
            w.write_all(b"data").unwrap();
            w.finish().unwrap().into_inner()
        };
        fs::write(dir.join("ok.zip"), make("app/tool.exe")).unwrap();
        let out = extract(&dir.join("ok.zip"), Format::Zip, &dir.join("x")).unwrap();
        assert_eq!(out[0].path, PathBuf::from("app").join("tool.exe"));
        #[cfg(unix)]
        assert!(out[0].executable);

        fs::write(dir.join("evil.zip"), make("../evil.txt")).unwrap();
        assert!(extract(&dir.join("evil.zip"), Format::Zip, &dir.join("y")).is_err());
        fs::remove_dir_all(dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn links_cannot_lead_outside() {
        let pack = |entries: &[(&str, Option<&str>)]| {
            let mut b = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
            for (path, link) in entries {
                let mut h = tar::Header::new_gnu();
                h.set_mode(0o755);
                if let Some(to) = link {
                    h.set_entry_type(tar::EntryType::Symlink);
                    h.set_size(0);
                    b.append_link(&mut h, path, to).unwrap();
                } else {
                    h.set_size(1);
                    b.append_data(&mut h, path, &b"x"[..]).unwrap();
                }
            }
            b.into_inner().unwrap().finish().unwrap()
        };
        let dir = temp_dir("links");
        let ar = dir.join("a.tar.gz");
        let run = |tag: &str, entries: &[(&str, Option<&str>)]| {
            fs::write(&ar, pack(entries)).unwrap();
            extract(&ar, Format::TarGz, &dir.join(tag))
        };
        assert!(run("fine", &[("a/file", None), ("b", Some("a/file"))]).is_ok());
        // `a/b/up` is the root, so `out` is the folder above it.
        let chain = [
            ("a/b/file", None),
            ("a/b/up", Some("../..")),
            ("out", Some("a/b/up/..")),
        ];
        assert!(run("chain", &chain).unwrap_err().0.contains("outside"));
        for name in ["out/evil", "OUT/evil", "out"] {
            let mut entries = chain.to_vec();
            entries.push((name, None));
            assert!(
                run(&format!("w-{}", name.replace('/', "-")), &entries).is_err(),
                "{name}"
            );
            assert!(!dir.join("evil").exists(), "{name} escaped");
        }
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn symlink_rules() {
        assert!(symlink_target_ok(Path::new("a/b/link"), Path::new("../c")));
        assert!(symlink_target_ok(
            Path::new("Foo.app/Contents/x"),
            Path::new("Versions/Current")
        ));
        assert!(!symlink_target_ok(Path::new("link"), Path::new("../outside")));
        assert!(!symlink_target_ok(Path::new("a/link"), Path::new("/etc/passwd")));
        assert!(!symlink_target_ok(Path::new("a/link"), Path::new("../../x")));
    }
}

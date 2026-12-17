use super::*;
use crate::manifest::Manifest;
use crate::platform::Arch;
use crate::registry::Meta;

fn app(binaries: &[&str]) -> App {
    App {
        manifest: Manifest::parse(
            &format!(
                "name = \"Tool\"\nrepository = \"https://github.com/a/tool\"\nbinaries = [{}]",
                binaries
                    .iter()
                    .map(|b| format!("\"{b}\""))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            "tool",
        )
        .unwrap(),
        meta: Meta::default(),
    }
}

fn ex(p: &str, x: bool) -> Extracted {
    Extracted {
        path: PathBuf::from(p),
        executable: x,
    }
}

#[test]
fn finds_programs() {
    let files = [
        ex("tool-1.0/doc/README.md", false),
        ex("tool-1.0/complete/tool.bash", true),
        ex("tool-1.0/tool", true),
        ex("tool-1.0/libfoo.so", true),
    ];
    assert_eq!(
        find_executables(&app(&[]), &files, Os::Linux),
        [PathBuf::from("tool-1.0/tool")]
    );
    let win = [
        ex("t/tool.exe", false),
        ex("t/uninstall.exe", false),
        ex("t/x.dll", false),
    ];
    assert_eq!(
        find_executables(&app(&[]), &win, Os::Windows),
        [PathBuf::from("t/tool.exe")]
    );
    // Named binaries win even without an executable bit.
    let named = [ex("t/rg", false), ex("t/other", true)];
    assert_eq!(
        find_executables(&app(&["rg"]), &named, Os::Linux),
        [PathBuf::from("t/rg")]
    );
}

#[test]
fn verify_checks() {
    let h = "a".repeat(64);
    let pin = Check {
        pinned: Some(h.clone()),
        ..Check::default()
    };
    assert_eq!(verify(&pin, "f", &h).unwrap(), Verification::RegistryPin);
    assert!(verify(&pin, "f", &"b".repeat(64)).is_err());
    let dig = Check {
        digest: Some(format!("sha256:{h}")),
        ..Check::default()
    };
    assert_eq!(verify(&dig, "f", &h).unwrap(), Verification::GithubDigest);
    assert!(verify(&dig, "f", &"b".repeat(64)).is_err());
    assert_eq!(verify(&Check::default(), "f", &h).unwrap(), Verification::Unverified);
}

#[test]
fn plans_from_index_without_network() {
    let mut a = app(&[]);
    a.meta.latest_version = Some("v1.2.0".into());
    a.meta.assets = vec![
        Asset {
            name: "tool-x86_64-unknown-linux-musl.tar.gz".into(),
            url: "https://github.com/a/tool/releases/download/v1.2.0/tool-x86_64-unknown-linux-musl.tar.gz".into(),
            size: 10,
            digest: Some(format!("sha256:{}", "c".repeat(64))),
        },
        Asset {
            name: "tool-x86_64-pc-windows-msvc.zip".into(),
            url: "https://github.com/a/tool/releases/download/v1.2.0/tool-x86_64-pc-windows-msvc.zip".into(),
            size: 10,
            digest: None,
        },
    ];
    let host = Host {
        platform: Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        },
        managers: vec![],
        dpkg: false,
        rpm: false,
    };
    let p = plan(&a, &host, &Config::default()).unwrap();
    assert_eq!(p.version, "v1.2.0");
    assert_eq!(p.verification, Verification::GithubDigest);
    assert!(p.is_automatic());
    let mac = Host {
        platform: Platform {
            os: Os::Macos,
            arch: Arch::Aarch64,
        },
        ..host.clone()
    };
    assert!(plan(&a, &mac, &Config::default()).is_err());
    // With Cargo available and a crate known, building from source is the fallback.
    a.meta.crate_name = Some("tool".into());
    let mac_cargo = Host {
        managers: vec![Manager::Cargo],
        ..mac
    };
    let p = plan(&a, &mac_cargo, &Config::default()).unwrap();
    assert!(matches!(
        p.action,
        Action::Package {
            manager: Manager::Cargo,
            ..
        }
    ));
}

#[test]
fn a_missing_check_stops_the_installation() {
    use Verification::*;
    assert!(keeps_promise(PublisherChecksum, Unverified, "x").is_err());
    assert!(keeps_promise(PublisherChecksum, GithubDigest, "x").is_ok());
    assert!(keeps_promise(Unverified, Unverified, "x").is_ok());
}

#[test]
fn someone_elses_program_is_never_removed_or_overwritten() {
    let dir = crate::archive::tests::temp_dir("ours");
    let paths = Paths::under(dir.clone());
    let host = Host {
        platform: Platform::current().unwrap(),
        managers: Vec::new(),
        dpkg: false,
        rpm: false,
    };
    let name = format!("tool{}", host.platform.exe_suffix());
    let app = app(&["tool"]);
    let install = |data: &str| {
        let content = dir.join("content");
        fs::create_dir_all(&content).unwrap();
        fs::write(content.join(&name), data).unwrap();
        let r = Receipt {
            id: app.id().into(),
            name: "Tool".into(),
            version: "1".into(),
            method: Method::Managed { format: Format::Zip },
            source: String::new(),
            verification: Verification::GithubDigest,
            installed_at: 0,
            files: Vec::new(),
            executables: Vec::new(),
            launch: None,
            gui: false,
            replaces: Vec::new(),
            copies: Default::default(),
        };
        let r = place(&app, &host, &paths, &content, &[ex(&name, true)], r)?;
        receipts::save(&paths, &r)?;
        Ok::<_, Error>(r)
    };
    install("one").unwrap();
    let r = install("two").unwrap();
    let link = paths.bin.join(&name);
    assert_eq!(fs::read_to_string(&link).unwrap(), "two");

    // An app that updates itself replaces its own file, where it was started.
    let own = paths.apps.join(app.id()).join(&name);
    fs::remove_file(&own).unwrap();
    fs::write(&own, "updated itself").unwrap();
    install("two").unwrap();

    // The user puts their own program there.
    fs::remove_file(&link).unwrap();
    fs::write(&link, "own").unwrap();
    assert!(install("three").unwrap_err().0.contains("was changed"));
    let out = uninstall(&r, &paths, false).unwrap();
    assert_eq!(out.kept, std::slice::from_ref(&link));
    assert_eq!(fs::read_to_string(&link).unwrap(), "own");
    assert!(!paths.apps.join(app.id()).exists());

    // Without that, everything goes, also what an update had to leave.
    fs::remove_file(&link).unwrap();
    let r = install("four").unwrap();
    let left = paths.apps.join(format!(".{}.old-123", app.id()));
    let mine = paths.apps.join(format!(".{}.old-mine", app.id()));
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&mine).unwrap();
    assert!(uninstall(&r, &paths, false).unwrap().kept.is_empty());
    assert!(!link.exists() && !left.exists() && mine.exists());
    fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn apps_are_not_taken_from_behind_links() {
    let dir = crate::archive::tests::temp_dir("bundle");
    fs::create_dir_all(dir.join("system/Other.app")).unwrap();
    fs::create_dir_all(dir.join("image")).unwrap();
    std::os::unix::fs::symlink(dir.join("system"), dir.join("image/Applications")).unwrap();
    assert_eq!(find_app_bundle(&dir.join("image")), None);
    fs::create_dir_all(dir.join("image/Tool.app")).unwrap();
    assert_eq!(find_app_bundle(&dir.join("image")), Some(dir.join("image/Tool.app")));
    fs::remove_dir_all(dir).ok();
}

#[test]
fn libraries_are_not_installed() {
    let mut a = app(&[]);
    a.manifest.kind = Kind::Library;
    let host = Host::detect().unwrap();
    assert!(plan(&a, &host, &Config::default()).unwrap_err().0.contains("cargo add"));
}

#[test]
fn updates_compare_versions() {
    let mut a = app(&[]);
    a.meta.latest_version = Some("v2.0.0".into());
    let index = Index {
        schema: 1,
        generated_at: String::new(),
        apps: vec![a],
        incumbents: vec![],
        rustyard: None,
    };
    let r = Receipt {
        id: "tool".into(),
        name: "Tool".into(),
        version: "v1.0.0".into(),
        method: Method::Managed { format: Format::Zip },
        source: String::new(),
        verification: Verification::Unverified,
        installed_at: 0,
        files: vec![],
        executables: vec![],
        launch: None,
        gui: false,
        replaces: vec![],
        copies: Default::default(),
    };
    assert_eq!(updates(&index, std::slice::from_ref(&r)).len(), 1);
    let current = Receipt {
        version: "2.0.0".into(),
        ..r
    };
    assert!(updates(&index, &[current]).is_empty());
}

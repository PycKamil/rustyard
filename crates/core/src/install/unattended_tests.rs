use super::*;

fn plan(format: Format, verification: Verification, elevated: bool) -> Plan {
    Plan {
        id: "t".into(),
        name: "t".into(),
        version: "1.0.0".into(),
        action: Action::Download {
            url: "https://example.invalid/t".into(),
            file_name: "t".into(),
            size: 1,
            format,
            check: Check {
                pinned: None,
                checksum_file: None,
                digest: None,
            },
        },
        verification,
        notes: Vec::new(),
        elevated,
    }
}

#[test]
fn only_verified_portable_downloads_run_unattended() {
    assert!(unattended(&plan(Format::TarGz, Verification::PublisherChecksum, false)));
    assert!(unattended(&plan(Format::Zip, Verification::GithubDigest, false)));
    assert!(!unattended(&plan(Format::Zip, Verification::Unverified, false)));
    assert!(!unattended(&plan(Format::Msi, Verification::PublisherChecksum, false)));
    assert!(!unattended(&plan(
        Format::Installer,
        Verification::PublisherChecksum,
        false
    )));
    assert!(!unattended(&plan(Format::Zip, Verification::PublisherChecksum, true)));
}

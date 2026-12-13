use super::*;
use std::io::Write;
use zip::write::SimpleFileOptions;

const COMMIT: &str = "26ddbd15d3d6ef491e7050ffd7f3bf865b5507eb";

fn linux_runtime(layout: Layout) -> (tempfile::TempDir, Installation) {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path().join("current");
    let resource = root.join("resources");
    fs::create_dir_all(resource.join("library")).unwrap();
    fs::create_dir_all(resource.join("examples")).unwrap();
    fs::write(root.join("multicad"), "old executable").unwrap();
    fs::write(
        resource.join("library/library.json"),
        br#"{"entries":[],"requires":[]}"#,
    )
    .unwrap();
    fs::write(
        resource.join("examples/examples.json"),
        br#"{"format":"toskcad.examples","version":1,"examples":[{"file":"sample.tcd"}]}"#,
    )
    .unwrap();
    fs::write(resource.join("examples/sample.tcd"), "released demo").unwrap();
    fs::write(resource.join("third-party.json"), "[]").unwrap();
    fs::write(
        root.join("BUILD-IDENTITY.json"),
        serde_json::to_vec(&identity("1.0.0", layout.target())).unwrap(),
    )
    .unwrap();
    (scratch, Installation { layout, root })
}

fn identity(version: &str, target: &str) -> serde_json::Value {
    serde_json::json!({
        "version": version,
        "tag": format!("v{version}"),
        "commit": COMMIT,
        "target": target,
        "kind": "native-development-host",
        "geometryBackend": "rust",
    })
}

#[test]
fn staged_candidate_preserves_current_release_until_replacement() {
    for layout in [Layout::LinuxArchive, Layout::LinuxArm64Archive] {
        check_staged_candidate(layout);
    }
}

fn check_staged_candidate(layout: Layout) {
    let (scratch, installation) = linux_runtime(layout);
    validate_installation(layout, &installation.root, "1.0.0", Some(COMMIT)).unwrap();
    let other_linux_layout = if layout == Layout::LinuxArchive {
        Layout::LinuxArm64Archive
    } else {
        Layout::LinuxArchive
    };
    assert!(
        validate_installation(
            other_linux_layout,
            &installation.root,
            "1.0.0",
            Some(COMMIT)
        )
        .unwrap_err()
        .contains("package identity")
    );
    let release = scratch.path().join("download");
    let mut zip = zip::ZipWriter::new(File::create(&release).unwrap());
    let marker = serde_json::to_vec(&identity("2.0.0", layout.target())).unwrap();
    for (name, value) in [
        ("BUILD-IDENTITY.json", marker.as_slice()),
        ("multicad", b"new executable"),
        ("resources/library/library.json", b"{}"),
        ("resources/examples/examples.json", b"{}"),
    ] {
        zip.start_file(
            format!("multicad-2.0.0-{}/{name}", layout.target()),
            SimpleFileOptions::default().unix_permissions(0o755),
        )
        .unwrap();
        zip.write_all(value).unwrap();
    }
    zip.finish().unwrap();
    let checksum = sha256(&release).unwrap();
    assert!(
        prepare(
            &installation,
            &release,
            "2.0.0",
            &"f".repeat(64),
            Some(COMMIT)
        )
        .is_err()
    );
    assert!(
        prepare(
            &installation,
            &release,
            "2.0.0",
            &checksum,
            Some(&"f".repeat(40))
        )
        .is_err()
    );
    let update = prepare(&installation, &release, "2.0.0", &checksum, Some(COMMIT)).unwrap();
    let candidate = update.stage.path().join(INCOMING);
    assert_eq!(
        fs::read(installation.executable()).unwrap(),
        b"old executable"
    );
    assert_eq!(
        fs::read(candidate.join("multicad")).unwrap(),
        b"new executable"
    );
    let backup = update.stage.path().join(BACKUP);
    replace_and_launch(
        &installation.root,
        &candidate,
        &backup,
        |_| Ok(()),
        || {
            assert_eq!(
                fs::read(installation.executable()).unwrap(),
                b"new executable"
            );
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        fs::read(backup.join("multicad")).unwrap(),
        b"old executable"
    );
}

#[test]
fn unowned_user_projects_and_subfolders_stay_where_the_user_put_them() {
    let (_scratch, installation) = linux_runtime(Layout::LinuxArchive);
    installation.check_can_replace().unwrap();
    let project = installation.root.join("my-project.tcd");
    fs::write(&project, "my unsaved work copied here").unwrap();
    assert!(
        installation
            .check_can_replace()
            .unwrap_err()
            .contains("my-project.tcd")
    );
    assert_eq!(
        fs::read_to_string(&project).unwrap(),
        "my unsaved work copied here"
    );
    fs::remove_file(&project).unwrap();

    let custom = installation.root.join("resources/examples/personal");
    fs::create_dir(&custom).unwrap();
    let drawing = custom.join("drawings.tcd");
    fs::write(&drawing, "personal CAD project").unwrap();
    assert!(
        installation
            .check_can_replace()
            .unwrap_err()
            .contains("personal")
    );
    assert_eq!(
        fs::read_to_string(&drawing).unwrap(),
        "personal CAD project"
    );
}

#[test]
fn launch_failure_restores_old_install_and_old_generation_changes_abort() {
    let scratch = tempfile::tempdir().unwrap();
    let current = scratch.path().join("current.exe");
    let incoming = scratch.path().join("incoming");
    let backup = scratch.path().join("backup");
    fs::write(&current, "original").unwrap();
    fs::write(&incoming, "candidate").unwrap();
    let failed = replace_and_launch(
        &current,
        &incoming,
        &backup,
        |_| Ok(()),
        || Err("launch failed".into()),
    );
    assert!(
        failed
            .unwrap_err()
            .contains("previous version was restored")
    );
    assert_eq!(fs::read(&current).unwrap(), b"original");
    assert_eq!(fs::read(&incoming).unwrap(), b"candidate");
    assert!(!backup.exists());

    let stale = replace_and_launch(
        &current,
        &incoming,
        &backup,
        |_| Err("stale generation".into()),
        || panic!("stale update must not launch"),
    );
    assert!(stale.unwrap_err().contains("stale generation"));
    assert_eq!(fs::read(&current).unwrap(), b"original");
    assert_eq!(fs::read(&incoming).unwrap(), b"candidate");
}

#[test]
fn another_update_holds_the_same_installation_lock_until_exit() {
    let (_scratch, installation) = linux_runtime(Layout::LinuxArchive);
    let first = install_lock(&installation.root).unwrap().unwrap();
    assert!(install_lock(&installation.root).unwrap().is_none());
    drop(first);
    assert!(install_lock(&installation.root).unwrap().is_some());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires a previously downloaded v0.16.0 macOS ARM64 release ZIP"]
fn authentic_macos_release_stages_its_signed_bundle_beside_an_isolated_installation() {
    let archive = PathBuf::from(
        std::env::var_os("MULTICAD_TEST_MAC_UPDATE_ZIP").expect("path to v0.16.0 ZIP"),
    );
    let checksum = "f42bc65b2779dbb896df520a6371f819ae0502af242ba0d84cf2de6721470ef9";
    let scratch = tempfile::tempdir().unwrap();
    let old = scratch.path().join("Existing MultiCAD.app");
    let old_file = Layout::MacBundle.executable(&old);
    fs::create_dir_all(old_file.parent().unwrap()).unwrap();
    fs::write(&old_file, "test original, never executed").unwrap();
    let installation = Installation {
        layout: Layout::MacBundle,
        root: old.clone(),
    };
    let update = prepare(&installation, &archive, "0.16.0", checksum, Some(COMMIT)).unwrap();
    let incoming = update.stage.path().join(INCOMING);
    assert_eq!(update.stage.path().parent(), old.parent());
    verify_macos_bundle(&incoming).unwrap();
    let executable = Layout::MacBundle.executable(&incoming);
    assert_ne!(sha256(&executable).unwrap(), sha256(&old_file).unwrap());
    assert_eq!(
        fs::read(&old_file).unwrap(),
        b"test original, never executed"
    );
    assert!(
        incoming
            .join("Contents/Resources/library/library.json")
            .is_file()
    );
    assert!(
        incoming
            .join("Contents/Resources/examples/examples.json")
            .is_file()
    );
}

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
    (
        scratch,
        Installation {
            layout,
            root,
            brand: Brand::Legacy,
        },
    )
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
        for brand in [Brand::Legacy, Brand::ToskCad] {
            check_staged_candidate(layout, brand);
        }
    }
}

fn check_staged_candidate(layout: Layout, brand: Brand) {
    let (scratch, current) = linux_runtime(layout);
    let executable = layout.executable(&current.root, brand);
    if brand == Brand::ToskCad {
        fs::rename(current.executable(), &executable).unwrap();
        fs::write(current.executable(), "unrelated file").unwrap();
        assert!(archive::check_owned_tree(&current.root, layout, brand).is_err());
        fs::write(current.executable(), LINUX_LAUNCHER).unwrap();
    }
    fs::write(
        current.root.join(format!("{}.desktop", brand.stem())),
        "launcher",
    )
    .unwrap();
    let icons = current.root.join("share/icons/hicolor/512x512/mimetypes");
    fs::create_dir_all(&icons).unwrap();
    for icon in [
        "application-x-toskcad-project.png",
        "toskcad-dxf.png",
        "toskcad-step.png",
        "toskcad-3mf.png",
        "toskcad-obj.png",
    ] {
        fs::write(icons.join(icon), b"document icon").unwrap();
    }
    let unrelated = icons.join("toskcad-extra.png");
    fs::write(&unrelated, b"user file").unwrap();
    assert!(archive::check_owned_tree(&current.root, layout, brand).is_err());
    fs::remove_file(unrelated).unwrap();
    let build = BuildInfo {
        version: "1.0.0",
        target_os: "linux",
        target_arch: if layout == Layout::LinuxArchive {
            "x86_64"
        } else {
            "aarch64"
        },
        commit: Some(COMMIT),
        ..BuildInfo::current()
    };
    let installation = Installation::detect_build(&executable, build).unwrap();
    assert_eq!(installation.brand, brand);
    assert_eq!(installation.layout, layout);
    let other_linux_layout = if layout == Layout::LinuxArchive {
        Layout::LinuxArm64Archive
    } else {
        Layout::LinuxArchive
    };
    assert!(
        validate_installation(
            other_linux_layout,
            brand,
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
        ("toskcad", b"new executable"),
        ("resources/library/library.json", b"{}"),
        ("resources/examples/examples.json", b"{}"),
    ] {
        zip.start_file(
            format!("toskcad-2.0.0-{}/{name}", layout.target()),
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
    assert_eq!(update.plan.original_brand, brand);
    let candidate = update.stage.path().join(INCOMING);
    assert_eq!(
        fs::read(installation.executable()).unwrap(),
        b"old executable"
    );
    assert_eq!(
        fs::read(candidate.join("toskcad")).unwrap(),
        b"new executable"
    );
    let backup = update.stage.path().join(BACKUP);
    replace_and_launch(
        &installation.root,
        &candidate,
        &backup,
        |old| {
            check_hash(
                &layout.executable(old, update.plan.original_brand),
                &update.plan.original_sha256,
            )
        },
        || {
            assert_eq!(
                fs::read(layout.executable(&installation.root, Brand::ToskCad)).unwrap(),
                b"new executable"
            );
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        fs::read(backup.join(brand.stem())).unwrap(),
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
#[ignore = "requires a downloaded ToskCAD macOS ARM64 release ZIP and verified release metadata"]
fn authentic_macos_release_stages_its_signed_bundle_beside_an_isolated_installation() {
    let archive = PathBuf::from(std::env::var_os("TOSKCAD_TEST_MAC_UPDATE_ZIP").unwrap());
    let checksum = std::env::var("TOSKCAD_TEST_MAC_UPDATE_SHA256").unwrap();
    let version = std::env::var("TOSKCAD_TEST_MAC_UPDATE_VERSION").unwrap();
    let commit = std::env::var("TOSKCAD_TEST_MAC_UPDATE_COMMIT").unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let old = scratch.path().join("Existing MultiCAD.app");
    let old_file = Layout::MacBundle.executable(&old, Brand::Legacy);
    fs::create_dir_all(old_file.parent().unwrap()).unwrap();
    fs::write(&old_file, "test original, never executed").unwrap();
    let installation = Installation {
        layout: Layout::MacBundle,
        brand: Brand::Legacy,
        root: old.clone(),
    };
    let update = prepare(&installation, &archive, &version, &checksum, Some(&commit)).unwrap();
    let incoming = update.stage.path().join(INCOMING);
    assert_eq!(update.stage.path().parent(), old.parent());
    verify_macos_bundle(&incoming).unwrap();
    let executable = Layout::MacBundle.executable(&incoming, Brand::ToskCad);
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

#[test]
fn package_manager_locations_are_excluded_from_directory_replacement() {
    for directory in ["/usr/lib/toskcad", "/opt/toskcad/bin"] {
        assert!(system_package(Path::new(directory)));
    }
    for directory in ["/usr/lib/toskcad-custom", "/home/alex/toskcad"] {
        assert!(!system_package(Path::new(directory)));
    }
}

#[test]
fn mac_installation_requires_matching_executable_and_bundle_identity() {
    let scratch = tempfile::tempdir().unwrap();
    let bundle = scratch.path().join("Custom name.app");
    let contents = bundle.join("Contents");
    fs::create_dir_all(contents.join("MacOS")).unwrap();
    for folder in ["examples", "library"] {
        let directory = contents.join("Resources").join(folder);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{folder}.json")), "{}").unwrap();
    }
    let build = BuildInfo {
        version: "2.0.0",
        target_os: "macos",
        target_arch: "aarch64",
        commit: Some(COMMIT),
        ..BuildInfo::current()
    };
    for brand in [Brand::Legacy, Brand::ToskCad] {
        let stem = brand.stem();
        let executable = Layout::MacBundle.executable(&bundle, brand);
        fs::write(&executable, "runtime").unwrap();
        fs::write(
            contents.join("Info.plist"),
            format!(
                "<key>CFBundleIdentifier</key><string>de.tokenet.{stem}</string>\
             <key>CFBundleExecutable</key><string>{stem}</string>\
             <key>CFBundleShortVersionString</key><string>2.0.0</string>"
            ),
        )
        .unwrap();
        let detected = Installation::detect_build(&executable, build).unwrap();
        assert_eq!(detected.brand, brand);
        assert_eq!(detected.layout, Layout::MacBundle);
    }
    // A compatibility launcher is not the bundle's primary executable.
    let alias = Layout::MacBundle.executable(&bundle, Brand::Legacy);
    assert!(Installation::detect_build(&alias, build).is_none());
}

#[test]
fn windows_archive_and_its_compatibility_copy_are_one_installation() {
    let (_scratch, current) = linux_runtime(Layout::WindowsArchive);
    let canonical = current.layout.executable(&current.root, Brand::ToskCad);
    let alias = current.executable();
    fs::rename(current.root.join("multicad"), &alias).unwrap();
    let build = BuildInfo {
        version: "1.0.0",
        commit: Some(COMMIT),
        target_os: "windows",
        target_arch: "x86_64",
        ..BuildInfo::current()
    };
    let legacy = Installation::detect_build(&alias, build).unwrap();
    legacy.check_can_replace().unwrap();
    fs::copy(&alias, &canonical).unwrap();
    for executable in [&canonical, &alias] {
        let installation = Installation::detect_build(executable, build).unwrap();
        assert_eq!(installation.format(), PackageFormat::Archive);
        assert_eq!(installation.root, legacy.root);
        installation.check_can_replace().unwrap();
    }
    fs::write(&alias, "foreign executable").unwrap();
    assert!(legacy.check_can_replace().is_err());
}

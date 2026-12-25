use super::*;
use serde_json::{Value, json};
use std::{fs, io::Cursor};

const PACKAGE: &[u8] = b"fixture for the published Windows standalone package";

fn package_hash() -> String {
    format!("{:x}", Sha256::digest(PACKAGE))
}

fn asset(name: &str, size: u64) -> Value {
    json!({
        "name": name,
        "size": size,
        "state": "uploaded",
        "browser_download_url": format!("https://github.com/KellerTobias/toskcad/releases/download/v1.10.0/{name}"),
    })
}

fn release() -> Value {
    let mut assets = Vec::new();
    for package in [
        Package::MacosArm64,
        Package::LinuxX64,
        Package::WindowsX64Zip,
        Package::WindowsX64Exe,
        Package::LinuxArm64,
    ] {
        let filename = package.filename(&Version::new(1, 10, 0));
        let mut payload = asset(&filename, PACKAGE.len() as u64);
        payload["digest"] = json!(format!("sha256:{}", package_hash()));
        assets.push(payload);
        assets.push(asset(&format!("{filename}.sha256"), 120));
    }
    json!({
        "tag_name": "v1.10.0",
        "draft": false,
        "prerelease": false,
        "published_at": "2026-12-04T10:00:00Z",
        "assets": assets,
    })
}

fn pick(release: Value, version: &str, package: Package) -> Result<Option<Offer>, String> {
    select_offer(
        serde_json::from_value(release).unwrap(),
        &Version::parse(version).unwrap(),
        package,
    )
}

#[test]
fn chooses_only_the_exact_normal_release_for_each_installed_format() {
    for (package, suffix) in [
        (Package::LinuxX64, "linux-x64.zip"),
        (Package::LinuxArm64, "linux-arm64.zip"),
        (Package::WindowsX64Zip, "windows-x64.zip"),
        (Package::WindowsX64Exe, "windows-x64.exe"),
        (Package::MacosArm64, "macos-arm64.zip"),
    ] {
        let offer = pick(release(), "1.9.4", package).unwrap().unwrap();
        assert_eq!(offer.version, "1.10.0");
        assert_eq!(offer.filename, format!("toskcad-1.10.0-{suffix}"));
        assert_eq!(offer.size, PACKAGE.len() as u64);
        assert_eq!(offer.checksum_url, format!("{}.sha256", offer.package_url));
    }
    for version in ["1.10.0", "1.10.0+build", "2.0.0"] {
        assert!(
            pick(release(), version, Package::WindowsX64Exe)
                .unwrap()
                .is_none()
        );
    }
    assert!(
        pick(release(), "1.10.0-rc.2", Package::WindowsX64Exe)
            .unwrap()
            .is_some()
    );
    for (field, value) in [
        ("draft", json!(true)),
        ("prerelease", json!(true)),
        ("published_at", Value::Null),
        ("tag_name", json!("v2.0.0-rc.1")),
        ("tag_name", json!("release-1")),
    ] {
        let mut data = release();
        data[field] = value;
        assert!(pick(data, "1.0.0", Package::LinuxX64).unwrap().is_none());
    }
}

#[test]
fn incomplete_or_invalid_windows_standalone_assets_do_not_fall_back_to_zip() {
    let mut data = release();
    data["assets"]
        .as_array_mut()
        .unwrap()
        .retain(|asset| asset["name"] != "toskcad-1.10.0-windows-x64.exe.sha256");
    assert!(
        pick(data, "1.0.0", Package::WindowsX64Exe)
            .unwrap()
            .is_none()
    );
    for value in [json!(0), json!(PACKAGE_BYTES + 1)] {
        let mut data = release();
        data["assets"][6]["size"] = value;
        assert!(pick(data, "1.0.0", Package::WindowsX64Exe).is_err());
    }
    let mut duplicate = release();
    let duplicate_asset = duplicate["assets"][6].clone();
    duplicate["assets"]
        .as_array_mut()
        .unwrap()
        .push(duplicate_asset);
    assert!(pick(duplicate, "1.0.0", Package::WindowsX64Exe).is_err());
}

#[test]
fn refuses_downloads_and_redirects_outside_the_expected_release_hosts() {
    let tag = "v1.10.0";
    let file = "toskcad-1.10.0-linux-x64.zip";
    let path = format!("releases/download/{tag}/{file}");
    let same_repo = format!("https://github.com/Kellertobias/toskcad/{path}");
    assert!(browser_url(&same_repo, tag, file).is_ok());
    for wrong in [
        format!("https://github.com/other/TOSKCAD/{path}"),
        format!("https://github.com/kellertobias/TOSKCAD/{path}?token=bogus"),
        format!("https://github.com@other.example/kellertobias/TOSKCAD/{path}"),
        format!("https://github.com/kellertobias/TOSKCAD/{path}#other"),
        same_repo.replace("v1.10.0", "v1.9.0"),
    ] {
        assert!(browser_url(&wrong, tag, file).is_err(), "{wrong}");
    }
    assert!(allowed_asset_redirect(
        "https://release-assets.githubusercontent.com/github-production-release-asset/42?sig=example"
    ));
    assert!(allowed_asset_redirect(
        "https://objects.githubusercontent.com/github-production-release-asset/42"
    ));
    for wrong in [
        "http://objects.githubusercontent.com/asset",
        "https://objects.githubusercontent.com.other.example/asset",
        "https://other.example/objects.githubusercontent.com/asset",
        "https://fake@objects.githubusercontent.com/asset",
        "https://objects.githubusercontent.com:443/asset",
        "//objects.githubusercontent.com/asset",
    ] {
        assert!(!allowed_asset_redirect(wrong), "{wrong}");
    }
}

#[test]
fn downloads_the_sidecar_before_streaming_and_publishing_the_verified_asset() {
    let offer = pick(release(), "1.8.0", Package::WindowsX64Exe)
        .unwrap()
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join(&offer.filename);
    let mut requests = Vec::new();
    let mut progress = Vec::new();
    let result = download_with(
        &offer,
        &target,
        |read, size| {
            assert!(!target.exists());
            progress.push((read, size));
        },
        |url, timeout| {
            requests.push((url.to_owned(), timeout));
            match requests.len() {
                1 => Ok(Cursor::new(
                    format!("{}  {}\r\n", package_hash(), offer.filename).into_bytes(),
                )),
                2 => Ok(Cursor::new(PACKAGE.to_vec())),
                _ => panic!("unexpected extra request"),
            }
        },
    )
    .unwrap();
    let bytes = PACKAGE.len() as u64;
    assert_eq!(
        requests,
        [
            (offer.checksum_url, LOOKUP_TIMEOUT),
            (offer.package_url, DOWNLOAD_TIMEOUT)
        ]
    );
    assert_eq!(progress, [(0, bytes), (bytes, bytes)]);
    assert_eq!(result, package_hash());
    assert_eq!(fs::read(&target).unwrap(), PACKAGE);
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[test]
fn damaged_download_and_wrong_asset_checksum_leave_no_installable_file() {
    let offer = pick(release(), "1.8.0", Package::WindowsX64Exe)
        .unwrap()
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let target = directory.path().join(&offer.filename);
    for wrong_sidecar in [
        format!("{}  wrong-file.zip\n", package_hash()),
        format!("{}  {}\n", "0".repeat(64), offer.filename),
        format!("{}  {}\nsurplus\n", package_hash(), offer.filename),
    ] {
        assert!(
            download_with(
                &offer,
                &target,
                |_, _| {},
                |url, _| {
                    assert_eq!(url, offer.checksum_url);
                    Ok(Cursor::new(wrong_sidecar.as_bytes()))
                }
            )
            .is_err()
        );
        assert!(!target.exists());
    }
    for damaged in [
        vec![b'x'; PACKAGE.len()],
        PACKAGE[..PACKAGE.len() - 1].to_vec(),
        vec![b'x'; PACKAGE.len() + 1],
    ] {
        assert!(
            store_verified(
                Cursor::new(damaged),
                offer.size,
                &package_hash(),
                &target,
                |_, _| {}
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }
    fs::write(&target, b"existing files always win").unwrap();
    assert!(store_verified(PACKAGE, offer.size, &package_hash(), &target, |_, _| {}).is_err());
    assert_eq!(fs::read(target).unwrap(), b"existing files always win");
}

#[test]
fn canonical_runtime_is_independent_of_old_updater_assets_and_debian_packages() {
    let mut data = release();
    let assets = data["assets"].as_array_mut().unwrap();
    for filename in ["multicad-1.10.0-linux-x64.zip", "toskcad_1.10.0_amd64.deb"] {
        assets.push(asset(filename, 123));
        assets.push(asset(&format!("{filename}.sha256"), 123));
    }
    let offer = pick(data.clone(), "1.0.0", Package::LinuxX64)
        .unwrap()
        .unwrap();
    assert_eq!(offer.filename, "toskcad-1.10.0-linux-x64.zip");
    data["assets"]
        .as_array_mut()
        .unwrap()
        .retain(|asset| asset["name"] != "toskcad-1.10.0-linux-x64.zip");
    assert!(pick(data, "1.0.0", Package::LinuxX64).unwrap().is_none());
}

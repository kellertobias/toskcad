use super::{INCOMING, Layout, check_hash, read_small, validate_identity};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
};
use zip::ZipArchive;
mod owned;
pub(super) use owned::check_owned_tree;

const MAX_FILES: usize = 16_384;
const MAX_EXPANDED_BYTES: u64 = 2 * 1024 * 1024 * 1024;

pub(super) fn stage(
    downloaded: &Path,
    staging: &Path,
    layout: Layout,
    version: &str,
    checksum: &str,
    commit: Option<&str>,
) -> Result<(), String> {
    let archive_file = staging.join("release.zip");
    fs::copy(downloaded, &archive_file).map_err(|error| error.to_string())?;
    check_hash(&archive_file, checksum)?;
    let mut zip = ZipArchive::new(File::open(&archive_file).map_err(|error| error.to_string())?)
        .map_err(|error| format!("Cannot open the update archive: {error}"))?;
    let stem = format!("multicad-{version}-{}", layout.target());
    let mac = layout == Layout::MacBundle;
    let members = contents(&mut zip, &stem, mac)?;
    let extracted = staging.join("extracted");
    fs::create_dir(&extracted).map_err(|error| error.to_string())?;
    if mac && cfg!(target_os = "macos") {
        let output = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(archive_file)
            .arg(&extracted)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "macOS could not unpack the update: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    } else {
        extract(&mut zip, &extracted, members)?;
    }

    let staged_root = extracted.join(&stem);
    validate_identity(&staged_root, layout, version, commit)?;
    let payload = if mac {
        staged_root.join("MultiCAD.app")
    } else {
        staged_root
    };
    fs::rename(payload, staging.join(INCOMING))
        .map_err(|error| format!("Cannot stage the extracted update: {error}"))?;
    Ok(())
}

#[derive(Debug)]
struct Member {
    index: usize,
    path: PathBuf,
    is_dir: bool,
    mode: u32,
    size: u64,
}

fn contents(
    zip: &mut ZipArchive<File>,
    expected_root: &str,
    mac: bool,
) -> Result<Vec<Member>, String> {
    if zip.len() > MAX_FILES {
        return Err("The update archive has too many files.".into());
    }
    let mut expanded = 0u64;
    let mut seen = HashSet::new();
    let mut members = Vec::with_capacity(zip.len());
    for index in 0..zip.len() {
        let entry = zip.by_index(index).map_err(|error| error.to_string())?;
        let name = entry.name().replace('\\', "/");
        let is_dir = entry.is_dir();
        let mode = entry.unix_mode().unwrap_or_default();
        match mode & 0o170000 {
            0 => {}
            0o040000 if is_dir => {}
            0o100000 if !is_dir => {}
            _ => {
                return Err(format!(
                    "The update archive contains an unsupported file type: {name}"
                ));
            }
        }
        let name = name.strip_suffix('/').unwrap_or(&name);
        let mut parts = name.split('/');
        if name.len() > 4096 || !parts.clone().all(safe_component) {
            return Err(format!(
                "The update archive contains an unsafe path: {name}"
            ));
        }
        let root = parts.next().unwrap_or_default();
        if !(root == expected_root
            || (mac && root == "__MACOSX" && parts.next().is_none_or(|part| part == expected_root)))
        {
            return Err(format!(
                "The update archive contains a file outside the release: {name}"
            ));
        }
        if !seen.insert(name.to_lowercase()) {
            return Err(format!(
                "The update archive contains duplicate paths: {name}"
            ));
        }
        let size = entry.size();
        if is_dir && size != 0 {
            return Err(format!(
                "The update archive folder contains unexpected data: {name}"
            ));
        }
        expanded = expanded
            .checked_add(size)
            .filter(|bytes| *bytes <= MAX_EXPANDED_BYTES)
            .ok_or("The expanded update archive exceeds its size limit.")?;
        members.push(Member {
            index,
            path: PathBuf::from(name),
            is_dir,
            mode,
            size,
        });
    }
    Ok(members)
}

fn safe_component(part: &str) -> bool {
    !part.is_empty()
        && !part.ends_with(['.', ' '])
        && !part.contains([':', '<', '>', '|', '"', '?', '*'])
        && !part.chars().any(char::is_control)
        && !reserved_device(part)
}

fn reserved_device(part: &str) -> bool {
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    matches!(
        stem.as_str(),
        "AUX" | "CON" | "NUL" | "PRN" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|number| {
            matches!(
                number,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
}

fn extract(
    zip: &mut ZipArchive<File>,
    destination: &Path,
    members: Vec<Member>,
) -> Result<(), String> {
    for member in members {
        let path = destination.join(&member.path);
        if member.is_dir {
            fs::create_dir_all(path).map_err(|error| error.to_string())?;
            continue;
        }
        fs::create_dir_all(
            path.parent()
                .ok_or("The update archive has an invalid folder.")?,
        )
        .map_err(|error| error.to_string())?;
        let mut destination = File::create_new(&path).map_err(|error| error.to_string())?;
        let entry = zip
            .by_index(member.index)
            .map_err(|error| error.to_string())?;
        let copied = io::copy(&mut entry.take(member.size + 1), &mut destination)
            .map_err(|error| error.to_string())?;
        if copied != member.size {
            return Err(format!(
                "The update archive entry has the wrong size: {}",
                member.path.display()
            ));
        }
        if member.mode & 0o111 != 0 {
            preserve_executable_mode(&destination)?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn preserve_executable_mode(file: &File) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o755))
        .map_err(|error| error.to_string())
}

#[cfg(not(unix))]
fn preserve_executable_mode(_file: &File) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn archive(scratch: &Path, entries: &[(&str, &[u8])]) -> ZipArchive<File> {
        let path = scratch.join("sample.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in entries {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        ZipArchive::new(File::open(&path).unwrap()).unwrap()
    }

    #[test]
    fn rejects_escape_device_alternate_stream_duplicate_and_foreign_paths() {
        let scratch = tempfile::tempdir().unwrap();
        for name in [
            "release/../outside",
            "release/..\\outside",
            "release/aux.txt",
            "release/foo:payload",
            "release/dot./file",
            "/release/file",
            "foreign/file",
        ] {
            let mut input = archive(scratch.path(), &[(name, b"wrong")]);
            assert!(contents(&mut input, "release", false).is_err(), "{name}");
        }
        let mut duplicate = archive(
            scratch.path(),
            &[("release/item", b"first"), ("release/ITEM", b"second")],
        );
        assert!(
            contents(&mut duplicate, "release", false)
                .unwrap_err()
                .contains("duplicate")
        );
    }

    #[test]
    fn normalizes_windows_zip_separators_and_refuses_archive_symlink() {
        let scratch = tempfile::tempdir().unwrap();
        let mut input = archive(scratch.path(), &[("release\\nested\\asset", b"package")]);
        let members = contents(&mut input, "release", false).unwrap();
        let target = scratch.path().join("unpacked");
        extract(&mut input, &target, members).unwrap();
        assert_eq!(
            fs::read(target.join("release/nested/asset")).unwrap(),
            b"package"
        );

        let path = scratch.path().join("symlink.zip");
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        writer
            .add_symlink("release/symlink", "/outside", SimpleFileOptions::default())
            .unwrap();
        writer.finish().unwrap();
        let mut link = ZipArchive::new(File::open(path).unwrap()).unwrap();
        assert!(
            contents(&mut link, "release", false)
                .unwrap_err()
                .contains("unsupported file type")
        );
    }
}

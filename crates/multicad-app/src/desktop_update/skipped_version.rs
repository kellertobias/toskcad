use semver::Version;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

const MAX_BYTES: u64 = 256;

pub fn matches(path: &Path, offered: &str) -> bool {
    written_version(path)
        .and_then(|current| {
            Version::parse(offered)
                .ok()
                .map(|offered| current == offered)
        })
        .unwrap_or(false)
}

fn written_version(path: &Path) -> Option<Version> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() > MAX_BYTES {
        return None;
    }
    let mut text = String::new();
    File::open(path)
        .ok()?
        .take(MAX_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    Version::parse(text.trim()).ok()
}

pub fn save(path: &Path, offered: &str) -> io::Result<()> {
    let offered = Version::parse(offered).map_err(io::Error::other)?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing preference folder"))?;
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("Missing preference name"))?;
    let mut lock_name = name.to_os_string();
    lock_name.push(".lock");
    fs::create_dir_all(parent)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(parent.join(lock_name))?;
    lock.lock()?;
    // An older offer in another running copy cannot displace a newer choice.
    if written_version(path).is_some_and(|previous| previous >= offered) {
        return Ok(());
    }
    let mut pending = tempfile::NamedTempFile::new_in(parent)?;
    writeln!(pending, "{offered}")?;
    pending.as_file().sync_all()?;
    pending.persist(path)?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissal_persists_for_exact_version_and_does_not_hide_follow_up_releases() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("preferences/skipped-update-version");
        assert!(!matches(&path, "1.10.0"));
        save(&path, "1.10.0").unwrap();
        assert!(matches(&path, "1.10.0"));
        assert!(!matches(&path, "1.10.1"));
        save(&path, "1.9.9").unwrap();
        assert!(matches(&path, "1.10.0"));
        save(&path, "1.10.1").unwrap();
        assert!(matches(&path, "1.10.1"));
        assert!(!matches(&path, "1.10.0"));
    }

    #[test]
    fn corrupt_state_does_not_hide_an_update() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("skipped-update-version");
        fs::write(&path, b"1.10.0\nulterior").unwrap();
        assert!(!matches(&path, "1.10.0"));
        save(&path, "1.10.0").unwrap();
        assert!(matches(&path, "1.10.0"));
    }
}

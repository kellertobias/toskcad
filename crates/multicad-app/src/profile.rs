// SPDX-License-Identifier: GPL-3.0-or-later

//! One-time desktop profile import. Headless file and MCP commands do not
//! start a desktop session and must not change user settings.
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind, Write},
    path::{Path, PathBuf},
};

const MARKER: &str = ".profile-migration-v1";

pub(crate) fn migrate(directory: Option<PathBuf>) -> Result<(), String> {
    let Some(target) = directory.filter(|p| p.is_absolute()) else {
        return Ok(());
    };
    import(&target.with_file_name("MultiCAD"), &target).map_err(|error| {
        format!(
            "Could not import the previous profile into {}. Original files are unchanged. Check folder permissions and free space, then reopen ToskCAD. {error}",
            target.display()
        )
    })
}

// Do not import data through links, including Windows directory junctions.
fn metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    meta.is_symlink()
}

fn import(source: &Path, target: &Path) -> io::Result<()> {
    if !metadata(source)?.is_some_and(|meta| meta.is_dir() && !linked(&meta)) {
        return Ok(());
    }
    if let Some(meta) = metadata(target)? {
        if linked(&meta) || !meta.is_dir() {
            return Err(io::Error::other("Expected a local ToskCAD profile folder"));
        }
    } else {
        fs::create_dir_all(target)?;
    }

    // Serialize concurrent first launches. Empty indicates an interruption.
    // Once complete, deleting a file (especially the MCP opt-in) is final.
    let marker = target.join(MARKER);
    if let Some(meta) = metadata(&marker)? {
        if linked(&meta) || !meta.is_file() {
            return Err(io::Error::other("Unexpected profile migration marker"));
        }
        if meta.len() != 0 {
            return Ok(());
        }
    }
    let mut lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(marker)?;
    lock.lock()?;
    if lock.metadata()?.len() != 0 {
        return Ok(());
    }

    // The local opt-in may follow an upgrade, never override an existing
    // profile's choice. On Windows the cache can predate desktop startup.
    let mut empty = true;
    for entry in fs::read_dir(target)? {
        let name = entry?.file_name();
        if name != MARKER && name != "drawing-previews" {
            empty = false;
            break;
        }
    }
    if empty {
        let opt_in = source.join("mcp-startup");
        if metadata(&opt_in)?.is_some_and(|m| m.is_file() && !linked(&m)) {
            copy_entry(&opt_in, &target.join("mcp-startup"), false)?;
        }
    }
    for name in [
        "preferences.json",
        "recent-projects.json",
        "library",
        "recovery",
        "skipped-update-version",
        "Script Workspaces",
        "MCP Exports",
        multicad_ui::examples::COPIES_FOLDER,
    ] {
        copy_entry(&source.join(name), &target.join(name), name == "recovery")?;
    }
    lock.write_all(b"1")?;
    lock.sync_all()
}

fn copy_entry(source: &Path, target: &Path, recovery: bool) -> io::Result<()> {
    let Some(meta) = metadata(source)? else {
        return Ok(());
    };
    if linked(&meta) {
        return Ok(());
    }
    let existing = metadata(target)?;
    if meta.is_dir() {
        if let Some(meta) = existing {
            if linked(&meta) || !meta.is_dir() {
                return Ok(());
            }
        } else {
            fs::create_dir(target)?;
        }
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            let mut name = entry.file_name();
            if name == ".library.json.lock" {
                continue;
            }
            if recovery {
                let text = name.to_string_lossy();
                if let Some(id) = text.strip_suffix(".recovery.multicad") {
                    name = format!("{id}.recovery.tcd").into();
                } else if !text.ends_with(".recovery.tcd") {
                    continue;
                }
            }
            copy_entry(&entry.path(), &target.join(name), false)?;
        }
    } else if meta.is_file() && existing.is_none() {
        // Publish only complete copies and never replace a newer file, even
        // if another process created it while the copy was in progress.
        let mut file = tempfile::NamedTempFile::new_in(target.parent().expect("profile subpath"))?;
        io::copy(&mut File::open(source)?, file.as_file_mut())?;
        file.as_file().sync_all()?;
        if let Err(error) = file.persist_noclobber(target)
            && error.error.kind() != ErrorKind::AlreadyExists
        {
            return Err(error.error);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        files::ProjectStore, preferences::PreferenceFileStore, recent_projects::RecentFileStore,
    };
    use multicad_core::{document::Document, project_file::ProjectFile};
    use multicad_ui::{
        preferences::{PreferenceStore, Preferences},
        recent_projects::{RecentProject, RecentStore},
        registry::Registry,
        storage::DocumentStorage,
    };

    #[test]
    fn imports_once_preserving_preferences_recents_recovery_and_mcp() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("MultiCAD");
        let new = temp.path().join("ToskCAD");
        let mut settings = Preferences::defaults(&Registry::default());
        settings.drawing_blueprint = true;
        PreferenceFileStore::new(old.join("preferences.json"))
            .save(&settings)
            .unwrap();
        let project = RecentProject {
            path: temp.path().join("Cabinet.multicad"),
            title: "Cabinet".into(),
            last_opened_unix_ms: 10,
            view: None,
        };
        RecentFileStore::new(old.join("recent-projects.json"))
            .record(&project)
            .unwrap();
        for name in ["preferences.json", "recent-projects.json"] {
            let path = old.join(name);
            let current = fs::read_to_string(&path).unwrap();
            assert!(current.contains("toskcad."));
            fs::write(path, current.replace("toskcad.", "multicad.")).unwrap();
        }
        fs::write(old.join("mcp-startup"), b"enabled\n").unwrap();
        fs::create_dir(old.join("library")).unwrap();
        fs::write(old.join("library/library.json"), b"index").unwrap();
        let mut store = ProjectStore::new(old.join("recovery"));
        let file = ProjectFile::new(Document::new("Recover me").unwrap()).unwrap();
        let id = store
            .write_recovery(&file, 3, Some(&project.path))
            .unwrap()
            .info
            .id;
        let legacy = old.join(format!("recovery/{id}.recovery.multicad"));
        fs::rename(old.join(format!("recovery/{id}.recovery.tcd")), &legacy).unwrap();
        assert_eq!(
            store.restore_recovery(id).unwrap().file.document,
            file.document
        );

        migrate(Some(new.clone())).unwrap();
        assert_eq!(
            PreferenceFileStore::new(new.join("preferences.json"))
                .load()
                .unwrap(),
            Some(settings)
        );
        assert_eq!(
            RecentFileStore::new(new.join("recent-projects.json"))
                .load()
                .unwrap(),
            vec![project]
        );
        assert_eq!(fs::read(new.join("mcp-startup")).unwrap(), b"enabled\n");
        assert_eq!(
            fs::read(new.join("library/library.json")).unwrap(),
            b"index"
        );
        assert!(legacy.exists());
        assert!(new.join(format!("recovery/{id}.recovery.tcd")).is_file());
        let mut imported = ProjectStore::new(new.join("recovery"));
        assert_eq!(imported.recoveries().unwrap().entries.len(), 1);
        assert_eq!(
            imported.restore_recovery(id).unwrap().file.document,
            file.document
        );
        fs::remove_file(new.join("mcp-startup")).unwrap();
        fs::remove_file(new.join("recent-projects.json")).unwrap();
        migrate(Some(new.clone())).unwrap();
        assert!(!new.join("mcp-startup").exists());
        assert!(!new.join("recent-projects.json").exists());
    }

    #[test]
    fn interrupted_import_fills_gaps_without_overwriting_existing_data_or_enabling_mcp() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("MultiCAD");
        let new = temp.path().join("ToskCAD");
        fs::create_dir_all(old.join("Script Workspaces/fixture")).unwrap();
        fs::write(old.join("Script Workspaces/fixture/model.rs"), b"source").unwrap();
        fs::write(old.join("preferences.json"), b"before").unwrap();
        fs::write(old.join("mcp-startup"), b"enabled\n").unwrap();
        fs::create_dir(&new).unwrap();
        File::create(new.join(MARKER)).unwrap();
        fs::write(new.join("preferences.json"), b"after").unwrap();

        import(&old, &new).unwrap();
        assert_eq!(fs::read(new.join("preferences.json")).unwrap(), b"after");
        assert_eq!(
            fs::read(new.join("Script Workspaces/fixture/model.rs")).unwrap(),
            b"source"
        );
        assert!(!new.join("mcp-startup").exists());
    }

    #[cfg(unix)]
    #[test]
    fn import_does_not_follow_links_on_either_side() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("MultiCAD");
        let new = temp.path().join("ToskCAD");
        let external = temp.path().join("external");
        fs::create_dir_all(old.join("library")).unwrap();
        fs::create_dir(&external).unwrap();
        fs::write(old.join("library/library.json"), b"index").unwrap();
        fs::write(external.join("marker"), b"enabled\n").unwrap();
        symlink(external.join("marker"), old.join("mcp-startup")).unwrap();
        symlink(&external, old.join("Script Workspaces")).unwrap();
        import(&old, &new).unwrap();
        assert!(!new.join("mcp-startup").exists());
        assert!(!new.join("Script Workspaces").exists());
        let other = temp.path().join("other");
        fs::create_dir(&other).unwrap();
        symlink(&external, other.join("library")).unwrap();
        import(&old, &other).unwrap();
        assert!(!external.join("library.json").exists());
    }
}

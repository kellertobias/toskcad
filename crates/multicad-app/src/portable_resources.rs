//! Resources embedded by the standalone package builder.
//!
//! Project readers use file paths for native references and editable copies.
//! Extract only their resource trees into a fresh user temporary directory.
//! Notice text can be read directly from the executable.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

#[cfg(multicad_embedded_resources)]
use std::{
    fs::{self, File},
    io::{self, Write},
};

#[cfg(multicad_embedded_resources)]
static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/portable_resources.rs"));

#[cfg(not(multicad_embedded_resources))]
static FILES: &[(&str, &[u8])] = &[];

static ROOT: OnceLock<PathBuf> = OnceLock::new();

pub struct Runtime {
    #[cfg(multicad_embedded_resources)]
    _directory: tempfile::TempDir,
}

pub const fn embedded() -> bool {
    cfg!(multicad_embedded_resources)
}

pub fn files() -> &'static [(&'static str, &'static [u8])] {
    FILES
}

pub fn activate() -> Result<Runtime, String> {
    #[cfg(multicad_embedded_resources)]
    {
        let directory = materialize(FILES).map_err(|error| {
            format!("Could not open embedded Library and examples in the temporary folder: {error}")
        })?;
        let path = directory.path();
        ROOT.set(path.to_path_buf())
            .map_err(|_| "Embedded resources are already open".to_owned())?;
        multicad_model::project_references::set_embedded_example_dir(path.join("examples"))
            .map_err(|_| "The embedded example directory was already set".to_owned())?;
        Ok(Runtime {
            _directory: directory,
        })
    }
    #[cfg(not(multicad_embedded_resources))]
    Ok(Runtime {})
}

pub fn root() -> Option<&'static Path> {
    ROOT.get().map(PathBuf::as_path)
}

#[cfg(multicad_embedded_resources)]
fn materialize(files: &[(&str, &[u8])]) -> io::Result<tempfile::TempDir> {
    let directory = tempfile::Builder::new().prefix("toskc-embed-").tempdir()?;
    for (name, contents) in files {
        if !name
            .split_once('/')
            .is_some_and(|(directory, _)| matches!(directory, "examples" | "library"))
        {
            continue;
        }
        // Build-time collection emits only regular staged files and portable,
        // relative paths. Each process owns its entire extraction directory.
        let path = directory.path().join(name);
        let parent = path.parent().expect("embedded file has a parent directory");
        fs::create_dir_all(parent)?;
        File::create_new(path)?.write_all(contents)?;
    }
    Ok(directory)
}

#[cfg(all(test, multicad_embedded_resources))]
mod tests {
    use super::*;

    #[test]
    fn embedded_project_trees_are_isolated_and_notices_need_no_disk_copy() {
        let one = materialize(FILES).unwrap();
        let other = materialize(FILES).unwrap();
        assert_ne!(one.path(), other.path());
        let examples = one.path().join("examples");
        let library = one.path().join("library");
        let catalog = multicad_ui::examples::load(&examples).unwrap();
        assert!(
            catalog
                .entries
                .iter()
                .any(|entry| entry.file == "drill-guide.tcd")
        );
        let entries = crate::bundled_library::load(&library).unwrap();
        assert!(!entries.is_empty());
        assert!(entries.iter().all(|entry| entry.problem.is_none()));
        assert!(
            FILES
                .iter()
                .any(|(path, _)| path.starts_with("third-party/"))
        );
        assert!(!one.path().join("third-party").exists());
        let prior = one.path().to_path_buf();
        drop(one);
        assert!(!prior.exists());
        assert!(other.path().join("examples/examples.json").is_file());
    }
}

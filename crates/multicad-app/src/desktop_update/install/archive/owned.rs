//! Recognizes the runtime package's managed files before rotating a whole
//! extracted directory. User projects and extra folders cause a safe refusal.
use super::super::{Brand, LINUX_LAUNCHER, check_hash, sha256};
use super::{Layout, read_small, safe_component};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

const CATALOG_LIMIT: u64 = 1024 * 1024;
const RESOURCE: &str = "resources";

pub(in super::super) fn check_owned_tree(
    root: &Path,
    layout: Layout,
    brand: Brand,
) -> Result<(), String> {
    let mut owned: BTreeSet<PathBuf> = [
        "BUILD-IDENTITY.json",
        "BUILD-IDENTITY.txt",
        "README.txt",
        "resources/LICENSE",
        "resources/examples/examples.json",
        "resources/library/library.json",
        "resources/third-party.json",
    ]
    .into_iter()
    .map(PathBuf::from)
    .collect();
    if matches!(layout, Layout::LinuxArchive | Layout::LinuxArm64Archive) {
        let stem = brand.stem();
        owned.insert(PathBuf::from(format!("{stem}.desktop")));
        owned.insert(PathBuf::from(format!(
            "share/icons/hicolor/512x512/apps/{stem}.png"
        )));
        for icon in [
            "application-x-toskcad-project",
            "toskcad-dxf",
            "toskcad-step",
            "toskcad-3mf",
            "toskcad-obj",
        ] {
            owned.insert(PathBuf::from(format!(
                "share/icons/hicolor/512x512/mimetypes/{icon}.png"
            )));
        }
        owned.insert(PathBuf::from("resources/AppIcon.png"));
        owned.insert(PathBuf::from("share/mime/packages/toskcad.xml"));
        owned.insert(PathBuf::from(stem));
        // The current ZIP also ships a launcher for existing MCP configurations.
        let alias = root.join("multicad");
        if brand == Brand::ToskCad
            && alias.exists()
            && read_small(&alias, LINUX_LAUNCHER.len() as u64)? != LINUX_LAUNCHER
        {
            return Err(unmanaged(&alias));
        }
        owned.insert(PathBuf::from("multicad"));
    } else {
        owned.insert(PathBuf::from("register-tcd.ps1"));
        owned.insert(PathBuf::from("resources/AppIcon.ico"));
        owned.insert(PathBuf::from("toskcad.exe"));
        owned.insert(PathBuf::from("multicad.exe"));
        let canonical = root.join("toskcad.exe");
        let alias = root.join("multicad.exe");
        if canonical.exists() && alias.exists() {
            check_hash(&alias, &sha256(&canonical)?)?;
        }
    }

    let resources = root.join(RESOURCE);
    if !metadata(&resources)?.is_dir() {
        return Err(unmanaged(&resources));
    }
    let library = resources.join("library");
    let examples = resources.join("examples");
    if !metadata(&library)?.is_dir() || !metadata(&examples)?.is_dir() {
        return Err(unmanaged(&resources));
    }
    let library_index: LibraryContents =
        serde_json::from_slice(&read_small(&library.join("library.json"), CATALOG_LIMIT)?)
            .map_err(|error| error.to_string())?;
    for path in library_index
        .entries
        .into_iter()
        .map(|entry| entry.file)
        .chain(library_index.requires)
    {
        add_catalog_path(&mut owned, "resources/library", &path)?;
    }
    let examples_index = multicad_ui::examples::parse_manifest(&read_small(
        &examples.join("examples.json"),
        CATALOG_LIMIT,
    )?)?;
    for path in examples_index
        .into_iter()
        .flat_map(|entry| std::iter::once(entry.file).chain(entry.requires))
    {
        add_catalog_path(&mut owned, "resources/examples", &path)?;
    }
    let vendor_index: Vec<Dependency> = serde_json::from_slice(&read_small(
        &resources.join("third-party.json"),
        CATALOG_LIMIT,
    )?)
    .map_err(|error| error.to_string())?;
    let vendors = vendor_index
        .into_iter()
        .map(|entry| format!("{}-{}", entry.name, entry.version))
        .collect();
    let notices = Path::new("resources/third-party");
    if root.join(notices).exists() {
        add_notices(root, notices, &vendors, &mut owned, 0)?;
    }
    check_directory(root, Path::new(""), &owned)
}

#[derive(serde::Deserialize)]
struct LibraryContents {
    entries: Vec<LibraryEntry>,
    requires: Vec<String>,
}

#[derive(serde::Deserialize)]
struct LibraryEntry {
    file: String,
}

#[derive(serde::Deserialize)]
struct Dependency {
    name: String,
    version: String,
}

fn add_catalog_path(
    owned: &mut BTreeSet<PathBuf>,
    directory: &str,
    path: &str,
) -> Result<(), String> {
    if !path.contains('\\') && path.split('/').all(safe_component) {
        owned.insert(Path::new(directory).join(path));
        Ok(())
    } else {
        Err("An installed catalog contains an invalid managed path.".into())
    }
}

fn add_notices(
    root: &Path,
    directory: &Path,
    vendors: &BTreeSet<String>,
    owned: &mut BTreeSet<PathBuf>,
    depth: usize,
) -> Result<(), String> {
    if depth > 64 || !metadata(&root.join(directory))?.is_dir() {
        return Err(unmanaged(directory));
    }
    for entry in fs::read_dir(root.join(directory)).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .filter(|name| safe_component(name))
            .ok_or_else(|| unmanaged(&entry.path()))?;
        let relative = directory.join(name);
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            if depth == 0 && name != "bundled-fonts" && !vendors.contains(name) {
                return Err(unmanaged(&relative));
            }
            add_notices(root, &relative, vendors, owned, depth + 1)?;
        } else if depth > 0 && kind.is_file() && is_notice(name) {
            owned.insert(relative);
        } else {
            return Err(unmanaged(&relative));
        }
    }
    Ok(())
}

fn is_notice(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if !name.ends_with(".rs") && !name.ends_with(".tcd") && !name.ends_with(".multicad") {
        [
            "license",
            "licence",
            "copying",
            "copyright",
            "notice",
            "ofl",
            "ufl",
        ]
        .iter()
        .any(|keyword| name.contains(keyword))
            || matches!(name.as_str(), "cantarell-regular.txt" | "hack-regular.txt")
    } else {
        false
    }
}

fn check_directory(root: &Path, relative: &Path, owned: &BTreeSet<PathBuf>) -> Result<(), String> {
    for entry in fs::read_dir(root.join(relative)).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = relative.join(entry.file_name());
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir()
            && owned
                .iter()
                .any(|leaf| leaf != &path && leaf.starts_with(&path))
        {
            check_directory(root, &path, owned)?;
        } else if !kind.is_file() || !owned.contains(&path) {
            return Err(unmanaged(&path));
        }
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<fs::Metadata, String> {
    fs::symlink_metadata(path).map_err(|error| {
        format!(
            "Cannot check the installed path {}: {error}",
            path.display()
        )
    })
}

fn unmanaged(path: &Path) -> String {
    format!(
        "The installation contains a file or folder outside the package: {}. Your files stayed in place. Move the application and its runtime files into their own folder before updating.",
        path.display()
    )
}

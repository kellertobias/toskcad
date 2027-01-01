use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const PORTABLE_RESOURCES: &str = "MULTICAD_PORTABLE_RESOURCES";

fn main() {
    println!("cargo:rerun-if-changed=../../assets/branding/app/AppIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/branding/app/ProjectIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/branding/app/DxfIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/branding/app/StepIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/branding/app/ThreeMfIcon.ico");
    println!("cargo:rerun-if-changed=../../assets/branding/app/ObjIcon.ico");
    println!("cargo:rerun-if-env-changed={PORTABLE_RESOURCES}");
    println!("cargo:rustc-check-cfg=cfg(multicad_embedded_resources)");
    #[cfg(windows)]
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        embed_windows_application_info();
    }
    if let Some(root) = env::var_os(PORTABLE_RESOURCES) {
        embed_portable_resources(Path::new(&root)).unwrap_or_else(|error| {
            panic!("Could not embed portable resources from {root:?}: {error}");
        });
        println!("cargo:rustc-cfg=multicad_embedded_resources");
    }
}

#[cfg(windows)]
fn embed_windows_application_info() {
    use winresource::VersionInfo;

    println!("cargo:rerun-if-env-changed=MULTICAD_RELEASE_VERSION");
    println!("cargo:rerun-if-env-changed=MULTICAD_BUILD_COMMIT");
    let version =
        env::var("MULTICAD_RELEASE_VERSION").unwrap_or_else(|_| env!("CARGO_PKG_VERSION").into());
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../../assets/branding/app/AppIcon.ico")
        .set_icon_with_id("../../assets/branding/app/ProjectIcon.ico", "2")
        .set_icon_with_id("../../assets/branding/app/DxfIcon.ico", "3")
        .set_icon_with_id("../../assets/branding/app/StepIcon.ico", "4")
        .set_icon_with_id("../../assets/branding/app/ThreeMfIcon.ico", "5")
        .set_icon_with_id("../../assets/branding/app/ObjIcon.ico", "6")
        .set("ProductName", "ToskCAD")
        .set("FileDescription", "ToskCAD")
        .set("FileVersion", &version)
        .set("ProductVersion", &version);
    let components = version.split(['-', '+']).next().unwrap_or_default();
    if let Some([major, minor, patch]) = components
        .split('.')
        .map(str::parse::<u16>)
        .collect::<Result<Vec<_>, _>>()
        .ok()
        .and_then(|parts| <[u16; 3]>::try_from(parts).ok())
    {
        let packed = (u64::from(major) << 48) | (u64::from(minor) << 32) | (u64::from(patch) << 16);
        resource
            .set_version_info(VersionInfo::FILEVERSION, packed)
            .set_version_info(VersionInfo::PRODUCTVERSION, packed);
    }
    if let Ok(commit) = env::var("MULTICAD_BUILD_COMMIT") {
        resource.set("Comments", &format!("Source commit: {commit}"));
    }
    resource
        .compile()
        .expect("Could not compile the Windows application resources");
}

fn embed_portable_resources(root: &Path) -> io::Result<()> {
    let staging = root
        .to_str()
        .filter(|path| !path.contains(['\n', '\r']))
        .ok_or_else(|| invalid("Invalid staging directory path"))?;
    if !root.is_absolute() || !root.is_dir() {
        return Err(invalid("Expected an absolute staging directory"));
    }
    println!("cargo:rerun-if-changed={staging}");
    let mut files = BTreeMap::new();
    collect(root, "", &mut files)?;
    for required in [
        "examples/examples.json",
        "library/library.json",
        "LICENSE",
        "third-party.json",
    ] {
        if !files.contains_key(required) {
            return Err(invalid(format!("Missing {required}")));
        }
    }
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR"));
    let mut manifest = io::BufWriter::new(fs::File::create(output.join("portable_resources.rs"))?);
    writeln!(manifest, "&[")?;
    for (name, path) in files {
        let path = path.to_str().ok_or_else(|| invalid("Non-UTF-8 path"))?;
        writeln!(manifest, "    ({name:?}, include_bytes!({path:?})),")?;
    }
    writeln!(manifest, "]")?;
    manifest.flush()
}

fn collect(
    directory: &Path,
    prefix: &str,
    files: &mut BTreeMap<String, PathBuf>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let name = entry.file_name();
        let name = name
            .to_str()
            .filter(|name| portable_name(name))
            .ok_or_else(|| invalid(format!("Invalid portable resource name {name:?}")))?;
        let key = format!("{prefix}{name}");
        if kind.is_dir() {
            collect(&entry.path(), &format!("{key}/"), files)?;
        } else if kind.is_file() {
            files.insert(key, entry.path());
        } else {
            return Err(invalid(format!(
                "Expected a regular resource file at {key}"
            )));
        }
    }
    Ok(())
}

fn portable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

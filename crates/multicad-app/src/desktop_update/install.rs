//! Stages an update beside its installation and hands replacement to a
//! private copy of the running executable after the window has closed.
use super::{INSTALL_ERROR, PackageFormat};
use multicad_core::{BuildInfo, project_file::ContentHash};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    time::{Duration, Instant},
};

mod archive;

const STAGE_PREFIX: &str = ".toskcad-update-";
const HELPER_PREFIX: &str = "toskcad-updater-";
const PLAN_FILE: &str = "handoff.json";
const LINUX_LAUNCHER: &[u8] = br#"#!/bin/sh
exec "$(dirname "$0")/toskcad" "$@"
"#;
const INCOMING: &str = "incoming";
const BACKUP: &str = "previous";
const CLEANUP_ENV: &str = "TOSKCAD_UPDATE_CLEANUP";

/// Releases before the rename can install a transition package under
/// the old filenames. Keep that identity through rollback and handoff.
/// Downloads selected by this updater always use ToskCAD names.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Brand {
    ToskCad,
    Legacy,
}

impl Brand {
    fn stem(self) -> &'static str {
        match self {
            Self::ToskCad => "toskcad",
            Self::Legacy => "multicad",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
enum Layout {
    MacBundle,
    LinuxArchive,
    LinuxArm64Archive,
    WindowsArchive,
    WindowsExecutable,
}

impl Layout {
    fn target(self) -> &'static str {
        match self {
            Self::MacBundle => "macos-arm64",
            Self::LinuxArchive => "linux-x64",
            Self::LinuxArm64Archive => "linux-arm64",
            Self::WindowsArchive | Self::WindowsExecutable => "windows-x64",
        }
    }

    fn executable(self, root: &Path, brand: Brand) -> PathBuf {
        let stem = brand.stem();
        match self {
            Self::MacBundle => root.join("Contents/MacOS").join(stem),
            Self::LinuxArchive | Self::LinuxArm64Archive => root.join(stem),
            Self::WindowsArchive => root.join(format!("{stem}.exe")),
            Self::WindowsExecutable => root.to_owned(),
        }
    }

    fn is_managed_directory(self) -> bool {
        matches!(
            self,
            Self::LinuxArchive | Self::LinuxArm64Archive | Self::WindowsArchive
        )
    }
}

#[derive(Clone, Debug)]
pub(super) struct Installation {
    layout: Layout,
    brand: Brand,
    root: PathBuf,
}

impl Installation {
    pub(super) fn detect(executable: &Path) -> Option<Self> {
        Self::detect_build(executable, BuildInfo::current())
    }

    fn detect_build(executable: &Path, build: BuildInfo) -> Option<Self> {
        let commit = build.commit?;
        if !valid_sha256_fragment(commit, 40) || semver::Version::parse(build.version).is_err() {
            return None;
        }
        let executable = executable.canonicalize().ok()?;
        let directory = executable.parent()?;
        // System packages are owned by dpkg, even when the process has
        // write access to the package directory.
        if build.target_os == "linux" && system_package(directory) {
            return None;
        }
        let (layout, root) = match (build.target_os, build.target_arch) {
            ("macos", "aarch64") => {
                let root = directory.parent()?.parent()?;
                if root.extension()?.to_str()? != "app" {
                    return None;
                }
                (Layout::MacBundle, root)
            }
            ("linux", "x86_64") => (Layout::LinuxArchive, directory),
            ("linux", "aarch64") => (Layout::LinuxArm64Archive, directory),
            ("windows", "x86_64")
                if has_catalogs(&directory.join("resources"))
                    && regular_file(&directory.join("BUILD-IDENTITY.json")) =>
            {
                (Layout::WindowsArchive, directory)
            }
            ("windows", "x86_64") if crate::portable_resources::embedded() => {
                (Layout::WindowsExecutable, executable.as_path())
            }
            _ => return None,
        };
        let brand = [Brand::ToskCad, Brand::Legacy]
            .into_iter()
            .find(|&brand| layout.executable(root, brand) == executable)?;
        validate_installation(layout, brand, root, build.version, Some(commit)).ok()?;
        Some(Self {
            layout,
            brand,
            root: root.to_owned(),
        })
    }

    pub(super) fn format(&self) -> PackageFormat {
        if self.layout == Layout::WindowsExecutable {
            PackageFormat::Standalone
        } else {
            PackageFormat::Archive
        }
    }

    pub(super) fn target(&self) -> &'static str {
        self.layout.target()
    }

    fn executable(&self) -> PathBuf {
        self.layout.executable(&self.root, self.brand)
    }

    pub(super) fn check_can_replace(&self) -> Result<(), String> {
        if self.layout.is_managed_directory() {
            archive::check_owned_tree(&self.root, self.layout, self.brand)?;
        }
        Ok(())
    }
}

fn system_package(directory: &Path) -> bool {
    ["/usr/lib/toskcad", "/opt/toskcad"]
        .iter()
        .any(|base| directory.starts_with(base))
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    layout: Layout,
    original_brand: Brand,
    destination: PathBuf,
    original_sha256: String,
    incoming_sha256: String,
    version: String,
    commit: Option<String>,
}

pub(super) struct PreparedUpdate {
    stage: tempfile::TempDir,
    plan: Plan,
}

pub(super) struct UpdateHandoff {
    // Keep the write-end until the GUI host is returning from main.
    _parent_alive: ChildStdin,
}

pub(super) fn prepare(
    installation: &Installation,
    downloaded: &Path,
    version: &str,
    verified_sha256: &str,
    commit: Option<&str>,
) -> Result<PreparedUpdate, String> {
    if !valid_release_version(version) || commit.is_some_and(|sha| !valid_sha256_fragment(sha, 40))
    {
        return Err("The update does not identify a published release.".into());
    }
    installation.check_can_replace()?;
    check_hash(downloaded, verified_sha256)?;
    let parent = installation
        .root
        .parent()
        .ok_or("The installation has no parent folder.")?;
    let stage = tempfile::Builder::new().prefix(STAGE_PREFIX).tempdir_in(parent)
        .map_err(|error| {
            format!("Cannot stage the update beside {}. Check that the installation folder is writable. {error}", installation.root.display())
        })?;
    let incoming = stage.path().join(INCOMING);
    if installation.layout == Layout::WindowsExecutable {
        fs::copy(downloaded, &incoming)
            .map_err(|error| format!("Cannot stage the executable: {error}"))?;
        check_hash(&incoming, verified_sha256)?;
        check_portable_executable(&incoming, version, commit, stage.path())?;
    } else {
        archive::stage(
            downloaded,
            stage.path(),
            installation.layout,
            version,
            verified_sha256,
            commit,
        )?;
        validate_installation(
            installation.layout,
            Brand::ToskCad,
            &incoming,
            version,
            commit,
        )?;
        if installation.layout == Layout::MacBundle {
            verify_macos_bundle(&incoming)?;
        }
    }
    let plan = Plan {
        layout: installation.layout,
        original_brand: installation.brand,
        destination: installation.root.clone(),
        original_sha256: sha256(&installation.executable())?,
        incoming_sha256: sha256(&installation.layout.executable(&incoming, Brand::ToskCad))?,
        version: version.into(),
        commit: commit.map(str::to_owned),
    };
    Ok(PreparedUpdate { stage, plan })
}

impl PreparedUpdate {
    /// Call after the normal close flow has saved or discarded pending changes.
    pub(super) fn handoff(self) -> Result<UpdateHandoff, String> {
        let stage = self
            .stage
            .path()
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let plan_file = stage.join(PLAN_FILE);
        let data = serde_json::to_vec(&self.plan).map_err(|error| error.to_string())?;
        fs::write(&plan_file, data)
            .map_err(|error| format!("Cannot create the restart plan: {error}"))?;

        let helper_dir = tempfile::Builder::new()
            .prefix(HELPER_PREFIX)
            .tempdir()
            .map_err(|error| format!("Cannot prepare a private update helper: {error}"))?;
        let helper = helper_dir.path().join(helper_name());
        fs::copy(
            self.plan
                .layout
                .executable(&self.plan.destination, self.plan.original_brand),
            &helper,
        )
        .map_err(|error| format!("Cannot prepare the update helper: {error}"))?;
        check_hash(&helper, &self.plan.original_sha256)?;

        let mut command = Command::new(helper);
        command
            .arg("--finish-update")
            .arg(plan_file)
            .current_dir(helper_dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("Cannot start the update helper: {error}"))?;
        let parent_alive = child
            .stdin
            .take()
            .ok_or("Could not keep the update helper waiting for the application to close.")?;
        let _ = self.stage.keep();
        let _ = helper_dir.keep();
        Ok(UpdateHandoff {
            _parent_alive: parent_alive,
        })
    }
}

pub(super) fn finish_helper(plan_file: &Path) -> Result<(), String> {
    let (plan, stage, helper) = read_plan(plan_file)?;
    let result = finish(&plan, &stage, &helper);
    // Windows keeps the running helper mapped until process exit. The newly
    // launched app can remove this one verified helper from its private folder.
    #[cfg(not(windows))]
    if let Some(directory) = helper.parent() {
        let _ = fs::remove_file(&helper);
        let _ = fs::remove_dir(directory);
    }
    result
}

fn finish(plan: &Plan, stage: &Path, helper: &Path) -> Result<(), String> {
    io::copy(&mut io::stdin().lock(), &mut io::sink())
        .map_err(|error| format!("Cannot wait for the desktop application to exit: {error}"))?;
    let original = Installation {
        layout: plan.layout,
        brand: plan.original_brand,
        root: plan.destination.clone(),
    };
    let Some(installation) = Installation::detect(&original.executable()).filter(|found| {
        found.layout == original.layout
            && found.brand == original.brand
            && found.root == original.root
    }) else {
        let error = "The original installation changed before the update could start.";
        restart_previous(&original, plan, helper, error);
        let _ = fs::remove_dir_all(stage);
        return Err(error.into());
    };
    let guard = match install_lock(&installation.root) {
        Ok(Some(guard)) => guard,
        Ok(None) => {
            let _ = fs::remove_dir_all(stage);
            return Err("Another update is using this installation.".into());
        }
        Err(error) => {
            restart_previous(&installation, plan, helper, &error);
            let _ = fs::remove_dir_all(stage);
            return Err(error);
        }
    };
    let incoming = stage.join(INCOMING);
    let backup = stage.join(BACKUP);
    let apply = || {
        check_hash(&installation.executable(), &plan.original_sha256)?;
        installation.check_can_replace()?;
        validate_installation(
            plan.layout,
            Brand::ToskCad,
            &incoming,
            &plan.version,
            plan.commit.as_deref(),
        )?;
        check_hash(
            &plan.layout.executable(&incoming, Brand::ToskCad),
            &plan.incoming_sha256,
        )?;
        if plan.layout == Layout::MacBundle {
            verify_macos_bundle(&incoming)?;
        }
        replace_and_launch(
            &installation.root,
            &incoming,
            &backup,
            |previous| {
                check_hash(
                    &plan.layout.executable(previous, plan.original_brand),
                    &plan.original_sha256,
                )?;
                if plan.layout.is_managed_directory() {
                    archive::check_owned_tree(previous, plan.layout, plan.original_brand)?;
                }
                Ok(())
            },
            || {
                restart(
                    &Installation {
                        brand: Brand::ToskCad,
                        ..installation.clone()
                    },
                    None,
                    helper,
                )
            },
        )
    };
    let result = apply();
    if let Err(error) = &result {
        restart_previous(&installation, plan, helper, error);
    }
    drop(guard);
    if !backup.exists() || result.is_ok() {
        let _ = fs::remove_dir_all(stage);
    }
    result
}

fn restart_previous(installation: &Installation, plan: &Plan, helper: &Path, error: &str) {
    if check_hash(&installation.executable(), &plan.original_sha256).is_ok() {
        let _ = restart(installation, Some(error), helper);
    }
}

fn read_plan(plan_file: &Path) -> Result<(Plan, PathBuf, PathBuf), String> {
    let invalid = "The private update handoff is invalid.";
    if !plan_file.is_absolute()
        || plan_file.file_name().and_then(|name| name.to_str()) != Some(PLAN_FILE)
        || !regular_file(plan_file)
    {
        return Err(invalid.into());
    }
    let stage = plan_file
        .parent()
        .ok_or(invalid)?
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if !has_prefix(&stage, STAGE_PREFIX) {
        return Err(invalid.into());
    }
    let helper = std::env::current_exe()
        .and_then(|path| path.canonicalize())
        .map_err(|error| error.to_string())?;
    let helper_dir = helper.parent().ok_or(invalid)?;
    let temp = std::env::temp_dir()
        .canonicalize()
        .map_err(|error| error.to_string())?;
    if helper.file_name().and_then(|name| name.to_str()) != Some(helper_name())
        || !has_prefix(helper_dir, HELPER_PREFIX)
        || helper_dir.parent() != Some(&temp)
    {
        return Err(invalid.into());
    }
    let plan: Plan = serde_json::from_slice(&read_small(&stage.join(PLAN_FILE), 16_384)?)
        .map_err(|_| invalid)?;
    if plan.destination.parent() != stage.parent()
        || !valid_release_version(&plan.version)
        || !valid_sha256_fragment(&plan.original_sha256, 64)
        || !valid_sha256_fragment(&plan.incoming_sha256, 64)
        || plan
            .commit
            .as_deref()
            .is_some_and(|sha| !valid_sha256_fragment(sha, 40))
    {
        return Err(invalid.into());
    }
    check_hash(&helper, &plan.original_sha256)?;
    Ok((plan, stage, helper))
}

fn helper_name() -> &'static str {
    if cfg!(windows) {
        "toskcad-updater.exe"
    } else {
        "toskcad-updater"
    }
}

fn has_prefix(path: &Path, prefix: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with(prefix) && name.len() == prefix.len() + 6)
}

/// Only remove a single updater image from the private OS temporary location.
/// A leftover helper is harmless if the previous process has not exited yet.
pub(super) fn clean_previous_helper() {
    let Some(path) = std::env::var_os(CLEANUP_ENV)
        .or_else(|| std::env::var_os("MULTICAD_UPDATE_CLEANUP"))
        .map(PathBuf::from)
    else {
        return;
    };
    let Some(directory) = path.parent() else {
        return;
    };
    let Ok(temp) = std::env::temp_dir().canonicalize() else {
        return;
    };
    if !cfg!(windows)
        || !has_prefix(directory, HELPER_PREFIX)
        || path.file_name().and_then(|name| name.to_str()) != Some(helper_name())
        || directory.parent() != Some(temp.as_path())
        || directory.canonicalize().ok().as_deref() != Some(directory)
        || !regular_file(&path)
    {
        return;
    }
    std::thread::spawn(move || {
        let _ = retry_rename_on_windows(|| fs::remove_file(&path));
        if let Some(directory) = path.parent() {
            let _ = fs::remove_dir(directory);
        }
    });
}

fn install_lock(root: &Path) -> Result<Option<File>, String> {
    let name = ContentHash::of(root.as_os_str().as_encoded_bytes());
    let lock_path = std::env::temp_dir().join(format!("toskcad-update-lock-{name}"));
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .map_err(|error| format!("Cannot protect the installation during replacement: {error}"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(error) => Err(format!(
            "Cannot protect the installation during replacement: {error}"
        )),
    }
}

fn replace_and_launch(
    destination: &Path,
    incoming: &Path,
    backup: &Path,
    validate_previous: impl FnOnce(&Path) -> Result<(), String>,
    launch: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    if backup.exists() {
        return Err("An earlier update left a recovery copy in the staging folder.".into());
    }
    rename(destination, backup).map_err(|error| {
        format!("Cannot move the current installation to its recovery location: {error}")
    })?;
    if let Err(error) = validate_previous(backup) {
        return Err(restore(destination, backup, error));
    }
    if let Err(error) = rename(incoming, destination) {
        let detail = format!("Cannot put the verified update in place: {error}");
        return Err(restore(destination, backup, detail));
    }
    if let Err(error) = launch() {
        if let Err(preserve) = rename(destination, incoming) {
            return Err(format!(
                "The new version could not start: {error}. Cannot move it out of the installation folder: {preserve}. The previous version is at {}.",
                backup.display()
            ));
        }
        return Err(restore(destination, backup, error));
    }
    Ok(())
}

fn restore(destination: &Path, backup: &Path, error: String) -> String {
    match rename(backup, destination) {
        Ok(()) => format!("{error} The previous version was restored."),
        Err(restore) => format!(
            "{error} Could not restore the previous version: {restore}. Its recovery copy is at {}.",
            backup.display()
        ),
    }
}

fn rename(from: &Path, to: &Path) -> io::Result<()> {
    retry_rename_on_windows(|| fs::rename(from, to))
}

fn retry_rename_on_windows(mut operation: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 0..40 {
        match operation() {
            Err(error) if cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
    operation()
}

fn restart(installation: &Installation, error: Option<&str>, helper: &Path) -> Result<(), String> {
    if installation.layout == Layout::MacBundle {
        let mut command = Command::new("/usr/bin/open");
        command.arg("-n");
        if let Some(error) = error {
            command.arg("--env").arg(format!("{INSTALL_ERROR}={error}"));
        }
        let output = command
            .arg(&installation.root)
            .output()
            .map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "Could not open the application: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    } else {
        let executable = installation.executable();
        let mut command = Command::new(&executable);
        command
            .current_dir(
                executable
                    .parent()
                    .ok_or("The updated executable has no folder.")?,
            )
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if cfg!(windows) {
            command.env(CLEANUP_ENV, helper);
        }
        if let Some(error) = error {
            command.env(INSTALL_ERROR, error);
        }
        command
            .spawn()
            .map_err(|error| format!("Could not restart the application: {error}"))?;
    }
    Ok(())
}

fn validate_installation(
    layout: Layout,
    brand: Brand,
    root: &Path,
    version: &str,
    commit: Option<&str>,
) -> Result<(), String> {
    let invalid = "The installation does not match the published package layout.";
    if !regular_file(&layout.executable(root, brand)) {
        return Err(invalid.into());
    }
    match layout {
        Layout::MacBundle => {
            let plist = read_small(&root.join("Contents/Info.plist"), 65_536)?;
            let plist = String::from_utf8_lossy(&plist);
            let bundle_version = version.split(['-', '+']).next().ok_or(invalid)?;
            let stem = brand.stem();
            if !plist.contains(&format!(
                "<key>CFBundleIdentifier</key><string>de.tokenet.{stem}</string>"
            )) || !plist.contains(&format!(
                "<key>CFBundleExecutable</key><string>{stem}</string>"
            )) || !plist.contains(&format!(
                "<key>CFBundleShortVersionString</key><string>{bundle_version}</string>"
            )) || !has_catalogs(&root.join("Contents/Resources"))
            {
                return Err(invalid.into());
            }
        }
        Layout::WindowsExecutable => check_pe(&layout.executable(root, brand))?,
        Layout::LinuxArchive | Layout::LinuxArm64Archive | Layout::WindowsArchive => {
            if !has_catalogs(&root.join("resources")) {
                return Err(invalid.into());
            }
            validate_identity(root, layout, version, commit)?;
        }
    }
    Ok(())
}

fn validate_identity(
    folder: &Path,
    layout: Layout,
    version: &str,
    commit: Option<&str>,
) -> Result<(), String> {
    let identity = read_small(&folder.join("BUILD-IDENTITY.json"), 16_384)?;
    let identity: serde_json::Value =
        serde_json::from_slice(&identity).map_err(|error| error.to_string())?;
    let actual_commit = identity["commit"].as_str().unwrap_or_default();
    if identity["version"] != version
        || identity["tag"] != format!("v{version}")
        || identity["target"] != layout.target()
        || identity["kind"] != "native-development-host"
        || identity["geometryBackend"] != "rust"
        || !valid_sha256_fragment(actual_commit, 40)
        || commit.is_some_and(|commit| actual_commit != commit)
    {
        return Err(
            "The package identity does not match the expected release, platform and build.".into(),
        );
    }
    Ok(())
}

fn check_portable_executable(
    path: &Path,
    version: &str,
    commit: Option<&str>,
    cwd: &Path,
) -> Result<(), String> {
    check_pe(path)?;
    // The verified executable needs its normal suffix for Windows process creation.
    let executable = path.with_extension("exe");
    fs::rename(path, &executable).map_err(|error| error.to_string())?;
    let output = portable_diagnostics(&executable, cwd);
    fs::rename(&executable, path).map_err(|error| error.to_string())?;
    let output =
        output.map_err(|error| format!("Cannot verify the standalone executable: {error}"))?;
    let text = String::from_utf8_lossy(&output.stdout);
    let commit_line = text
        .lines()
        .find_map(|line| line.strip_prefix("Source commit: "))
        .unwrap_or_default();
    if !output.status.success()
        || text.lines().next() != Some(format!("ToskCAD {version}").as_str())
        || !text.lines().any(|line| line == "Target: windows/x86_64")
        || !text
            .lines()
            .any(|line| line == "Bundled resources: embedded")
        || !valid_sha256_fragment(commit_line, 40)
        || commit.is_some_and(|commit| commit != commit_line)
    {
        return Err(
            "The standalone executable did not report the expected release identity.".into(),
        );
    }
    Ok(())
}

fn portable_diagnostics(executable: &Path, cwd: &Path) -> io::Result<std::process::Output> {
    let mut command = Command::new(executable);
    command
        .arg("--diagnostics")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while child.try_wait()?.is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "The update did not report its identity in time.",
            ));
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    child.wait_with_output()
}

fn check_pe(path: &Path) -> Result<(), String> {
    let invalid = "The standalone download is not a Windows x64 executable.";
    let mut image = File::open(path).map_err(|error| error.to_string())?;
    let mut dos = [0; 64];
    image.read_exact(&mut dos).map_err(|_| invalid)?;
    if !dos.starts_with(b"MZ") {
        return Err(invalid.into());
    }
    let pe_offset = u32::from_le_bytes(dos[60..64].try_into().expect("PE offset field"));
    image
        .seek(SeekFrom::Start(u64::from(pe_offset)))
        .map_err(|_| invalid)?;
    let mut pe = [0; 6];
    image.read_exact(&mut pe).map_err(|_| invalid)?;
    if pe != *b"PE\0\0\x64\x86" {
        return Err(invalid.into());
    }
    Ok(())
}

fn verify_macos_bundle(bundle: &Path) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("The macOS package can only be verified on macOS.".into());
    }
    let output = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(bundle)
        .output()
        .map_err(|error| error.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "The downloaded app bundle did not pass macOS signature verification: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

fn has_catalogs(resources: &Path) -> bool {
    regular_file(&resources.join("library/library.json"))
        && regular_file(&resources.join("examples/examples.json"))
}

fn regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file())
}

fn read_small(path: &Path, limit: u64) -> Result<Vec<u8>, String> {
    if !regular_file(path) {
        return Err(format!("Missing required file {}.", path.display()));
    }
    let mut bytes = vec![];
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| format!("Cannot read {}: {error}", path.display()))?;
    if bytes.len() as u64 > limit {
        Err(format!("The file {} is too large.", path.display()))
    } else {
        Ok(bytes)
    }
}

fn valid_release_version(version: &str) -> bool {
    semver::Version::parse(version)
        .is_ok_and(|version| version.pre.is_empty() && version.build.is_empty())
}

fn valid_sha256_fragment(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn sha256(path: &Path) -> Result<String, String> {
    if !regular_file(path) {
        return Err(format!("Missing update file {}.", path.display()));
    }
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let mut hasher = Sha256::new();
    io::copy(&mut file, &mut hasher)
        .map_err(|error| format!("Cannot verify {}: {error}", path.display()))?;
    Ok(format!("{:x}", hasher.finalize()))
}

fn check_hash(path: &Path, expected: &str) -> Result<(), String> {
    if !valid_sha256_fragment(expected, 64) || sha256(path)? != expected {
        Err(format!("Checksum mismatch for {}.", path.display()))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests;

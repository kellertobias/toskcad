//! Output-only paths. In window mode this must never expose an input folder.
use super::{Host, Request, ToolError, revision_guard, with};
use multicad_core::document::Document;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub(super) fn destination(host: &dyn Host) -> Result<PathBuf, ToolError> {
    host.drawing_render_directory().ok_or_else(|| {
        ToolError::new(
            "out_of_scope",
            "No output folder in scope. Use --export-dir in headless mode.",
        )
    })
}

pub(super) fn io_error(e: std::io::Error) -> ToolError {
    ToolError::new("export_failed", e.to_string())
}

pub(super) fn source(
    host: &dyn Host,
    name: &str,
    extensions: &[&str],
    expected: Option<u64>,
) -> Result<(Document, u64, PathBuf), ToolError> {
    let directory = destination(host)?;
    if name.len() > 200
        || name.starts_with('.')
        || name.trim() != name
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
    {
        return Err(ToolError::new(
            "out_of_scope",
            "Use a bare file name in the export folder",
        ));
    }
    let path = directory.join(name);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if !extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
        return Err(ToolError::invalid(format!(
            "Choose a file ending in .{}",
            extensions.join(", .")
        )));
    }
    with(host, move |target| {
        if let Some(expected) = expected {
            revision_guard(target, expected)?;
        }
        let session = target.session();
        Ok((session.document().clone(), session.revision(), path))
    })?
}

/// Stage bytes on the native worker. Only the final no-overwrite publication
/// runs on the owner, so no edit can interleave with the revision check.
pub(super) fn publish(
    host: &dyn Host,
    call: &Request,
    revision: u64,
    path: PathBuf,
    bytes: &[u8],
) -> Result<PathBuf, ToolError> {
    call.check()?;
    let directory = path
        .parent()
        .ok_or_else(|| ToolError::invalid("Missing export folder"))?;
    ensure_directory(host, directory)?;
    let mut staged = tempfile::NamedTempFile::new_in(directory).map_err(io_error)?;
    staged.write_all(bytes).map_err(io_error)?;
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dxf"))
        && std::fs::read(staged.path()).map_err(io_error)? != bytes
    {
        return Err(ToolError::new(
            "export_failed",
            "DXF readback differs from the evaluated output",
        ));
    }
    let call = call.call.clone();
    with(host, move |target| {
        call.check()?;
        revision_guard(target, revision)?;
        staged.persist_noclobber(&path).map_err(|error| {
            if error.error.kind() == std::io::ErrorKind::AlreadyExists {
                ToolError::new(
                    "file_exists",
                    "Choose another name. The destination already exists.",
                )
            } else {
                io_error(error.error)
            }
        })?;
        Ok(path)
    })?
}

pub(super) fn ensure_directory(host: &dyn Host, directory: &Path) -> Result<(), ToolError> {
    if host.scope().mode == "application" {
        std::fs::create_dir_all(directory).map_err(io_error)?;
    }
    if !directory.symlink_metadata().map_err(io_error)?.is_dir() {
        return Err(ToolError::new(
            "out_of_scope",
            "The export folder must be a directory",
        ));
    }
    Ok(())
}

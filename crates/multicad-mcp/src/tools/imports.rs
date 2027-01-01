//! STEP and KiCad import tools. Files are read only from the exchange
//! folder in scope (desktop MCP Imports or headless `--export-dir`), by bare name; KiCad model lookups are
//! confined to the same folder.
use super::{Request, ToolResult, commit, compile, id, revision_guard};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::model::imports;
use multicad_model::imports::{
    KicadOptions, read_kicad_file_with_backend, read_step_file_with_backend,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StepImportArgs {
    pub expected_revision: u64,
    /// Bare file name in document_info.scope.model_import_directory, ending .step or .stp.
    pub file_name: String,
    /// A STEP import to update instead of creating a new one.
    #[serde(default)]
    pub source: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KicadImportArgs {
    pub expected_revision: u64,
    /// Bare file name in document_info.scope.model_import_directory, ending .kicad_pcb.
    pub file_name: String,
    /// A board import feature to update instead of creating a new one.
    #[serde(default)]
    pub board: Option<String>,
    /// Footprint references to import (default all except unmodeled mounting holes).
    #[serde(default)]
    pub components: Option<Vec<String>>,
    /// Keep drilled holes at least this wide (default 2 mm: mounting holes).
    #[serde(default)]
    pub min_hole_mm: Option<f64>,
    /// Envelope height for footprints without a model (default 5 mm).
    #[serde(default)]
    pub default_height_mm: Option<f64>,
    /// Show an estimated envelope if a linked STEP file cannot be read. Default false.
    #[serde(default)]
    pub allow_unsupported_models: bool,
}

pub(super) fn scoped(
    host: &dyn Host,
    name: &str,
    extensions: &[&str],
) -> Result<PathBuf, ToolError> {
    scoped_path(host.scope().export_directory, name, extensions)
}

fn scoped_model(host: &dyn Host, name: &str, extensions: &[&str]) -> Result<PathBuf, ToolError> {
    let path = scoped_path(host.model_import_directory(), name, extensions)?;
    let parent = path
        .parent()
        .ok_or_else(|| ToolError::new("out_of_scope", "Missing model import folder"))?;
    if parent.is_symlink() || path.is_symlink() {
        return Err(ToolError::new(
            "out_of_scope",
            "Use a regular file in the model import folder",
        ));
    }
    if !path.is_file() {
        return Err(ToolError::new(
            "file_not_found",
            format!("Place {name} in the model import folder shown by document_info"),
        ));
    }
    Ok(path)
}

fn scoped_path(
    directory: Option<PathBuf>,
    name: &str,
    extensions: &[&str],
) -> Result<PathBuf, ToolError> {
    let directory = directory.ok_or_else(|| {
        ToolError::new(
            "out_of_scope",
            "No exchange folder is in scope; start the server with --export-dir",
        )
    })?;
    let lower = name.to_ascii_lowercase();
    let valid = !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
        && extensions.iter().any(|e| lower.ends_with(e));
    if !valid {
        return Err(ToolError::new(
            "out_of_scope",
            format!(
                "file_name must be a bare name ending in {}",
                extensions.join(" or ")
            ),
        ));
    }
    Ok(directory.join(name))
}
fn finish(
    host: &dyn Host,
    call: &Request,
    prepared: multicad_core::commands::Prepared,
    revision: u64,
    mut out: Value,
) -> ToolResult {
    let model = compile(prepared.document(), revision, call)?;
    call.finish(multicad_model::imports::validate_references(
        prepared.document(),
        &model,
    ))?;
    let call = call.clone();
    let committed = with(host, move |target| commit(target, &call, prepared))??;
    out["revision"] = json!(committed);
    Ok(out)
}

pub(super) fn import_step(host: &dyn Host, call: &Request, args: StepImportArgs) -> ToolResult {
    let path = scoped_model(host, &args.file_name, &[".step", ".stp"])?;
    call.check()?;
    let file = call.finish(read_step_file_with_backend(&path, call.backend))?;
    let source = args.source.as_deref().map(id).transpose()?;
    let revision = args.expected_revision;
    let call_owned = call.clone();
    let (prepared, out) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let actor = call_owned.actor.clone();
        Ok::<_, ToolError>(match source {
            Some(id) => {
                let (plan, p) = imports::prepare_step_update(session, revision, actor, id, &file)?;
                let out = json!({
                    "source": id,
                    "matched": plan.matched.iter().map(|(s, i, changed)| json!({ "solid": s, "index": i, "geometry_changed": changed })).collect::<Vec<_>>(),
                    "added": plan.added, "missing": plan.missing,
                    "matched_surfaces": plan.matched_surfaces.iter().map(|(s, i)| json!({ "surface": s, "index": i })).collect::<Vec<_>>(),
                    "added_surfaces": plan.added_surfaces,
                    "missing_surfaces": plan.missing_surfaces,
                    "surface_bodies": p.surfaces,
                });
                (p.model.prepared, out)
            }
            None => {
                let p = imports::prepare_step_import(session, revision, actor, &file)?;
                let out = json!({
                    "source": p.source,
                    "parts": p.model.outputs.iter().map(|o| o.body).collect::<Vec<_>>(),
                    // Open sheets of the file: reference bodies, not Parts.
                    "surfaces": p.surfaces,
                });
                (p.model.prepared, out)
            }
        })
    })??;
    finish(host, call, prepared, revision, out)
}

pub(super) fn import_kicad(host: &dyn Host, call: &Request, args: KicadImportArgs) -> ToolResult {
    let path = scoped_model(host, &args.file_name, &[".kicad_pcb"])?;
    call.check()?;
    let options = KicadOptions {
        min_hole_mm: args.min_hole_mm.unwrap_or(2.),
        default_height_mm: args.default_height_mm.unwrap_or(5.),
        components: args.components.clone(),
        model_root: path.parent().map(PathBuf::from),
        allow_unsupported_models: args.allow_unsupported_models,
    };
    let import = call.finish(read_kicad_file_with_backend(&path, &options, call.backend))?;
    let board = args.board.as_deref().map(id).transpose()?;
    let revision = args.expected_revision;
    let call_owned = call.clone();
    let (prepared, out) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let actor = call_owned.actor.clone();
        let (model, mut out) = match board {
            Some(board) => {
                let (plan, p) =
                    imports::prepare_kicad_update(session, revision, actor, board, &import)?;
                let out = json!({
                    "board": board, "outline_changed": plan.outline_changed,
                    "holes_changed": plan.holes_changed, "moved": plan.moved,
                    "unchanged": plan.unchanged, "added": plan.added, "missing": plan.missing,
                });
                (p, out)
            }
            None => {
                let p = imports::prepare_kicad_import(session, revision, actor, &import)?;
                let out = json!({
                    "board": p.board.feature,
                    "holes": import.board.holes.len(),
                    "envelope_height_mm": import.default_height_mm,
                    "missing_models": p.missing_models.iter().map(|(r, path)| json!({ "reference": r, "path": path })).collect::<Vec<_>>(),
                    "unsupported": p.unsupported,
                });
                (p.model, out)
            }
        };
        // One explicit source list for projections and cuts. Keep removed
        // footprints in history but omit them from new clearance drawings.
        let mut parts = vec![model.outputs[0].body];
        let mut envelopes = Vec::new();
        let mut components = Vec::new();
        for output in model.outputs.iter().skip(1) {
            let c = imports::read_component(model.prepared.document(), output.feature)
                .map_err(|e| ToolError::invalid(e.to_string()))?;
            if c.missing {
                continue;
            }
            if c.model.is_none() {
                envelopes.push(c.footprint.reference.clone());
            }
            parts.push(output.body);
            components.push(
                json!({"reference":c.footprint.reference,"part":output.body,"model":c.model}),
            );
        }
        out["board_part"] = json!(parts[0]);
        out["drawing_parts"] = json!(parts);
        out["components"] = json!(components);
        out["envelopes"] = json!(envelopes);
        Ok::<_, ToolError>((model.prepared, out))
    })??;
    finish(host, call, prepared, revision, out)
}

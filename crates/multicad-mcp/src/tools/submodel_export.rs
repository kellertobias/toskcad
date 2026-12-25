//! Export a scoped GLB through the same revision and file guards as drawings.
use super::{Request, ToolResult, id, output};
use crate::{error::ToolError, host::Host};
use multicad_model::export::Exporter;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubmodelExportArgs {
    /// Group, level, assembly, instance or part ID. Omit for all placed parts.
    pub submodel: Option<String>,
    /// Bare file name with .glb extension. Existing files are preserved.
    pub file_name: String,
    /// If supplied, reject any other document revision.
    pub expected_revision: Option<u64>,
}

pub(super) fn export_submodel_glb(
    host: &dyn Host,
    call: &Request,
    args: SubmodelExportArgs,
) -> ToolResult {
    call.check()?;
    let (document, revision, path) =
        output::source(host, &args.file_name, &["glb"], args.expected_revision)?;
    let focus = args.submodel.as_deref().map(id).transpose()?;
    let interrupt = || call.cancelled();
    let (bytes, mesh) = call.finish(
        Exporter::default()
            .submodel_glb(&document, revision, focus, call.backend, Some(&interrupt))
            .map_err(|error| ToolError::new("export_failed", error.message)),
    )?;
    let path = output::publish(host, call, revision, path, &bytes)?;
    Ok(json!({
        "revision":revision, "path":path, "bytes":bytes.len(),
        "format":"glb", "submodel":focus, "mesh":mesh
    }))
}

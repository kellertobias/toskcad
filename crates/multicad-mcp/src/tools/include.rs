//! Include a native file from the explicitly granted headless exchange directory.
use super::*;
use multicad_core::{document::Placement, project_file};
use multicad_model::project_references::prepare_include_project;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Include {
    expected_revision: u64,
    file_name: String,
    name: Option<String>,
    translation: Option<[Quantity; 3]>,
    rotation_xyzw: Option<[f64; 4]>,
}

pub(super) fn run(host: &dyn Host, call: &Request, args: Include) -> ToolResult {
    let path = imports::scoped(host, &args.file_name, &[".tcd", ".multicad"])?;
    if host.scope().mode != "headless" || !path.symlink_metadata().is_ok_and(|m| m.is_file()) {
        return Err(ToolError::new(
            "out_of_scope",
            "Select a regular project file inside the exchange folder",
        ));
    }
    let revision = args.expected_revision;
    with(host, move |target| revision_guard(target, revision))??;
    call.check()?;
    let mut file =
        std::fs::File::open(&path).map_err(|e| ToolError::new("open_failed", e.to_string()))?;
    let source = project_file::read(
        &mut file,
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .map_err(ToolError::invalid)?
    .project;
    let name = args.name.unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, revision)?;
        editable(target)?;
        if target.review_policy(&call.actor) != ReviewPolicy::Trusted {
            return Err(ToolError::new(
                "out_of_scope",
                "Use Include file in the desktop window",
            ));
        }
        let (session, resources) = target
            .session_with_resources()
            .ok_or_else(|| ToolError::invalid("Owner cannot import resources"))?;
        let mut placement = Placement::default();
        if let Some(q) = args.translation {
            for (dst, length) in placement.translation_mm.iter_mut().zip(q) {
                *dst = length
                    .dimension(session.document(), session.parameters())?
                    .1;
            }
        }
        if let Some(rotation) = args.rotation_xyzw {
            placement.rotation_xyzw = rotation;
        }
        call.check()?;
        let included = prepare_include_project(
            session,
            revision,
            call.actor.clone(),
            resources,
            &source,
            name,
            placement,
        )?;
        call.check()?;
        let result =
            session.commit_with_resources(included.prepared, resources, included.resources)?;
        Ok(
            json!({"revision":result.revision,"submodel":included.group,"entities":source.document.entities().count()}),
        )
    })?
}

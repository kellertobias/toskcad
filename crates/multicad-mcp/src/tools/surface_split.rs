//! External control of the typed surface cut (CAD-366): the same
//! `model::prepare_surface_split` transaction the Model tool applies,
//! evaluated natively before it commits.
use super::{Request, ToolResult, commit, compile, current_producer, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::model::{self, BodyInput, SurfaceSide, SurfaceSplitKeep, SurfaceSplitRequest};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct SurfaceSplitArgs {
    pub expected_revision: u64,
    /// ID of the surface body (from import_step or evaluate_model) that cuts.
    pub surface: String,
    /// ID of the Part to cut. Supply for a new cut.
    pub target_part: Option<String>,
    /// Which sides remain: "both" (default), "front" (where the surface's
    /// normal points) or "back". Only for a new cut.
    pub keep: Option<String>,
    /// ID of an existing surface cut feature to point at `surface` instead:
    /// the repair for a missing or changed cutter. Its Parts keep their IDs.
    pub feature: Option<String>,
    /// Names of the new front and back Parts.
    pub front_name: Option<String>,
    pub back_name: Option<String>,
}

/// The kernel's refusal code carried at the end of a surface cut message.
pub(super) fn refusal(message: &str) -> &'static str {
    [
        "unsupported_cutter",
        "nonintersecting",
        "tangent",
        "not_spanning",
        "disconnected_side",
        "invalid",
    ]
    .into_iter()
    .find(|code| message.contains(&format!("[{code}]")))
    .unwrap_or("model_failed")
}

pub(super) fn cut_with_surface(
    host: &dyn Host,
    call: &Request,
    args: SurfaceSplitArgs,
) -> ToolResult {
    let expected = args.expected_revision;
    let (_, revision, _) = snapshot(host)?;
    if revision != expected {
        return Err(ToolError::new(
            "stale_revision",
            format!("Request is based on revision {expected}, but the document is at {revision}"),
        )
        .at_revision(revision));
    }
    let surface = id(&args.surface)?;
    let keep = match args.keep.as_deref() {
        None | Some("both") => SurfaceSplitKeep::Both,
        Some("front") => SurfaceSplitKeep::Front,
        Some("back") => SurfaceSplitKeep::Back,
        Some(other) => {
            return Err(ToolError::invalid(format!(
                "keep must be both, front or back, not '{other}'"
            )));
        }
    };
    let owned = call.clone();
    let (prepared, outputs, keep) = with(host, move |target| {
        revision_guard(target, expected)?;
        let session = target.session();
        let result = match (args.target_part, args.feature) {
            (Some(part), None) => {
                let body = id(&part)?;
                let producer = current_producer(session.document(), body)?;
                let input = BodyInput { body, producer };
                let mut request = SurfaceSplitRequest::new(input, surface, keep);
                for output in &mut request.outputs {
                    let name = match output.side {
                        SurfaceSide::Front => &args.front_name,
                        SurfaceSide::Back => &args.back_name,
                    };
                    if let Some(name) = name {
                        output.name = name.clone();
                    }
                }
                let prepared =
                    model::prepare_surface_split(session, expected, owned.actor.clone(), &request)?;
                let sides = request.outputs.iter().map(|o| o.side).collect::<Vec<_>>();
                (prepared, sides, keep)
            }
            (None, Some(feature)) => {
                let prepared = model::prepare_surface_split_cutter(
                    session,
                    expected,
                    owned.actor.clone(),
                    id(&feature)?,
                    surface,
                )?;
                let sources = prepared
                    .outputs
                    .iter()
                    .map(|o| model::read_surface_split(prepared.prepared.document(), o.feature))
                    .collect::<Result<Vec<_>, _>>()?;
                let keep = sources.first().map_or(keep, |source| source.keep);
                let sides = sources.iter().map(|source| source.side).collect();
                (prepared, sides, keep)
            }
            _ => {
                return Err(ToolError::invalid(
                    "Give target_part for a new cut, or feature to change an existing cut's surface",
                ));
            }
        };
        Ok::<_, ToolError>(result)
    })??;
    let model = compile(prepared.prepared.document(), revision, call).map_err(|error| {
        let code = refusal(&error.message);
        if code == "model_failed" {
            error
        } else {
            ToolError::new(code, error.message.clone()).at_revision(revision)
        }
    })?;
    let mut parts = vec![];
    for (output, side) in prepared.outputs.iter().zip(&outputs) {
        let shape = model
            .snapshot()
            .shapes
            .get(&output.feature)
            .ok_or_else(|| {
                ToolError::new("model_failed", "The surface cut produced no solid")
                    .involving(output.feature)
            })?;
        parts.push(json!({
            "side": side.label().to_lowercase(),
            "part": output.body,
            "feature": output.feature,
            "volume_mm3": shape.volume_mm3,
            "solid_count": shape.solid_count,
        }));
    }
    let family = model
        .surface(surface)
        .and_then(|s| s.cutter_family().ok())
        .map(|family| family.label());
    let owned = call.clone();
    let revision = with(host, move |target| {
        commit(target, &owned, prepared.prepared)
    })??;
    Ok(json!({
        "revision": revision,
        "surface": surface,
        "cutter_family": family,
        "keep": match keep {
            SurfaceSplitKeep::Both => "both",
            SurfaceSplitKeep::Front => "front",
            SurfaceSplitKeep::Back => "back",
        },
        "parts": parts,
    }))
}

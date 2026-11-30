//! External control of surface body placement (CAD-454): the same placement
//! batch the Model Move tool applies, evaluated natively before it commits.
use super::{Request, ToolResult, commit, compile, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::model::{
    self, NumericTransform, PlacementBatchRequest, angle, imports::SurfaceMoveRequest, length,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct MoveSurfaceArgs {
    pub expected_revision: u64,
    /// ID of the surface body to move.
    pub surface: String,
    /// Translation in millimetres, applied after the rotation.
    #[serde(default)]
    pub translation_mm: Option<[f64; 3]>,
    /// Rotation pivot in millimetres.
    #[serde(default)]
    pub pivot_mm: Option<[f64; 3]>,
    /// Rotation axis; magnitude is immaterial. Default +Z.
    #[serde(default)]
    pub axis: Option<[f64; 3]>,
    /// Rotation angle in degrees about the axis through the pivot.
    #[serde(default)]
    pub angle_deg: Option<f64>,
    /// Put the surface back at its imported position instead of moving it.
    #[serde(default)]
    pub reset: bool,
}

pub(super) fn move_surface(host: &dyn Host, call: &Request, args: MoveSurfaceArgs) -> ToolResult {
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
    let moving = args.translation_mm.is_some() || args.angle_deg.is_some();
    if args.reset == moving {
        return Err(ToolError::invalid(
            "Give a translation and/or an angle to move the surface, or reset alone",
        ));
    }
    let parameters = NumericTransform {
        translation: args.translation_mm.unwrap_or_default().map(length),
        pivot: args.pivot_mm.unwrap_or_default().map(length),
        axis: args.axis.unwrap_or([0., 0., 1.]),
        angle: angle(args.angle_deg.unwrap_or(0.)),
    };
    let owned = call.clone();
    let prepared = with(host, move |target| {
        revision_guard(target, expected)?;
        let session = target.session();
        Ok::<_, ToolError>(if args.reset {
            model::prepare_surface_reset(session, expected, owned.actor.clone(), surface)?
        } else {
            model::prepare_placement_batch(
                session,
                expected,
                owned.actor.clone(),
                &PlacementBatchRequest {
                    surfaces: vec![SurfaceMoveRequest {
                        surface,
                        parameters,
                    }],
                    ..Default::default()
                },
            )?
            .prepared
        })
    })??;
    // Every surface cut that uses the surface must still cut.
    let model = compile(prepared.document(), revision, call).map_err(|error| {
        match super::surface_split::refusal(&error.message) {
            "model_failed" => error,
            code => ToolError::new(code, error.message.clone()).at_revision(revision),
        }
    })?;
    let shape = model
        .snapshot()
        .surface_shapes
        .get(&surface)
        .ok_or_else(|| ToolError::not_found(surface, "Surface body"))?;
    let (area, bounds) = (shape.area_mm2, shape.bounds);
    let moves = model::imports::read_step_surface(prepared.document(), surface)?
        .placement
        .len();
    let owned = call.clone();
    let revision = with(host, move |target| commit(target, &owned, prepared))??;
    Ok(json!({
        "revision": revision,
        "surface": surface,
        "moves": moves,
        "area_mm2": area,
        "bounds_mm": { "min": bounds.min, "max": bounds.max },
    }))
}

use super::{Request, ToolResult, cabinetry::PlaneArg, commit, compile, id, revision_guard};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::model::{
    PanelPlane, PanelingInput, PanelingRequest, plan_paneling, prepare_paneling,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PanelingCreateArgs {
    pub expected_revision: u64,
    pub name: String,
    /// Existing panel stock ID.
    pub stock: String,
    pub plane: PlaneArg,
    /// World origin of the installed lower-left corner.
    #[serde(default)]
    pub origin_mm: [f64; 3],
    /// Installed coverage along panel length (local U).
    pub width_mm: f64,
    /// Installed coverage across panel courses (local V).
    pub height_mm: f64,
    #[serde(default)]
    pub stagger: bool,
}

pub(super) fn create_paneling(
    host: &dyn Host,
    call: &Request,
    args: PanelingCreateArgs,
) -> ToolResult {
    let revision = args.expected_revision;
    let input = PanelingInput {
        stock: id(&args.stock)?,
        plane: match args.plane {
            PlaneArg::Xy => PanelPlane::Xy,
            PlaneArg::Xz => PanelPlane::Xz,
            PlaneArg::Yz => PanelPlane::Yz,
        },
        origin_mm: args.origin_mm,
        width_mm: args.width_mm,
        height_mm: args.height_mm,
        stagger: args.stagger,
    };
    let actor = call.actor.clone();
    let (request, source) = with(host, move |target| {
        revision_guard(target, revision)?;
        let session = target.session();
        let plan = plan_paneling(session.document(), &input)?;
        let request = PanelingRequest::new(args.name, plan);
        let source = prepare_paneling(session, revision, actor, &request)?;
        Ok::<_, ToolError>((request, source))
    })??;
    let model = compile(source.prepared.document(), revision, call)?;
    let pieces = source
        .outputs
        .iter()
        .zip(&request.plan.pieces)
        .map(|(output, piece)| {
            let solid = model
                .solid(output.body)
                .ok_or_else(|| ToolError::invalid("Native paneling Part is missing"))?;
            if solid
                .solid_count()
                .map_err(|error| ToolError::invalid(error.to_string()))?
                != 1
            {
                return Err(ToolError::invalid(
                    "Native paneling Part must contain one solid",
                ));
            }
            Ok(json!({"part": output.body, "feature": output.feature, "layout": piece}))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let owned = call.clone();
    let revision = with(host, move |target| commit(target, &owned, source.prepared))??;
    Ok(
        json!({"revision": revision, "component": request.component, "pieces": pieces, "native_geometry_checked": true}),
    )
}

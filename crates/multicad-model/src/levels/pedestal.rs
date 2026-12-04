//! A linked sketch supplies exact pedestal stock. A stair opens the part of
//! its receiving pedestal reached by the real flight and landing.
use super::{SlabGeometry, slab_stock, stairwell};
use crate::{GeometryBackend, ModelError, compound_cutouts::outline::native_outline_edges, error};
use multicad_core::{
    document::EntityId,
    model::{ResolvedSlab, ResolvedWallRoute},
    references::Origin,
};
use multicad_kernel::{
    BooleanOperation, CurvedEdge2d, CurvedProfile, GeometryPolicy, PlaneFrame, Solid,
};

pub(super) fn linked_profile(
    slab: &ResolvedSlab,
    outline: &ResolvedWallRoute,
    id: EntityId,
) -> Result<(CurvedProfile, Vec<Origin>), ModelError> {
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0., 0., slab.bottom_mm],
            ..Default::default()
        },
        outer: native_outline_edges(outline, id)?,
        holes: vec![],
    };
    let roles = outline
        .curves
        .iter()
        .map(|curve| Origin {
            source: id,
            role: format!("pedestal.outline.{}", curve.id()),
        })
        .collect();
    Ok((profile, roles))
}

fn cutter_profile(
    footprint: &stairwell::Footprint,
    bottom_mm: f64,
) -> (CurvedProfile, Vec<Origin>) {
    let (outer, roles) = footprint
        .outline()
        .map(|(a, b, origin)| (CurvedEdge2d::Line { a, b }, origin))
        .unzip();
    (
        CurvedProfile {
            frame: PlaneFrame {
                origin: [0., 0., bottom_mm],
                ..Default::default()
            },
            outer,
            holes: vec![],
        },
        roles,
    )
}

pub(super) fn apply_clearances(
    mut stock: Solid,
    geometry: &SlabGeometry,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    if geometry.pending_clearances.is_empty() {
        return Ok(stock);
    }
    let fail = |cause| error(Some(id), cause);
    let invalid = || {
        error(
            Some(id),
            "The stair clearance would remove or split the receiving pedestal; move the stair or adjust the pedestal",
        )
    };
    let curved = geometry
        .profile
        .outer
        .iter()
        .any(|edge| !matches!(edge, CurvedEdge2d::Line { .. }));
    let tolerance = policy.linear_tolerance_mm;
    let bounds = stock.bounds().map_err(fail)?;
    for footprint in &geometry.pending_clearances {
        if interrupt.is_some_and(|stop| stop()) {
            return Err(error(Some(id), "Pedestal stair clearance was cancelled"));
        }
        let bottom = geometry.slab.bottom_mm.max(footprint.base_mm);
        let height = geometry.slab.top_mm - bottom;
        if height <= tolerance
            || (0..2).any(|axis| {
                footprint
                    .corners
                    .iter()
                    .all(|p| p[axis] >= bounds.max[axis] - tolerance)
                    || footprint
                        .corners
                        .iter()
                        .all(|p| p[axis] <= bounds.min[axis] + tolerance)
            })
        {
            continue;
        }
        // A flight is solid down to its base. The same footprint must remain
        // clear above its treads so the surrounding pedestal cannot cover them.
        // Leave the pedestal below the stair base intact.
        let (profile, roles) = cutter_profile(footprint, bottom);
        if backend == GeometryBackend::Rust
            && curved
            && bottom <= geometry.slab.bottom_mm + tolerance
        {
            if let Some(result) = stock
                .rust_cut_profile_through(&profile, height, id, &roles, interrupt)
                .map_err(fail)?
            {
                stock = result;
            }
            continue;
        }
        let tool = slab_stock(
            &profile,
            &roles,
            height,
            footprint.id,
            policy,
            backend,
            interrupt,
        )?;
        let result = if backend == GeometryBackend::Rust && !curved {
            if stock
                .rust_planar_intersection_volume(&tool, policy)
                .map_err(fail)?
                <= 0.
            {
                continue;
            }
            stock
                .rust_subtract_planar_tools(&[&tool], id, policy)
                .map_err(fail)?
        } else {
            stock
                .boolean(&tool, BooleanOperation::Subtract, policy)
                .map_err(fail)?
        };
        let result = result.ok_or_else(invalid)?;
        if result.solid_count().map_err(fail)? != 1 {
            return Err(invalid());
        }
        stock = result;
    }
    Ok(stock)
}

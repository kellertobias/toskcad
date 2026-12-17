use super::*;
type Point = [f64; 2];

/// Tile modules include a 2 mm open joint. Grid offsets run from the field's
/// lower left, independent of the order in which the walls were drawn.
fn panels(
    source: &model::ResolvedCeiling,
    id: EntityId,
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Vec<Vec<Point>>, ModelError> {
    let field = &source.field;
    let Some([size, offset]) = source.grid else {
        return Ok(vec![field.clone()]);
    };
    let mut low = field[0];
    let mut high = low;
    for p in field {
        for i in 0..2 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }
    let mut count = [0; 2];
    for i in 0..2 {
        low[i] -= (-offset[i]).rem_euclid(size[i]);
        count[i] = ((high[i] - low[i]) / size[i]).ceil() as usize;
    }
    if count[0].saturating_mul(count[1]) > 4096 {
        return Err(error(
            Some(id),
            "Choose larger tiles for this room (at most 4096 grid positions)",
        ));
    }
    let mut pieces = vec![];
    for j in 0..count[1] {
        for i in 0..count[0] {
            if interrupt.is_some_and(|stop| stop()) {
                return Err(error(Some(id), "Ceiling preview superseded"));
            }
            let x = low[0] + size[0] * i as f64;
            let y = low[1] + size[1] * j as f64;
            let tile = model::rectangle_corners(
                [x + size[0] / 2., y + size[1] / 2.],
                size[0] - 2.,
                size[1] - 2.,
                0.,
            );
            if model::inside_outline(field, &tile) {
                pieces.push(tile.to_vec());
            } else if model::polygons_meet(field, &tile) {
                pieces.extend(stairwell::clip_tile(
                    field,
                    &tile,
                    id,
                    policy.linear_tolerance_mm,
                    interrupt,
                )?);
            }
            // Reserve one leaf for the optional perimeter recess.
            if pieces.len() >= Solid::MAX_COMPOUND_SOLIDS as usize {
                return Err(error(
                    Some(id),
                    "Choose larger tiles to keep the ceiling below 1024 pieces",
                ));
            }
        }
    }
    if pieces.is_empty() {
        return Err(error(
            Some(id),
            "No ceiling tile fits. Adjust the grid position.",
        ));
    }
    Ok(pieces)
}

pub(crate) fn build_ceiling(
    document: &Document,
    params: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let source = model::read_ceiling(document, id)
        .and_then(|c| c.resolve(document, params))
        .map_err(|e| error(Some(id), e))?;
    let pieces = panels(&source, id, policy, interrupt)?;
    let mut solids = Vec::new();
    let mut panel = |ring: &[Point], hole: Option<&[Point]>, z: f64| -> Result<(), ModelError> {
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: [0., 0., z],
                u: [1., 0., 0.],
                v: [0., 1., 0.],
            },
            outer: closed(ring),
            holes: hole.into_iter().map(closed).collect(),
        };
        let roles = named(
            id,
            "ceiling.edge",
            ring.len() + hole.map_or(0, <[Point]>::len),
        );
        let solid = slab_stock(
            &profile,
            &roles,
            model::CEILING_PANEL_MM,
            id,
            policy,
            backend,
            interrupt,
        )?;
        solids.push(
            solid
                .with_compound_member_origin(id, solids.len() as u32)
                .map_err(|e| error(Some(id), e))?,
        );
        Ok(())
    };
    for piece in pieces {
        panel(&piece, None, source.underside_mm)?;
    }
    if source.recess_mm > 0. {
        panel(
            &source.room,
            Some(&source.field),
            source.underside_mm + source.recess_mm,
        )?;
    }
    let compound = |members: &[Solid]| {
        Solid::compound_named_interruptible(
            &members.iter().collect::<Vec<_>>(),
            id,
            policy,
            interrupt,
        )
        .map_err(|e| error(Some(id), e))
    };
    if solids.len() > 128 {
        solids = solids.chunks(128).map(compound).collect::<Result<_, _>>()?;
    }
    if solids.len() == 1 {
        Ok(solids.remove(0))
    } else {
        compound(&solids)
    }
}

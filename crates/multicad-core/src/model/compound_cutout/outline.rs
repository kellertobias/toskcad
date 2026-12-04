use crate::{
    document::{DocumentError, EntityId},
    model::{
        ResolvedWallRoute, WallRoute, horizontal_route_curves, resolve_wall_route, source::invalid,
    },
    sketch::{Frame, Geometry},
};

/// Resolve one selected or directly drawn closed loop into world X/Y. Supply
/// the current solved geometry and its frame for a sketch outline. A directly
/// drawn outline already uses world X/Y.
pub fn resolve_compound_cutout_outline(
    outline: &WallRoute,
    solved: &[Geometry],
    frame: Option<Frame>,
) -> Result<ResolvedWallRoute, DocumentError> {
    resolve_closed_outline(outline, solved, frame, "cutout")
}
pub(in crate::model) fn resolve_closed_outline(
    outline: &WallRoute,
    solved: &[Geometry],
    frame: Option<Frame>,
    feature: &str,
) -> Result<ResolvedWallRoute, DocumentError> {
    let mut curves = outline.selected_curves(solved)?;
    if let [rectangle @ Geometry::Rectangle { id, .. }] = curves.as_slice() {
        rectangle.validate()?;
        if id.is_nil() {
            return Err(invalid(format!(
                "The {feature} rectangle needs a stable sketch identity"
            )));
        }
        // A legacy rectangle is one selectable atom. Its four exact edges
        // retain distinct, deterministic identities across repeated rebuilds.
        let edge_namespace = (id.uuid_bits() & !0b111) | 0b100;
        curves = rectangle
            .segments()
            .into_iter()
            .zip(0_u128..)
            .map(|([a, b], side)| Geometry::Line {
                id: EntityId::from_uuid_bits(edge_namespace | side),
                a,
                b,
            })
            .collect();
    }
    if matches!(outline, WallRoute::Sketch { .. }) {
        let frame = frame
            .ok_or_else(|| invalid(format!("Evaluate the selected {feature} sketch first")))?;
        curves = horizontal_route_curves(curves, frame)?;
    }
    let route = resolve_wall_route(&curves).map_err(|error| {
        invalid(format!(
            "Choose one continuous closed {feature} outline. {error}"
        ))
    })?;
    if !route.closed {
        return Err(invalid(format!(
            "Close the {feature} outline by joining its first and last endpoints, or choose a closed sketch loop"
        )));
    }
    Ok(route)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sketch::Datum;

    #[test]
    fn a_legacy_rectangle_is_one_atom_and_resolves_to_four_exact_world_edges() {
        let id = EntityId::new();
        let rectangle = Geometry::Rectangle {
            id,
            a: [1., 2.],
            b: [8., 7.],
        };
        let sketch = WallRoute::Sketch {
            sketch: EntityId::new(),
            curves: vec![id],
        };
        let frame = Frame {
            origin: [20., 60., 250.],
            u: [0., 1., 0.],
            v: [-1., 0., 0.],
            ..Datum::Xy.frame()
        };
        let resolve = || {
            resolve_compound_cutout_outline(&sketch, std::slice::from_ref(&rectangle), Some(frame))
                .unwrap()
        };
        let resolved = resolve();
        assert_eq!(resolved, resolve());
        assert_eq!(resolved.curves.len(), 4);
        assert_eq!(
            resolved
                .curves
                .iter()
                .flat_map(Geometry::segments)
                .collect::<Vec<_>>(),
            [
                [[18., 61.], [18., 68.]],
                [[18., 68.], [13., 68.]],
                [[13., 68.], [13., 61.]],
                [[13., 61.], [18., 61.]],
            ]
        );
    }
}

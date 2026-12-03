use super::*;
use crate::model::member_feature;

// Match the native linear tolerance when treating the physical corner
// as a rectangular block.
const CORNER_TOL_MM: f64 = 1e-7;

/// Exactly one panel and one member, ordered panel first. Geometry is
/// validated separately so an unsupported junction still has named operands.
pub fn panel_batten_pair(document: &Document, pair: PanelJointPair) -> Option<PanelJointPair> {
    [
        pair,
        PanelJointPair {
            a: pair.b,
            b: pair.a,
        },
    ]
    .into_iter()
    .find(|pair| {
        panel_feature(document, pair.a).is_some() && member_feature(document, pair.b).is_some()
    })
}

pub(super) fn resolve(
    document: &Document,
    parameters: &EvaluatedParameters,
    pair: PanelJointPair,
) -> Result<PanelJointCorner, DocumentError> {
    let panel = panel_box(document, parameters, pair.a)?;
    let batten =
        super::super::machining::solid_batten_box(document, parameters, pair.b, None, "joining")?;
    let super::super::corner_guide::BInA { axis, lo, hi } =
        super::super::corner_guide::b_in_a(&panel, &batten)
            .map_err(|_| invalid("The batten section must be square to the panel edges"))?;
    let panel_axes = [panel.u, panel.v, panel.normal()];
    let batten_axes = [batten.u, batten.v, batten.normal()];
    let batten_sizes = [batten.length_mm, batten.width_mm, batten.thickness_mm];
    if panel_axes.into_iter().enumerate().any(|(i, direction)| {
        (0..3)
            .filter(|&j| axis[j] != i)
            .map(|j| batten_sizes[j] * dot(direction, batten_axes[j]).abs())
            .sum::<f64>()
            > CORNER_TOL_MM
    }) {
        return Err(invalid(
            "The batten section must be square to the panel edges",
        ));
    }
    let [length, width, thickness] = [panel.length_mm, panel.width_mm, panel.thickness_mm];
    if axis[0] != 2 {
        return Err(invalid(
            "The batten must meet the panel edge end-on at a right angle",
        ));
    }

    let near = |a: f64, b: f64| (a - b).abs() <= CORNER_TOL_MM;
    let extents = [length, width];
    let positive = if near(lo[2], 0.) && hi[2] > thickness + TOL {
        true
    } else if near(hi[2], thickness) && lo[2] < -TOL {
        false
    } else {
        return Err(invalid(
            "The batten end must be flush with the far face of the panel and overlap its full thickness",
        ));
    };
    let mut edges = (0..2).filter_map(|edge| {
        let seam = 1 - edge;
        if !near(hi[edge] - lo[edge], thickness)
            || lo[seam] < -TOL
            || hi[seam] > extents[seam] + TOL
            || hi[seam] - lo[seam] <= TOL
            || extents[edge] <= thickness + TOL
        {
            return None;
        }
        if near(lo[edge], 0.) {
            Some((edge, 0., thickness))
        } else if near(hi[edge], extents[edge]) {
            Some((edge, extents[edge], extents[edge] - thickness))
        } else {
            None
        }
    });
    let (edge, outer, inner) = edges.next().ok_or_else(|| {
        invalid("Align the full batten end with a panel edge and match its cross-section thickness to the panel")
    })?;
    if edges.next().is_some() {
        return Err(invalid(
            "The batten meets two panel edges; move it along one edge to choose the miter",
        ));
    }

    let axes = [panel.u, panel.v];
    let seam = 1 - edge;
    let n = panel.normal();
    let e = axes[seam];
    let y = axes[edge];
    let start = lo[seam].max(0.);
    let end = hi[seam].min(extents[seam]);
    let from = if positive {
        [0., outer]
    } else {
        [thickness, outer]
    };
    let to = if positive {
        [thickness, inner]
    } else {
        [0., inner]
    };
    let [panel_cut, batten_cut] = miter_polygons(from, to);
    let prism = |polygon: Vec<[f64; 2]>, start: f64, end: f64| {
        let reversed = dot(cross(n, y), e) < 0.;
        CutPrism {
            origin: std::array::from_fn(|i| panel.origin[i] + e[i] * start),
            u: if reversed { y } else { n },
            v: if reversed { n } else { y },
            polygon: if reversed {
                polygon.into_iter().rev().map(|[a, b]| [b, a]).collect()
            } else {
                polygon
            },
            circle: None,
            slot: None,
            profile: vec![],
            sweep: e.map(|value| value * (end - start)),
        }
    };
    Ok(PanelJointCorner {
        block_mm: [thickness, thickness, end - start],
        // The panel may run past the batten. Only the batten tool can extend
        // past the seam endpoints without removing unrelated panel material.
        cut_a: vec![prism(panel_cut, start, end)],
        cut_b: vec![prism(batten_cut, start - MARGIN_MM, end + MARGIN_MM)],
    })
}

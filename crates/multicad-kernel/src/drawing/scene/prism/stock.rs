//! Orthogonal stock with parallel through bores. Between successive axial
//! faces the section is constant, even if it has several disjoint islands.
use super::*;
use multicad_rust_kernel::{
    normal_sweep::Edge as Profile,
    orthogonal_section::{Edge as Cut, Options},
};

fn profile(edge: Cut) -> Option<Edge> {
    Some(Edge::Planar(match edge {
        Cut::Line([a, b]) => Profile::Line { a, b },
        Cut::Arc {
            center,
            radius,
            sweep_rad,
            ..
        } if sweep_rad.abs() == std::f64::consts::TAU => Profile::Circle {
            center,
            radius_mm: radius,
            clockwise: sweep_rad < 0.,
        },
        _ => return None,
    }))
}

impl Prism {
    pub(in crate::drawing::scene) fn stepped_stock(
        solid: &Solid,
        view: &View,
    ) -> Option<Result<Box<dyn Member>, GeometryError>> {
        let (body, frame) = solid.orthogonal_body()?;
        let stock = body.drawing_stock();
        let bore_axis = |face: usize| stock.faces[face].normal.iter().position(|&n| n != 0.);
        let axis = bore_axis(stock.through_bores.first()?.faces[0])?;
        if !stock.slots.is_empty()
            || !stock.pockets.is_empty()
            || stock
                .through_bores
                .iter()
                .any(|b| bore_axis(b.faces[0]) != Some(axis))
        {
            return None;
        }
        let tolerance = solid.geometry_policy().linear_tolerance_mm;
        let mut levels = Vec::new();
        let mut rims = Vec::new();
        let point =
            |p: P3| view.point(add(frame.point([p[0], p[1]]), scaled(frame.normal(), p[2])));
        for face in stock.faces.iter().filter(|face| face.normal[axis] != 0.) {
            levels.push(face.rings.first()?.first()?[axis]);
            for ring in &face.rings {
                for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    rims.push(Segment(point(a), point(b)));
                }
            }
        }
        levels.sort_by(f64::total_cmp);
        levels.dedup();
        // Bound repeated section work independently of the output curve budget.
        if levels.len() < 3 || levels.len().saturating_mul(stock.cells.len()) > 2_000_000 {
            return None;
        }
        let mut bands = Vec::new();
        let mut remaining = 100_000;
        for pair in levels.windows(2) {
            let [lo, hi] = [pair[0], pair[1]];
            if hi - lo <= 2. * tolerance {
                return None;
            }
            let wires = body
                .section(Options {
                    axis,
                    depth_mm: lo.midpoint(hi),
                    windows_mm: [None; 2],
                    tolerance_mm: tolerance,
                    segment_limit: remaining,
                })
                .ok()?;
            if wires.is_empty() {
                continue;
            }
            let rings = wires
                .into_iter()
                .map(|wire| {
                    remaining -= wire.len();
                    wire.into_iter().map(profile).collect::<Option<Vec<_>>>()
                })
                .collect::<Option<Rings>>()?;
            bands.push(Band {
                rings,
                axis: [lo, hi],
            });
        }
        let mut axes = [frame.u, frame.v, frame.normal()];
        axes.rotate_left((axis + 1) % 3);
        Some(
            Self::new(
                view.point(frame.origin),
                axes.map(|a| view.vector(a)),
                bands,
                tolerance,
            )
            .map(|mut prism| {
                prism.stock_rims = Some(rims);
                Box::new(prism) as Box<dyn Member>
            }),
        )
    }
}

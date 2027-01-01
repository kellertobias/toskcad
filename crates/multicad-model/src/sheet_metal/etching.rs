//! Non-cutting artwork. Exact sketch curves drive both DXF routes. Sampled
//! coordinates are used solely to paint the folded and developed views.
use super::{SheetLayout, dot, flat_contours};
use crate::{ModelError, error, sheet_forming::FlatFrame};
use multicad_core::{
    document::{Document, EntityId},
    manufacturing::{PlanarEdge, PlanarLoop},
    model::{self, CutoutFace, EtchSide, SheetEtching},
    sketch::Geometry,
    sketch_regions::{Edge, ExactCurve, PointLocation, RegionQueries},
};
use multicad_kernel::{GeometryPolicy, PlaneFrame};
use multicad_precision::PortableMath as _;
use multicad_solver::EvaluatedSketch;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct EtchStroke {
    pub sketch: EntityId,
    pub side: EtchSide,
    pub face: CutoutFace,
    pub flat_curve: ExactCurve,
    pub flat_mm: Vec<[f64; 2]>,
    pub world_mm: Vec<[f64; 3]>,
    /// A view looking at this side from outside sees flat X reversed.
    pub(crate) reflected: bool,
}

fn edge(curve: ExactCurve, authored: EntityId) -> Edge {
    Edge {
        authored,
        fragment: None,
        reversed: false,
        curve,
    }
}

pub(crate) fn boundary(wire: &PlanarLoop, id: EntityId) -> Vec<Edge> {
    wire.edges
        .iter()
        .map(|e| {
            edge(
                match *e {
                    PlanarEdge::Line { a, b } => ExactCurve::Line { a, b },
                    PlanarEdge::Arc {
                        a,
                        center,
                        sweep_rad,
                        ..
                    } if (sweep_rad.abs() - std::f64::consts::TAU).abs() < 1e-9 => {
                        ExactCurve::Circle {
                            center,
                            radius_mm: (a[0] - center[0]).portable_hypot(a[1] - center[1]),
                        }
                    }
                    PlanarEdge::Arc {
                        center,
                        a,
                        b,
                        sweep_rad,
                    } => ExactCurve::Arc {
                        center,
                        a,
                        b,
                        clockwise: sweep_rad < 0.,
                    },
                },
                id,
            )
        })
        .collect()
}

fn projected(g: &Geometry, map: impl Fn([f64; 2]) -> [f64; 2], mirrored: bool) -> ExactCurve {
    match *g {
        Geometry::Line { a, b, .. } => ExactCurve::Line {
            a: map(a),
            b: map(b),
        },
        Geometry::Arc {
            a,
            b,
            center,
            clockwise,
            ..
        } => ExactCurve::Arc {
            a: map(a),
            b: map(b),
            center: map(center),
            clockwise: clockwise ^ mirrored,
        },
        Geometry::Circle {
            center, radius_mm, ..
        } => ExactCurve::Circle {
            center: map(center),
            radius_mm,
        },
        Geometry::BSpline {
            ref poles,
            ref basis,
            ..
        } => ExactCurve::BSpline {
            poles: poles.iter().copied().map(map).collect(),
            basis: basis.clone(),
        },
        Geometry::Rectangle { .. } => unreachable!("solver expands rectangles into lines"),
    }
}

// One point inside the face and no boundary contact proves the entire
// continuous curve is inside, including between displayed samples.
fn contained(
    curve: &ExactCurve,
    boundaries: &[(bool, Vec<Edge>)],
    queries: &dyn RegionQueries,
    tolerance: f64,
) -> Result<bool, String> {
    let point = match curve {
        ExactCurve::Line { a, .. } | ExactCurve::Arc { a, .. } => *a,
        ExactCurve::Circle { center, radius_mm } => [center[0] + radius_mm, center[1]],
        ExactCurve::BSpline { poles, .. } => poles[0],
    };
    for (outer, edges) in boundaries {
        let expected = if *outer {
            PointLocation::Inside
        } else {
            PointLocation::Outside
        };
        if queries
            .classify_boundary(edges, point, tolerance)
            .map_err(|e| e.message)?
            != expected
        {
            return Ok(false);
        }
        for e in edges {
            let hits = queries
                .intersections(curve, &e.curve, tolerance)
                .map_err(|e| e.message)?;
            if hits.overlap || !hits.points.is_empty() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

struct Face {
    face: CutoutFace,
    flat: FlatFrame,
    plane: PlaneFrame,
    normal: [f64; 3],
    contour: Vec<Edge>,
}

fn faces(layout: &SheetLayout) -> Result<Vec<Face>, ModelError> {
    let feature = layout.forming_feature;
    let mut faces = vec![Face {
        face: CutoutFace::Base,
        flat: FlatFrame::BASE,
        plane: layout.frame,
        normal: layout.thickness_direction,
        contour: boundary(&crate::sheet_unfold::base_outline(layout)?, feature),
    }];
    for placed in &layout.flanges {
        let f = &placed.flange;
        let face = CutoutFace::Flange {
            index: f.index as u32,
        };
        let (plane, normal) = layout
            .space()
            .face_frame(face, &layout.flanges)
            .map_err(|e| error(Some(feature), e))?;
        let flat = FlatFrame::flange(
            placed,
            f.leg_offset_mm(layout.thickness_mm, layout.k_factor),
        );
        let quad = flat.quad(placed.width, f.leg_mm);
        let contour = (0..4)
            .map(|i| {
                edge(
                    ExactCurve::Line {
                        a: quad[i],
                        b: quad[(i + 1) % 4],
                    },
                    feature,
                )
            })
            .collect();
        faces.push(Face {
            face,
            flat,
            plane,
            normal,
            contour,
        });
    }
    Ok(faces)
}

fn delta(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

pub(crate) fn place_etchings(
    document: &Document,
    layout: &SheetLayout,
    marks: &[SheetEtching],
    policy: GeometryPolicy,
    queries: &dyn RegionQueries,
    mut solve: impl FnMut(EntityId) -> Result<EvaluatedSketch, ModelError>,
) -> Result<Vec<EtchStroke>, ModelError> {
    let owner = layout.forming_feature;
    let mut strokes = vec![];
    let mut sketches = BTreeMap::new();
    let mut budget = 8_000_000usize;
    let mut sample_budget = 1_000_000usize;
    let faces = faces(layout)?;
    let cut = flat_contours(layout, policy).map_err(|e| error(Some(owner), e))?;
    let mut boundaries: Vec<_> = cut
        .loops
        .iter()
        .map(|w| (w.outer, boundary(w, owner)))
        .collect();
    let tol = policy.linear_tolerance_mm;
    let t = layout.thickness_mm;
    for &SheetEtching { sketch, side } in marks {
        let err = |message: &str| error(Some(sketch), format!("Laser etching: {message}"));
        let source = match sketches.entry(sketch) {
            std::collections::btree_map::Entry::Vacant(v) => v.insert(solve(sketch)?),
            std::collections::btree_map::Entry::Occupied(o) => o.into_mut(),
        };
        let chart =
            model::developed_sheet_sketch(document, sketch).map_err(|e| error(Some(sketch), e))?;
        if chart.is_some_and(|c| c.forming != owner) {
            return Err(err("Choose a sketch on this sheet."));
        }
        let mut candidates = vec![];
        for face in &faces {
            let distance = dot(delta(source.frame.origin, face.plane.origin), face.normal);
            if let Some(chart) = chart {
                if chart.face != face.face {
                    continue;
                }
            } else if dot(source.frame.n, face.normal).abs() < 1. - 1e-9 {
                continue;
            }
            candidates.push((distance.abs().min((distance - t).abs()), face));
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let construction = source
            .solved()
            .ok_or_else(|| err("Choose a solved sketch."))?
            .curves
            .iter()
            .filter(|c| c.construction)
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        let mut curves = source.geometry().map_err(|e| error(Some(sketch), e))?;
        curves.retain(|c| !construction.contains(&c.id()));
        if curves.is_empty() {
            return Err(err("Draw a curve or text outside construction mode."));
        }
        let mut selected = None;
        let mut max_distance = if chart.is_none()
            && multicad_core::sketch_regions::supporting_face(document, sketch).is_some()
        {
            tol
        } else {
            f64::INFINITY
        };
        for (distance, face) in candidates {
            // Prefer a coincident face over a projection. Never silently move
            // a face-attached sketch to a different parallel leg.
            if distance > max_distance {
                break;
            }
            let map = |uv| {
                if chart.is_some() {
                    return uv;
                }
                let d = delta(source.frame.point(uv), face.plane.origin);
                face.flat
                    .point([dot(d, face.plane.u), dot(d, face.plane.v)])
            };
            let mirrored = chart.is_none()
                && ((dot(source.frame.n, face.plane.normal()) < 0.) ^ face.flat.reflected());
            boundaries.push((true, face.contour.clone()));
            let work = curves
                .len()
                .saturating_mul(boundaries.iter().map(|(_, e)| e.len()).sum::<usize>());
            budget = budget
                .checked_sub(work)
                .ok_or_else(|| err("Split complex artwork into simpler marks."))?;
            let mut projected_curves = Vec::new();
            for curve in &curves {
                let exact = projected(curve, map, mirrored);
                if !contained(&exact, &boundaries, queries, tol).map_err(|e| err(&e))? {
                    break;
                }
                projected_curves.push(exact);
            }
            boundaries.pop();
            if projected_curves.len() != curves.len() {
                continue;
            }
            if selected.is_some() {
                return Err(err(
                    "Ambiguous sheet face. Sketch directly on the desired face.",
                ));
            }
            let mut paths = Vec::new();
            for (g, flat_curve) in curves.iter().zip(projected_curves) {
                let segments = g.segments();
                let first = segments
                    .first()
                    .ok_or_else(|| err("The curve cannot be displayed."))?[0];
                sample_budget = sample_budget
                    .checked_sub(segments.len() + 1)
                    .ok_or_else(|| err("Too many artwork points."))?;
                let flat_mm = std::iter::once(first)
                    .chain(segments.into_iter().map(|s| s[1]))
                    .map(map)
                    .collect::<Vec<_>>();
                let world_mm = flat_mm
                    .iter()
                    .map(|&uv| {
                        let p = face.plane.point(face.flat.coordinates(uv));
                        let h = if side == EtchSide::Front { t } else { 0. };
                        std::array::from_fn(|i| p[i] + face.normal[i] * h)
                    })
                    .collect();
                let reflected = (dot(layout.frame.normal(), layout.thickness_direction) < 0.)
                    ^ (side == EtchSide::Back);
                paths.push(EtchStroke {
                    sketch,
                    side,
                    face: face.face,
                    flat_curve,
                    flat_mm,
                    world_mm,
                    reflected,
                });
            }
            max_distance = distance + tol;
            selected = Some(paths);
        }
        strokes.extend(selected.ok_or_else(|| {
            err("Place the whole sketch on one flat face or flange leg, clear of cuts and bends.")
        })?);
    }
    Ok(strokes)
}

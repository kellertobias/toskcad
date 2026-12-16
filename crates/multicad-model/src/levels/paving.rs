//! Vertical stock below a piecewise planar finished path.
use super::*;
type Point = [f64; 2];
type Face = Vec<[f64; 3]>;
const DEPTH: f64 = 80.;

// Cut a convex cell at a grade break, sharing identical intersection vertices.
fn split(cell: &[Point], distance: impl Fn(Point) -> f64) -> [Vec<Point>; 2] {
    let mut halves = [vec![], vec![]];
    for (&a, &b) in cell.iter().zip(cell.iter().cycle().skip(1)) {
        let (da, db) = (distance(a), distance(b));
        if da <= 1e-8 {
            halves[0].push(a);
        }
        if da >= -1e-8 {
            halves[1].push(a);
        }
        if da.abs() > 1e-8 && db.abs() > 1e-8 && da.is_sign_negative() != db.is_sign_negative() {
            let p = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * da / (da - db));
            for h in &mut halves {
                h.push(p);
            }
        }
    }
    halves
}

// A patch consists of a level centre and four planar aprons. Split only cells
// crossing a boundary so a small patch cannot fragment the entire route.
fn drape(cell: Vec<Point>, ground: &model::GroundDefinition) -> Vec<Face> {
    let mut base = vec![cell];
    let mut finished = vec![];
    for patch in &ground.patches {
        let mut remaining = vec![];
        let d = |p: Point, i: usize| (p[i] - patch.center_mm[i]) / patch.half_size_mm[i];
        for mut ring in base {
            if (0..2).any(|axis| {
                [-1., 1.]
                    .iter()
                    .any(|sign| ring.iter().all(|&p| sign * d(p, axis) >= 1.))
            }) {
                remaining.push(ring);
                continue;
            }
            for axis in 0..2 {
                for sign in [-1., 1.] {
                    let [inside, outside] = split(&ring, |p| {
                        sign * (p[axis] - patch.center_mm[axis]) - patch.half_size_mm[axis]
                    });
                    if outside.len() >= 3 {
                        remaining.push(outside);
                    }
                    ring = inside;
                }
            }
            if ring.len() < 3 {
                continue;
            }
            // Each apron occupies the sector in which its signed axis is largest.
            for axis in 0..2 {
                for sign in [-1., 1.] {
                    let [mut apron, _] = split(&ring, |p| 0.5 - sign * d(p, axis));
                    for side in [-1., 1.] {
                        let [a, _] = split(&apron, |p| side * d(p, 1 - axis) - sign * d(p, axis));
                        apron = a;
                    }
                    if apron.len() >= 3 {
                        finished.push(apron);
                    }
                }
            }
            for axis in 0..2 {
                for sign in [-1., 1.] {
                    let [a, _] = split(&ring, |p| sign * d(p, axis) - 0.5);
                    ring = a;
                }
            }
            if ring.len() >= 3 {
                finished.push(ring);
            }
        }
        base = remaining;
    }
    finished
        .into_iter()
        .chain(base)
        .map(|p| {
            p.into_iter()
                .map(|[x, y]| [x, y, ground.height_at([x, y])])
                .collect()
        })
        .collect()
}

fn facets(p: &model::ResolvedPaving) -> Vec<Face> {
    let mut faces = vec![];
    let last = p.outline.len() - 1;
    for i in 0..p.route.len() - 1 {
        let [a, b, c, d] = [
            p.outline[i],
            p.outline[last - i],
            p.outline[last - i - 1],
            p.outline[i + 1],
        ];
        if let Some(ground) = &p.ground {
            faces.extend(drape(vec![a, b, c, d], ground));
        } else {
            let lift = |[x, y]: Point, k: usize| [x, y, p.elevations[k]];
            let (a, b, c, d) = (lift(a, i), lift(b, i), lift(c, i + 1), lift(d, i + 1));
            if p.route.len() == 2 || p.elevations[i] == p.elevations[i + 1] {
                faces.push(vec![a, b, c, d]);
            } else {
                faces.extend([vec![a, b, c], vec![a, c, d]]);
            }
        }
    }
    faces
}

fn profile(face: &Face) -> CurvedProfile {
    let [x, y, z] = face[0];
    let [a, b, c] = face[1];
    let [d, e, f] = face[face.len() - 1];
    let det = (a - x) * (e - y) - (b - y) * (d - x);
    let dx = ((c - z) * (e - y) - (b - y) * (f - z)) / det;
    let dy = ((a - x) * (f - z) - (c - z) * (d - x)) / det;
    let slope = dx.portable_hypot(dy);
    let (co, si) = if slope == 0. {
        (1., 0.)
    } else {
        (dx / slope, dy / slope)
    };
    let stretch = 1f64.portable_hypot(slope);
    let points = face
        .iter()
        .map(|p| {
            let (u, v) = (p[0] - x, p[1] - y);
            [(u * co + v * si) * stretch, v * co - u * si]
        })
        .collect::<Vec<_>>();
    CurvedProfile {
        frame: PlaneFrame {
            origin: [x, y, z - DEPTH],
            u: [co / stretch, si / stretch, slope / stretch],
            v: [-si, co, 0.],
        },
        outer: closed(&points),
        holes: vec![],
    }
}
pub(crate) fn build_paving(
    document: &Document,
    params: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let path = model::read_paving(document, id)
        .and_then(|p| p.resolve(document, params))
        .map_err(|e| error(Some(id), e))?;
    let mut pieces = vec![];
    for (i, face) in facets(&path).iter().enumerate() {
        if interrupt.is_some_and(|stop| stop()) {
            return Err(error(Some(id), "Paving preview superseded"));
        }
        let profile = profile(face);
        let roles = named(id, &format!("paving.{i}"), face.len());
        let rise = [0., 0., DEPTH];
        let solid = match backend {
            GeometryBackend::Rust => {
                Solid::rust_extrude_linear_named(&profile, rise, 0., id, &roles, policy)
            }
            GeometryBackend::OpenCascade => {
                Solid::extrude_curved_profile_vector_named(&profile, rise, id, &roles, policy)
            }
        }
        .map_err(|e| error(Some(id), e))?;
        pieces.push(solid);
    }
    if pieces.len() == 1 {
        return Ok(pieces.remove(0));
    }
    crate::compound_cutouts::union(&pieces, id, policy, interrupt)
}

/// Annotate only visible ramp bodies. In section the arrow sits above the
/// actual sloping top edge, in plan it runs along the centreline.
pub(crate) fn ramp_vectors(
    doc: &Document,
    view: &multicad_core::drawings::DrawingView,
    parts: &std::collections::BTreeSet<EntityId>,
    vectors: &mut Vec<DrawingVector>,
    labels: &mut Vec<multicad_core::drawings::SourceLabel>,
) -> Result<(), ModelError> {
    use multicad_core::drawings::{SourceLabel, scale_factor, view_coordinates};
    if matches!(view.kind, ViewKind::Detail { .. }) {
        return Ok(());
    }
    let plan = view.frame.u[2].abs() < 1e-8 && view.frame.v[2].abs() < 1e-8;
    let scale = scale_factor(view.scale);
    for &part in parts {
        let Some(id) = feature_of(doc, part, model::PAVING_TYPE) else {
            continue;
        };
        if !vectors
            .iter()
            .any(|v| v.source == part && (plan || v.role == VectorRole::Section))
        {
            continue;
        }
        let path = model::read_paving(doc, id).map_err(|e| error(Some(id), e))?;
        if path.kind != model::PavingKind::Ramp {
            continue;
        }
        let params = multicad_core::parameters::evaluate(doc).map_err(|e| error(Some(id), e))?;
        let ramp = path.resolve(doc, &params).map_err(|e| error(Some(id), e))?;
        let at = |i: usize| {
            view_coordinates(
                view,
                [ramp.route[i][0], ramp.route[i][1], ramp.elevations[i]],
            )
        };
        let (a, b) = if ramp.grade_percent() > 0. {
            (at(0), at(1))
        } else {
            (at(1), at(0))
        };
        let len = (b[0] - a[0]).portable_hypot(b[1] - a[1]);
        if len < 1e-5 || (!plan && (b[0] - a[0]).abs() < ramp.run_mm * 0.999) {
            continue;
        }
        let u = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let side = if u[0] < 0. { -1. } else { 1. };
        let v = [-u[1] * side, u[0] * side];
        let offset = if plan { 0. } else { 3. / scale };
        let point = |s: f64, h: f64| -> Point {
            std::array::from_fn(|i| a[i] + s * u[i] + (offset + h) * v[i])
        };
        let tip = point(0.85 * len, 0.);
        let size = (3. / scale).min(len * 0.18);
        for from in [
            point(0.15 * len, 0.),
            point(0.85 * len - size, size * 0.5),
            point(0.85 * len - size, -size * 0.5),
        ] {
            vectors.push(DrawingVector {
                color_rgb: None,
                source: part,
                material_part: part,
                role: VectorRole::Visible,
                curve: VectorCurve::Line { a: from, b: tip },
                preview_mm: vec![from, tip],
                line_width_mm: 0.18,
            });
        }
        let mut position = point(len * 0.5, 4. / scale);
        position[0] -= 5. / scale;
        labels.push(SourceLabel {
            source: part,
            at_mm: position,
            text: format!("{:.1}%", ramp.grade_percent().abs()),
        });
    }
    Ok(())
}

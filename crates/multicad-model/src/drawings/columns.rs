//! Member outlines take precedence over intersecting wall layers in the
//! drawing, without changing either source Part. Preview and PDF consume
//! the same clipped vectors in the drawing plane.
use super::*;
use crate::walls::{DEFAULT_PLAN_CUT_MM, WallCut};
use multicad_core::model;
type Point = [f64; 2];

pub(super) fn configure(
    document: &Document,
    view: &DrawingView,
    bodies: &[DrawingBody<'_>],
    properties: &mut [materials::EffectiveProperties],
    cuts: &mut Vec<WallCut>,
) -> Result<BTreeSet<EntityId>, ModelError> {
    let mut columns = BTreeSet::new();
    let f = &view.frame;
    let down = f.u[0] * f.v[1] - f.u[1] * f.v[0] > 1. - 1e-9;
    for (index, body) in bodies.iter().enumerate() {
        let Some(EntityData::Part { features, .. }) =
            document.get(body.material_part).map(|e| &e.data)
        else {
            continue;
        };
        let Some(&id) = features.first() else {
            continue;
        };
        let Some(EntityData::Feature {
            definition,
            suppressed: false,
            ..
        }) = document.get(id).map(|e| &e.data)
        else {
            continue;
        };
        match definition.type_id.as_str() {
            model::STRUCTURAL_TYPE => {
                let member =
                    model::read_structural(document, id).map_err(|e| error(Some(id), e))?;
                let model::StructuralKind::Column { hatch, .. } = member.kind else {
                    continue;
                };
                properties[index].hatch = Some(hatch);
                columns.insert(body.identity);
            }
            model::CURTAIN_TYPE => {
                properties[index].hatch = Some(materials::HatchStyle {
                    pattern: HatchPattern::None,
                    ..Default::default()
                });
            }
            _ => continue,
        }
        if down && view.kind == ViewKind::Projection {
            let bounds = body
                .shape
                .solid()
                .bounds()
                .map_err(|e| error(Some(id), e))?;
            let base = bounds.min[2];
            cuts.push(WallCut {
                index,
                feature: id,
                base_z: base,
                cut_z: base
                    + if definition.type_id == model::CURTAIN_TYPE {
                        DEFAULT_PLAN_CUT_MM.min((bounds.max[2] - base) * 0.5)
                    } else {
                        DEFAULT_PLAN_CUT_MM
                    },
                top_z: bounds.max[2],
                curved: false,
                stair_section: false,
            });
        }
    }
    Ok(columns)
}
fn side(a: Point, b: Point, p: Point) -> f64 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}
fn lerp(a: Point, b: Point, t: f64) -> Point {
    std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
}
fn edges(p: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    p.iter().copied().zip(p.iter().copied().cycle().skip(1))
}
/// Return the interval strictly inside a CCW convex section.
fn inside(mask: &[Point], a: Point, b: Point) -> Option<(f64, f64)> {
    let (mut lo, mut hi) = (0f64, 1f64);
    for (p, q) in edges(mask) {
        let (s, t) = (side(p, q, a), side(p, q, b));
        if s <= 0. && t <= 0. {
            return None;
        }
        if s < 0. {
            lo = lo.max(s / (s - t))
        }
        if t < 0. {
            hi = hi.min(s / (s - t))
        }
        if lo >= hi {
            return None;
        }
    }
    Some((lo, hi))
}
fn subtract(v: DrawingVector, mask: &[Point], out: &mut Vec<DrawingVector>) {
    match v.curve {
        VectorCurve::Line { a, b } => {
            let Some((lo, hi)) = inside(mask, a, b) else {
                out.push(v);
                return;
            };
            for (s, t) in [(0., lo), (hi, 1.)] {
                if t - s <= 1e-10 {
                    continue;
                }
                let (a, b) = (lerp(a, b, s), lerp(a, b, t));
                out.push(DrawingVector {
                    curve: VectorCurve::Line { a, b },
                    preview_mm: vec![a, b],
                    ..v.clone()
                });
            }
        }
        VectorCurve::HatchTriangle { points } => {
            if edges(mask).any(|(a, b)| points.iter().all(|p| side(a, b, *p) <= 0.)) {
                out.push(v);
                return;
            }
            // At each half plane the outside fragment is final. Only
            // the part still inside can be intersected by the next side.
            let mut polygon = points.to_vec();
            for (p, q) in edges(mask) {
                let (mut outside, mut keep) = (vec![], vec![]);
                for (a, b) in edges(&polygon) {
                    let (s, t) = (side(p, q, a), side(p, q, b));
                    if s >= 0. {
                        keep.push(a)
                    }
                    if s <= 0. {
                        outside.push(a)
                    }
                    if s * t < 0. {
                        let hit = lerp(a, b, s / (s - t));
                        keep.push(hit);
                        outside.push(hit);
                    }
                }
                for i in 2..outside.len() {
                    let points = [outside[0], outside[i - 1], outside[i]];
                    if side(points[0], points[1], points[2]).abs() > 1e-10 {
                        out.push(DrawingVector {
                            curve: VectorCurve::HatchTriangle { points },
                            preview_mm: points.to_vec(),
                            ..v.clone()
                        });
                    }
                }
                polygon = keep;
                if polygon.len() < 3 {
                    break;
                }
            }
        }
        _ => out.push(v),
    }
}
pub(super) fn clip(
    document: &Document,
    bodies: &[DrawingBody<'_>],
    columns: &BTreeSet<EntityId>,
    cuts: &[WallCut],
    vectors: &mut Vec<DrawingVector>,
) {
    if columns.is_empty() {
        return;
    }
    let walls: BTreeSet<_> = bodies
        .iter()
        .filter(|b| crate::walls::wall_feature(document, b.material_part).is_some())
        .map(|b| b.identity)
        .collect();
    if walls.is_empty() {
        return;
    }
    let spans: BTreeMap<_, _> = cuts
        .iter()
        .map(|c| (bodies[c.index].identity, *c))
        .collect();
    for column in columns {
        let points = vectors
            .iter()
            .filter(|v| v.source == *column && v.role == VectorRole::Section)
            .flat_map(|v| v.preview_mm.iter().copied())
            .collect::<Vec<_>>();
        let mask = model::convex_hull(&points);
        if mask.len() < 3 {
            continue;
        }
        let mut out = Vec::with_capacity(vectors.len());
        for v in vectors.drain(..) {
            if walls.contains(&v.source)
                && matches!(
                    v.role,
                    VectorRole::Hatch | VectorRole::Section | VectorRole::Visible
                )
                && spans
                    .get(column)
                    .zip(spans.get(&v.source))
                    .is_none_or(|(c, w)| w.cut_z >= c.base_z && w.cut_z < c.top_z)
            {
                subtract(v, &mask, &mut out)
            } else {
                out.push(v)
            }
        }
        *vectors = out;
    }
}

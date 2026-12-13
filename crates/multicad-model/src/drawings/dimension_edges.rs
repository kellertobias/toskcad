//! Reconcile visible native drawing vectors with persistent B-rep edges. A
//! projected overlap is pickable only where one exact edge is in front.
use super::*;
use multicad_core::{
    inspection::GeometryReference,
    references::{AnalyticGeometry, GeometryIntent, TopologyKey},
};
use std::f64::consts::TAU;

const MATCH_MM: f64 = 1e-5;
const MAX_TOPOLOGY: usize = 32_768;
const MAX_COMPARISONS: usize = 1_000_000;
const MAX_OVERLAPS: usize = 64;

pub(super) struct Budget {
    edges: usize,
    points: usize,
    topology: usize,
    comparisons: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            edges: MODEL_DIMENSION_EDGE_BUDGET,
            points: MODEL_DIMENSION_EDGE_PATH_POINT_BUDGET,
            topology: MAX_TOPOLOGY,
            comparisons: MAX_COMPARISONS,
        }
    }
}
impl Budget {
    pub(super) fn available(&self) -> bool {
        self.edges > 0 && self.points >= 2 && self.topology > 0 && self.comparisons > 0
    }
}

type P2 = [f64; 2];

fn dot<const N: usize>(a: [f64; N], b: [f64; N]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}
fn offset<const N: usize>(a: [f64; N], b: [f64; N]) -> [f64; N] {
    std::array::from_fn(|i| a[i] - b[i])
}

#[derive(Clone, Copy)]
enum Curve {
    Line {
        a: P2,
        b: P2,
    },
    Circle {
        center: P2,
        radius: f64,
        start: f64,
        sweep: f64,
    },
}
impl Curve {
    fn circle(center: P2, radius: f64, start: f64, sweep: f64) -> Self {
        let start = if sweep < 0. { start + sweep } else { start };
        Self::Circle {
            center,
            radius,
            start: start.rem_euclid(TAU),
            sweep: sweep.abs().min(TAU),
        }
    }

    fn from_vector(vector: &DrawingVector) -> Option<Self> {
        match vector.curve {
            VectorCurve::Line { a, b } => Some(Self::Line { a, b }),
            VectorCurve::Ellipse {
                center,
                u,
                v,
                major_mm,
                minor_mm,
                start_rad,
                end_rad,
            } if (major_mm - minor_mm).abs() <= MATCH_MM => {
                let orientation = (u[0] * v[1] - u[1] * v[0]).signum();
                Some(Self::circle(
                    center,
                    major_mm,
                    u[1].portable_atan2(u[0]) + orientation * start_rad,
                    orientation * (end_rad - start_rad),
                ))
            }
            _ => None,
        }
    }

    fn from_geometry(view: &DrawingView, geometry: AnalyticGeometry) -> Option<(Self, [f64; 2])> {
        let normal = view.frame.normal();
        let depth = |p| dot(normal, offset(p, view.frame.origin_mm));
        match geometry {
            AnalyticGeometry::Line { a_mm, b_mm } => Some((
                Self::Line {
                    a: view_coordinates(view, a_mm),
                    b: view_coordinates(view, b_mm),
                },
                [depth(a_mm), depth(b_mm)],
            )),
            AnalyticGeometry::CircularArc {
                frame,
                radius_mm,
                start_rad,
                sweep_rad,
            } if dot(normal, frame.u).abs() <= 1e-8 && dot(normal, frame.v).abs() <= 1e-8 => {
                let phase = dot(frame.u, view.frame.v).portable_atan2(dot(frame.u, view.frame.u));
                let orientation = dot(normal, frame.normal()).signum();
                Some((
                    Self::circle(
                        view_coordinates(view, frame.origin_mm),
                        radius_mm,
                        phase + orientation * start_rad,
                        orientation * sweep_rad,
                    ),
                    [depth(frame.origin_mm); 2],
                ))
            }
            _ => None,
        }
    }

    fn length(self) -> f64 {
        match self {
            Self::Line { a, b } => (b[0] - a[0]).portable_hypot(b[1] - a[1]),
            Self::Circle { radius, sweep, .. } => radius * sweep,
        }
    }

    fn point(self, t: f64) -> P2 {
        match self {
            Self::Line { a, b } => std::array::from_fn(|i| a[i] + t * (b[i] - a[i])),
            Self::Circle {
                center,
                radius,
                start,
                sweep,
            } => {
                let (s, c) = (start + t * sweep).portable_sin_cos();
                [center[0] + radius * c, center[1] + radius * s]
            }
        }
    }

    fn match_ranges(self, candidate: &Candidate, edge: usize, hits: &mut Vec<Span>) {
        let mut add = |range: [f64; 2], depth: [f64; 2]| {
            let [lo, hi] = [
                range[0].min(range[1]).max(0.),
                range[0].max(range[1]).min(1.),
            ];
            if (hi - lo) * self.length() > MATCH_MM {
                hits.push(Span {
                    edge,
                    range: [lo, hi],
                    depth,
                    stations: range,
                });
            }
        };
        match (self, candidate.curve) {
            (Self::Line { a, b }, Self::Line { a: c, b: d }) => {
                let length = self.length();
                let axis = offset(b, a).map(|p| p / length);
                let perpendicular = [-axis[1], axis[0]];
                let [c, d] = [offset(c, a), offset(d, a)];
                if [c, d]
                    .into_iter()
                    .all(|p| dot(p, perpendicular).abs() <= MATCH_MM)
                {
                    add(
                        [dot(c, axis) / length, dot(d, axis) / length],
                        candidate.depth,
                    );
                }
            }
            (
                Self::Circle {
                    center,
                    radius,
                    start,
                    sweep,
                },
                Self::Circle {
                    center: other,
                    radius: r,
                    start: from,
                    sweep: span,
                },
            ) if (radius - r).abs() <= MATCH_MM
                && dot(offset(center, other), offset(center, other)) <= MATCH_MM * MATCH_MM =>
            {
                if (TAU - span) * radius <= MATCH_MM {
                    add([0., 1.], candidate.depth);
                } else {
                    let from = (from - start).rem_euclid(TAU);
                    for turn in [-TAU, 0.] {
                        add(
                            [(from + turn) / sweep, (from + turn + span) / sweep],
                            candidate.depth,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

struct Candidate {
    source: EntityId,
    key: TopologyKey,
    geometry: AnalyticGeometry,
    curve: Curve,
    depth: [f64; 2],
}
struct Span {
    edge: usize,
    range: [f64; 2],
    stations: [f64; 2],
    depth: [f64; 2],
}
impl Span {
    fn depth_at(&self, t: f64) -> f64 {
        let fraction = (t - self.stations[0]) / (self.stations[1] - self.stations[0]);
        self.depth[0] + fraction * (self.depth[1] - self.depth[0])
    }
}

/// Divide combined drawing vectors at native edge ends. A single closest edge
/// must stay in front throughout each interval. Equal-depth or crossing edges
/// leave that interval without a pick target.
fn front(hits: &[Span], length: f64) -> Vec<(usize, [f64; 2])> {
    let mut stops: Vec<_> = hits.iter().flat_map(|hit| hit.range).collect();
    stops.sort_by(f64::total_cmp);
    stops.dedup();
    let mut visible = Vec::<(usize, [f64; 2])>::new();
    for pair in stops.windows(2) {
        let [lo, hi] = [pair[0], pair[1]];
        if (hi - lo) * length <= MATCH_MM {
            continue;
        }
        let mid = (lo + hi) / 2.;
        let overlapping = || {
            hits.iter()
                .filter(|hit| (hit.range[0]..=hit.range[1]).contains(&mid))
        };
        let Some(winner) = overlapping().max_by(|a, b| a.depth_at(mid).total_cmp(&b.depth_at(mid)))
        else {
            continue;
        };
        let shares_projection = overlapping().any(|other| {
            other.edge != winner.edge
                && (winner.depth_at(mid) - other.depth_at(mid) <= MATCH_MM
                    || [lo, hi]
                        .into_iter()
                        .any(|t| winner.depth_at(t) + MATCH_MM < other.depth_at(t)))
        });
        if !shares_projection {
            if let Some((edge, range)) = visible.last_mut()
                && *edge == winner.edge
                && range[1] == lo
            {
                range[1] = hi;
            } else {
                visible.push((winner.edge, [lo, hi]));
            }
        }
    }
    visible
}

pub(super) fn visible(
    snapshot: &crate::ModelSnapshot,
    document: &Document,
    view: &DrawingView,
    vectors: &[DrawingVector],
    budget: &mut Budget,
) -> Vec<ModelDimensionEdge> {
    if view.kind != ViewKind::Projection
        || view.guide.is_some()
        || !matches!(view.source, ViewSource::Model { .. })
    {
        return vec![];
    }
    let sources: BTreeMap<_, _> = vectors
        .iter()
        .filter(|v| v.role == VectorRole::Visible)
        .map(|v| v.source)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|source| {
            super::dimension_points::topology(snapshot, document, source)
                .map(|topology| (source, topology))
        })
        .collect();
    let elements = sources
        .values()
        .map(|topology| topology.elements.len())
        .sum::<usize>();
    if elements > budget.topology {
        return vec![];
    }
    budget.topology -= elements;
    let candidates: Vec<_> = sources
        .iter()
        .flat_map(|(&source, topology)| {
            topology.elements.iter().filter_map(move |element| {
                let geometry = element.geometry?;
                let (curve, depth) = Curve::from_geometry(view, geometry)?;
                (curve.length() > MATCH_MM).then_some(Candidate {
                    source,
                    key: element.key,
                    geometry,
                    curve,
                    depth,
                })
            })
        })
        .collect();
    if candidates.is_empty() {
        return vec![];
    }
    let mut result = BTreeMap::<usize, ModelDimensionEdge>::new();
    let mut unnamed = BTreeSet::new();
    for vector in vectors.iter().filter(|v| v.role == VectorRole::Visible) {
        if candidates.len() > budget.comparisons || budget.points < 2 {
            break;
        }
        let Some(curve) = Curve::from_vector(vector).filter(|curve| curve.length() > MATCH_MM)
        else {
            continue;
        };
        budget.comparisons -= candidates.len();
        let mut hits = Vec::new();
        for (edge, candidate) in candidates.iter().enumerate() {
            curve.match_ranges(candidate, edge, &mut hits);
            if hits.len() > MAX_OVERLAPS {
                break;
            }
        }
        if hits.len() > MAX_OVERLAPS {
            continue;
        }
        let comparisons = 4 * hits.len() * hits.len();
        if comparisons > budget.comparisons {
            break;
        }
        budget.comparisons -= comparisons;
        for (edge, [lo, hi]) in front(&hits, curve.length()) {
            let candidate = &candidates[edge];
            if candidate.source != vector.source || unnamed.contains(&edge) {
                continue;
            }
            let segments = match curve {
                Curve::Line { .. } => 1,
                Curve::Circle { .. } => {
                    (((hi - lo) * vector.preview_mm.len().saturating_sub(1) as f64).ceil() as usize)
                        .max(1)
                }
            };
            if segments >= budget.points {
                continue;
            }
            if let std::collections::btree_map::Entry::Vacant(slot) = result.entry(edge) {
                if budget.edges == 0 {
                    continue;
                }
                let topology = &sources[&candidate.source];
                let capture_cost = 4 * topology.elements.len();
                if capture_cost > budget.comparisons {
                    return result.into_values().collect();
                }
                budget.comparisons -= capture_cost;
                let Ok(mut intent) = GeometryIntent::capture(topology, candidate.key) else {
                    unnamed.insert(edge);
                    continue;
                };
                // The preview is derived and reproducible. A click assigns a new identity.
                intent.id = candidate.source;
                slot.insert(ModelDimensionEdge {
                    reference: GeometryReference {
                        source: candidate.source,
                        intent,
                    },
                    geometry: candidate.geometry,
                    hole: None,
                    visible_paths_mm: Vec::new(),
                });
                budget.edges -= 1;
            }
            let path: Vec<_> = (0..=segments)
                .map(|i| curve.point(lo + (hi - lo) * i as f64 / segments as f64))
                .collect();
            let paths = &mut result
                .get_mut(&edge)
                .expect("the matched target")
                .visible_paths_mm;
            if !paths.contains(&path) {
                budget.points -= path.len();
                paths.push(path);
            }
        }
    }
    result.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coincident_front_edges_and_crossing_depths_are_not_pickable() {
        let span = |edge, range, depth| Span {
            edge,
            range,
            stations: range,
            depth,
        };
        let split = [
            span(0, [0., 1.], [0., 0.]),
            span(1, [0., 0.5], [2., 2.]),
            span(2, [0.25, 0.5], [2., 2.]),
            span(3, [0.5, 1.], [2., 2.]),
        ];
        assert_eq!(front(&split, 100.), [(1, [0., 0.25]), (3, [0.5, 1.])]);

        let crossing = [span(0, [0., 1.], [0., 3.]), span(1, [0., 1.], [2., 0.])];
        assert!(front(&crossing, 100.).is_empty());
    }
}

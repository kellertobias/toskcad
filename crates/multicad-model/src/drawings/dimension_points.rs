//! Snap to real vertices on a native visible projection. The projected line
//! ends provide the visible locations, and current topology names the points.
use super::*;
use multicad_core::{
    inspection::GeometryReference,
    references::{AnalyticGeometry, GeometryIntent, TopologyKey, TopologyKind, TopologySnapshot},
};

const MAX_SOURCE_ELEMENTS: usize = 4096;
const MATCH_MM: f64 = 1e-5;

fn cell([u, v]: [f64; 2]) -> (i64, i64) {
    ((u / MATCH_MM).round() as i64, (v / MATCH_MM).round() as i64)
}

struct Candidate {
    topology: TopologySnapshot,
    key: TopologyKey,
    point: [f64; 3],
}

pub(super) fn topology(
    snapshot: &crate::ModelSnapshot,
    document: &Document,
    source: EntityId,
) -> Option<TopologySnapshot> {
    match &document.get(source)?.data {
        EntityData::Part { .. } => {
            let feature = snapshot.bodies.get(&source)?;
            let mut topology = snapshot.shapes.get(feature)?.topology.clone();
            topology.owner = source;
            Some(topology)
        }
        EntityData::Instance { component, .. }
            if matches!(document.get(*component)?.data, EntityData::Part { .. }) =>
        {
            Some(snapshot.occurrences.get(&source)?.topology.clone())
        }
        _ => None,
    }
}

pub(super) fn visible(
    snapshot: &crate::ModelSnapshot,
    document: &Document,
    view: &DrawingView,
    vectors: &[DrawingVector],
    limit: usize,
) -> Vec<ModelDimensionPoint> {
    if view.kind != ViewKind::Projection
        || view.guide.is_some()
        || !matches!(view.source, ViewSource::Model { .. })
    {
        return vec![];
    }
    let mut ends = BTreeMap::<EntityId, BTreeSet<(i64, i64)>>::new();
    for vector in vectors.iter().filter(|v| v.role == VectorRole::Visible) {
        if let VectorCurve::Line { a, b } = vector.curve {
            ends.entry(vector.source)
                .or_default()
                .extend([cell(a), cell(b)]);
        }
    }
    let normal = view.frame.normal();
    let mut front = BTreeMap::<_, (f64, Option<Candidate>)>::new();
    for (source, ends) in ends {
        let Some(topology) = topology(snapshot, document, source) else {
            continue;
        };
        if topology.elements.len() > MAX_SOURCE_ELEMENTS {
            continue;
        }
        for element in topology
            .elements
            .iter()
            .filter(|element| element.key.kind == TopologyKind::Vertex)
        {
            let Some(AnalyticGeometry::Point { position_mm }) = element.geometry else {
                continue;
            };
            let (x, y) = cell(view_coordinates(view, position_mm));
            if !(-1..=1).any(|dx| (-1..=1).any(|dy| ends.contains(&(x + dx, y + dy)))) {
                continue;
            }
            let depth: f64 = normal
                .into_iter()
                .zip(position_mm)
                .map(|(n, p)| n * p)
                .sum();
            let hit = front.entry((x, y)).or_insert((f64::NEG_INFINITY, None));
            if depth > hit.0 + MATCH_MM {
                *hit = (
                    depth,
                    Some(Candidate {
                        topology: topology.clone(),
                        key: element.key,
                        point: position_mm,
                    }),
                );
            } else if (depth - hit.0).abs() <= MATCH_MM {
                hit.1 = None;
            }
        }
    }
    front
        .into_values()
        .filter_map(|(_, hit)| hit)
        .filter_map(|hit| {
            let source = hit.topology.owner;
            let mut intent = GeometryIntent::capture(&hit.topology, hit.key).ok()?;
            // The pick publication is derived. A click assigns a new identity.
            intent.id = source;
            Some(ModelDimensionPoint {
                reference: GeometryReference { source, intent },
                world_mm: hit.point,
            })
        })
        .take(limit)
        .collect()
}

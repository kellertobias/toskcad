//! Reusable geometry references, annotations and plan views for example drawing books.
use multicad_core::{
    document::EntityId,
    drawings::*,
    inspection::GeometryReference,
    references::{AnalyticGeometry, GeometryIntent, ReferenceFrame, TopologyKind},
};
use multicad_model::Model;
type Error = Box<dyn std::error::Error>;

/// A planar face of a Part or Instance whose outward normal matches
/// `normal` and whose plane passes through coordinate `at` along it.
pub fn face(
    model: &Model,
    entity: EntityId,
    normal: [f64; 3],
    at: f64,
) -> Result<GeometryReference, Error> {
    let feature = model
        .snapshot()
        .bodies
        .get(&entity)
        .ok_or_else(|| format!("{entity} has no final body"))?;
    let mut topology = model.snapshot().shapes[feature].topology.clone();
    topology.owner = entity;
    let element = topology
        .elements
        .iter()
        .find(|e| {
            e.key.kind == TopologyKind::Face
                && matches!(e.geometry, Some(AnalyticGeometry::Plane { frame })
                    if frame.normal().iter().zip(normal).all(|(a, b)| (a - b).abs() < 1e-9)
                        && (frame.origin_mm.iter().zip(normal).map(|(o, n)| o * n).sum::<f64>() - at).abs() < 1e-6)
        })
        .ok_or_else(|| format!("Planar face {normal:?} at {at} is missing"))?;
    Ok(GeometryReference {
        source: entity,
        intent: GeometryIntent::capture(&topology, element.key)
            .map_err(|e| format!("Face {normal:?} at {at}: {e}"))?,
    })
}
pub fn dimension(
    view: EntityId,
    a: GeometryReference,
    b: GeometryReference,
    direction: LinearDirection,
    offset: f64,
) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Dimension {
            view,
            measure: Box::new(DimensionMeasure::Linear { a, b, direction }),
            offset_mm: offset,
            precision: 0,
            reference: false,
        },
    }
}
pub fn note(position: [f64; 2], text: &str) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Note {
            position_mm: position,
            text: text.into(),
        },
    }
}
/// A note centered on a paper point (2.5 mm monospaced text).
pub fn centered(paper: [f64; 2], text: &str) -> Annotation {
    let width = text.chars().count() as f64 * ANNOTATION_TEXT_MM * 0.6;
    note([paper[0] - width / 2., paper[1]], text)
}
pub fn view(
    name: &str,
    entities: Vec<EntityId>,
    origin: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
) -> DrawingView {
    DrawingView {
        id: EntityId::new(),
        name: name.into(),
        source: ViewSource::Model { entities },
        frame: ReferenceFrame {
            origin_mm: origin,
            u,
            v,
        },
        kind: ViewKind::Projection,
        position_mm: [150., 120.],
        scale: Scale {
            numerator: 1,
            denominator: 50,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.05,
        guide: None,
        equipment_categories: None,
    }
}

//! Stock frames for the native viewport, evaluated independently of display meshes.
use crate::ModelSnapshot;
use multicad_core::{
    document::{Document, EntityData, EntityId},
    materials::StockFrame,
    model::{self, GrainAxis, RigidPose},
    parameters::EvaluatedParameters,
    references::TopologySnapshot,
};
use std::collections::BTreeMap;

type Point = [f64; 3];

fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Point) -> Option<Point> {
    let length = dot(a, a).sqrt();
    (length.is_finite() && length > 1e-12).then(|| a.map(|v| v / length))
}

fn base_frame(
    document: &Document,
    parameters: &EvaluatedParameters,
    snapshot: &ModelSnapshot,
    part: EntityId,
    depth: usize,
) -> Option<(EntityId, EntityId, StockFrame)> {
    if let Some(feature) = model::panel_feature(document, part) {
        let frame = snapshot.panel_frames.get(&feature)?;
        let panel = model::read_panel(document, feature).ok()?;
        let resolved = model::resolve_panel(document, parameters, &panel).ok()?;
        let [u, v] = match resolved.grain {
            GrainAxis::V => [frame.v, frame.u.map(|value| -value)],
            GrainAxis::U | GrainAxis::Free => [frame.u, frame.v],
        };
        return Some((
            feature,
            resolved.stock,
            StockFrame {
                origin_mm: frame.origin,
                axes: [u, v, cross(u, v)],
                thickness_mm: model::stock_thickness(&resolved.stock_spec),
            },
        ));
    }
    if let Some(feature) = model::member_feature(document, part) {
        let path = *snapshot.member_paths.get(&feature)?;
        let source = model::read_member(document, feature).ok()?;
        let member = model::resolve_member(document, parameters, &source, path).ok()?;
        return Some((
            feature,
            source.stock,
            StockFrame {
                origin_mm: member.section_origin(member.start_offset_mm()),
                axes: [member.frame.axis, member.frame.x, member.frame.y],
                thickness_mm: member.section.height_mm,
            },
        ));
    }
    if let Some(feature) = model::sheet_feature(document, part) {
        let layout = snapshot.sheet_layouts.get(&feature)?;
        let u = layout.frame.u;
        let n = layout.thickness_direction;
        let stock = model::read_sheet(document, feature).ok()?.stock;
        return Some((
            feature,
            stock,
            StockFrame {
                origin_mm: layout.frame.origin,
                axes: [u, cross(n, u), n],
                thickness_mm: layout.thickness_mm,
            },
        ));
    }
    let EntityData::Part { features, .. } = &document.get(part)?.data else {
        return None;
    };
    let feature = *features.first()?;
    let source = model::read_scale(document, feature).ok()?;
    let model::ScaleInput::Component {
        component,
        owner,
        base,
    } = &source.input
    else {
        return None;
    };
    let (stock, input) = frame_at(document, parameters, snapshot, *component, depth + 1)?;
    let pose = match base {
        model::PlacementBase::Literal { pose } => *pose,
        model::PlacementBase::Previous { .. } => model::resolve_placement_base_with_snapshots(
            document,
            *owner,
            base,
            parameters,
            snapshot.stamp.revision,
            &topologies(snapshot),
        )
        .ok()?,
    };
    let (matrix, translation) = source
        .parameters
        .resolve(parameters)
        .ok()?
        .in_pose(pose)
        .ok()?
        .affine()
        .ok()?;
    Some((feature, stock, scaled(input, matrix, translation)?))
}

fn topologies(snapshot: &ModelSnapshot) -> BTreeMap<EntityId, TopologySnapshot> {
    let mut result: BTreeMap<_, _> = snapshot
        .shapes
        .iter()
        .map(|(id, shape)| (*id, shape.topology.clone()))
        .chain(
            snapshot
                .surface_shapes
                .iter()
                .map(|(id, shape)| (*id, shape.topology.clone())),
        )
        .chain(
            snapshot
                .occurrences
                .iter()
                .map(|(id, occurrence)| (*id, occurrence.topology.clone())),
        )
        .collect();
    result.extend(
        snapshot
            .body_sources
            .iter()
            .filter_map(|(&part, producer)| {
                let mut topology = snapshot.shapes.get(producer)?.topology.clone();
                topology.owner = part;
                Some((part, topology))
            }),
    );
    result
}

fn scaled(frame: StockFrame, matrix: [[f64; 3]; 3], translation: Point) -> Option<StockFrame> {
    let vector = |point| matrix.map(|row| dot(row, point));
    let origin: Point = vector(frame.origin_mm);
    let [u, v, n] = frame.axes.map(vector);
    // Keep shader coordinates in physical millimeters after an enlarge.
    let u = unit(u)?;
    let normal = unit(cross(u, v))?;
    let direction = if dot(normal, n) < 0. {
        normal.map(|v| -v)
    } else {
        normal
    };
    Some(StockFrame {
        origin_mm: std::array::from_fn(|i| origin[i] + translation[i]),
        axes: [u, cross(direction, u), direction],
        thickness_mm: frame.thickness_mm * dot(direction, n),
    })
}

/// Recover stock coordinates from the active native Part history. Material
/// removal keeps the stock frame. Occurrence placement is applied separately.
pub fn stock_frame(
    document: &Document,
    parameters: &EvaluatedParameters,
    snapshot: &ModelSnapshot,
    part: EntityId,
) -> Option<(EntityId, StockFrame)> {
    frame_at(document, parameters, snapshot, part, 0)
}

fn frame_at(
    document: &Document,
    parameters: &EvaluatedParameters,
    snapshot: &ModelSnapshot,
    part: EntityId,
    depth: usize,
) -> Option<(EntityId, StockFrame)> {
    if depth > 32 {
        return None;
    }
    let (base, stock, frame) = base_frame(document, parameters, snapshot, part, depth)?;
    let frame = frame_after_features(document, parameters, snapshot, part, base, frame)?;
    Some((stock, frame))
}

/// Carry authored coordinates through the active Part's placement features.
/// Removing or adding material preserves these coordinates.
pub(crate) fn frame_after_features(
    document: &Document,
    parameters: &EvaluatedParameters,
    snapshot: &ModelSnapshot,
    part: EntityId,
    base: EntityId,
    mut frame: StockFrame,
) -> Option<StockFrame> {
    let EntityData::Part { features, .. } = &document.get(part)?.data else {
        return None;
    };
    let head = snapshot.body_sources.get(&part)?;
    let start = features.iter().position(|id| *id == base)?;
    let end = features.iter().position(|id| id == head)?;
    if end < start {
        return None;
    }
    for &feature in &features[start + 1..end + 1] {
        let EntityData::Feature {
            definition,
            suppressed,
            ..
        } = &document.get(feature)?.data
        else {
            continue;
        };
        if *suppressed {
            continue;
        }
        match definition.type_id.as_str() {
            model::TRANSFORM_TYPE => {
                let source = model::read_transform(document, feature).ok()?;
                frame = frame.placed(source.parameters.resolve(parameters).ok()?);
            }
            model::ALIGN_TYPE => {
                let (source, references) = model::read_alignment(document, feature).ok()?;
                let pose = model::resolve_alignment(
                    document,
                    snapshot.stamp.revision,
                    parameters,
                    &source.parameters,
                    &references,
                    &topologies(snapshot),
                    RigidPose::default(),
                )
                .ok()?;
                frame = frame.placed(pose);
            }
            model::SCALE_TYPE => {
                let source = model::read_scale(document, feature).ok()?;
                let (matrix, translation) =
                    source.parameters.resolve(parameters).ok()?.affine().ok()?;
                frame = scaled(frame, matrix, translation)?;
            }
            _ => {}
        }
    }
    Some(frame)
}

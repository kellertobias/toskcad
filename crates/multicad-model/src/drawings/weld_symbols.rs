//! Model-owned callouts projected into a particular drawing view.
use super::DrawingBody;
use crate::{Model, ModelError, WeldRecord, error, weld_schedule::weld_annotation};
use multicad_core::{
    document::EntityId,
    drawings::{Annotation, DrawingView, SectionRange, ViewKind, ViewSource, view_coordinates},
    model::RigidPose,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Projection<'a> {
    pub records: &'a [WeldRecord],
    pub max_symbols: usize,
}

pub(super) fn project(
    model: &Model,
    view: &DrawingView,
    bodies: &[DrawingBody<'_>],
    projection: Projection<'_>,
) -> Result<Vec<Annotation>, ModelError> {
    if projection.records.is_empty() || !matches!(view.source, ViewSource::Model { .. }) {
        return Ok(vec![]);
    }
    let placements = member_placements(model, bodies, projection.records);
    let mut annotations = vec![];
    let mut coincident = BTreeMap::<[i64; 2], usize>::new();
    for (index, weld) in projection.records.iter().enumerate() {
        let [first, second] = weld.members;
        let Some((first, second)) = placements.get(&first).zip(placements.get(&second)) else {
            continue;
        };
        // A weld connects the model members at their relative placement.
        // Reusing both within a rigidly placed assembly preserves that joint;
        // independently moving one member does not display a false joint.
        for &pose in first.iter().filter(|pose| second.contains(pose)) {
            let point = pose.point(weld.joint_plane.0);
            let [u, v] = view_coordinates(view, point);
            if !inside_view(view, point, [u, v]) {
                continue;
            }
            if annotations.len() >= projection.max_symbols {
                return Err(error(
                    Some(view.id),
                    "Drawing weld callout publication budget exceeded; reduce the number of views or weld callouts",
                ));
            }
            let paper = view.paper_point([u, v]);
            let arrow = std::array::from_fn(|axis| paper[axis] - view.position_mm[axis]);
            // Separate labels at the same projected joint.
            let row = coincident
                .entry(arrow.map(|coordinate| (coordinate * 100.).round() as i64))
                .or_default();
            let elbow = [arrow[0] + 8., arrow[1] - 8. - 10. * *row as f64];
            *row += 1;
            annotations.push(weld_annotation(
                weld,
                weld.weld,
                [arrow, elbow],
                format!("{}. {}", index + 1, weld.mark),
            ));
        }
    }
    Ok(annotations)
}

fn member_placements(
    model: &Model,
    bodies: &[DrawingBody<'_>],
    welds: &[WeldRecord],
) -> BTreeMap<EntityId, Vec<RigidPose>> {
    let welded_parts: BTreeSet<_> = welds.iter().flat_map(|weld| weld.members).collect();
    let shown: BTreeSet<_> = bodies
        .iter()
        .filter(|body| welded_parts.contains(&body.material_part))
        .map(|body| (body.material_part, body.identity))
        .collect();
    let snapshot = model.snapshot();
    let mut placements = BTreeMap::<EntityId, Vec<RigidPose>>::new();
    let mut insert = |part, pose| {
        let found = placements.entry(part).or_default();
        if !found.contains(&pose) {
            found.push(pose);
        }
    };
    for &(part, identity) in &shown {
        if part == identity {
            insert(part, RigidPose::default());
        } else if let Some(occurrence) = snapshot.occurrences.get(&identity)
            && occurrence.component == part
        {
            insert(part, occurrence.pose);
        }
    }
    for leaf in snapshot.leaf_occurrences.values() {
        if shown.contains(&(leaf.component, leaf.path.root))
            || leaf
                .path
                .members
                .iter()
                .any(|&member| shown.contains(&(leaf.component, member)))
        {
            insert(leaf.component, leaf.pose);
        }
    }
    placements
}

fn inside_view(view: &DrawingView, point: [f64; 3], [u, v]: [f64; 2]) -> bool {
    const TOLERANCE_MM: f64 = 1e-5;
    match view.kind {
        ViewKind::Projection => true,
        ViewKind::Detail {
            radius_mm, window, ..
        } => {
            let [x, y] = view.detail_center();
            let shown = if let Some(h) = window.and_then(|w| w.half_height_mm) {
                (u - x).abs() <= radius_mm + TOLERANCE_MM && (v - y).abs() <= h + TOLERANCE_MM
            } else {
                (u - x).powi(2) + (v - y).powi(2) <= (radius_mm + TOLERANCE_MM).powi(2)
            };
            let n = view.frame.normal();
            let depth = (0..3)
                .map(|i| n[i] * (point[i] - view.frame.origin_mm[i]))
                .sum();
            shown
                && view
                    .detail_crop()
                    .is_none_or(|crop| crop.contains([u, v, depth], TOLERANCE_MM))
        }
        ViewKind::Section {
            offset_mm,
            range,
            window,
        } => {
            let inside = |coordinate, bounds: Option<[f64; 2]>| {
                bounds.is_none_or(|[min, max]| {
                    coordinate >= min - TOLERANCE_MM && coordinate <= max + TOLERANCE_MM
                })
            };
            let depth: f64 = view
                .frame
                .normal()
                .into_iter()
                .zip(point.into_iter().zip(view.frame.origin_mm))
                .map(|(normal, (coordinate, origin))| normal * (coordinate - origin))
                .sum();
            let distance = offset_mm - depth;
            let far = match range {
                SectionRange::Unlimited => f64::INFINITY,
                SectionRange::Depth { depth_mm } => depth_mm,
                SectionRange::SectionOnly => 0.,
            };
            distance >= -TOLERANCE_MM
                && distance <= far + TOLERANCE_MM
                && inside(u, window.u_mm)
                && inside(v, window.v_mm)
        }
    }
}

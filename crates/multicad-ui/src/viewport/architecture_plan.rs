//! Detached native plan graphics, derived on the geometry worker, never CAD source.
use super::Scene;
use crate::{
    camera::{Camera, clip_screen_segment},
    egui,
};
use multicad_core::{
    document::EntityId,
    drawings::{DrawingVector, VectorRole},
    project_file::ContentHash,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Copy)]
pub(crate) enum PlanReferenceSide {
    Above,
    Below,
}

impl PlanReferenceSide {
    pub(crate) fn color(self) -> egui::Color32 {
        match self {
            Self::Above => egui::Color32::from_rgb(131, 167, 193),
            Self::Below => egui::Color32::from_rgb(163, 153, 182),
        }
    }

    fn dash_length(self) -> f32 {
        match self {
            Self::Above => 7.,
            Self::Below => 3.,
        }
    }
}

fn project_plan(camera: Camera, rect: egui::Rect, [x, y]: [f64; 2]) -> egui::Pos2 {
    let pixel = camera.project([x as f32, y as f32, camera.target[2]], rect);
    egui::pos2(pixel[0], pixel[1])
}

pub(crate) fn paint_plan_references(
    painter: &egui::Painter,
    scene: &Scene,
    camera: Camera,
    rect: egui::Rect,
    sources: &BTreeMap<EntityId, PlanReferenceSide>,
) {
    let project = |point| project_plan(camera, rect, point);
    let mut shapes = Vec::new();
    let mut vectors_drawn = BTreeSet::new();
    if let Some(Ok(plan)) = scene.architecture_plan() {
        for vector in &plan.vectors {
            let Some(&side) = sources.get(&vector.source) else {
                continue;
            };
            if matches!(vector.role, VectorRole::Hatch | VectorRole::Grain)
                || matches!(
                    vector.curve,
                    multicad_core::drawings::VectorCurve::HatchTriangle { .. }
                )
            {
                continue;
            }
            vectors_drawn.insert(vector.source);
            reference_dashes(
                vector.preview_mm.iter().copied().map(project),
                side,
                rect,
                &mut shapes,
            );
        }
    }
    for instance in scene.instances() {
        let Some(&side) = sources.get(&instance.id) else {
            continue;
        };
        if vectors_drawn.contains(&instance.id) {
            continue;
        }
        if let Some(geometry) = scene.producer_geometry(instance.geometry) {
            for edge in geometry.edges() {
                let points = edge.points_mm.iter().map(|&point| {
                    let [x, y, _] = instance.transform.point(point);
                    project([x, y])
                });
                reference_dashes(points, side, rect, &mut shapes);
            }
        }
    }
    painter.extend(shapes);
}

fn reference_dashes(
    points: impl IntoIterator<Item = egui::Pos2>,
    side: PlanReferenceSide,
    rect: egui::Rect,
    shapes: &mut Vec<egui::Shape>,
) {
    let mut points = points.into_iter();
    let Some(mut previous) = points.next() else {
        return;
    };
    let dash = side.dash_length();
    let gap = 4.;
    let period = dash + gap;
    let stroke = egui::Stroke::new(1.1, side.color());
    let mut phase = 0_f32;
    for next in points {
        let distance = previous.distance(next);
        if distance > 0.
            && let Some(clipped) = clip_screen_segment(rect, previous, next)
            && clipped[0] != clipped[1]
        {
            let at_start = (phase + previous.distance(clipped[0])).rem_euclid(period);
            let visible = clipped[1] - clipped[0];
            let length = visible.length();
            let mut start = -at_start;
            while start < length {
                let end = (start + dash).min(length);
                if end > 0. {
                    shapes.push(egui::Shape::line_segment(
                        [start.max(0.), end].map(|at| clipped[0] + visible * (at / length)),
                        stroke,
                    ));
                }
                start += period;
            }
        }
        phase = (phase + distance).rem_euclid(period);
        previous = next;
    }
}

#[derive(Clone)]
pub struct ArchitecturePlan {
    pub source_hash: ContentHash,
    pub sources: BTreeSet<EntityId>,
    pub vectors: Vec<DrawingVector>,
}
impl ArchitecturePlan {
    pub(super) fn validate(
        &self,
        source: ContentHash,
        roots: &BTreeSet<EntityId>,
    ) -> Result<(), String> {
        if self.source_hash != source || !self.sources.is_subset(roots) {
            return Err("Native plan belongs to another source or occurrence set".into());
        }
        if self.vectors.iter().any(|vector| {
            !self.sources.contains(&vector.source)
                || !vector.line_width_mm.is_finite()
                || vector.line_width_mm <= 0.
                || vector.preview_mm.len() < 2
                || vector
                    .preview_mm
                    .iter()
                    .flatten()
                    .any(|value| !value.is_finite())
        }) {
            return Err("Native plan contains invalid or unattributed graphics".into());
        }
        Ok(())
    }
    /// The original scene remains the hit/reference scene. These sources get
    /// their native section/plan graphics instead of an occluding wall top.
    pub fn surface_scene(&self, scene: &Arc<Scene>) -> Result<Arc<Scene>, String> {
        let visible: BTreeSet<_> = scene
            .instances()
            .iter()
            .filter(|instance| !self.sources.contains(&instance.id))
            .map(|instance| instance.id)
            .collect();
        if visible.len() == scene.instances().len() {
            Ok(scene.clone())
        } else {
            scene.visible_subset(&visible)
        }
    }
    /// Emphasize selected wall-hosted openings in the plan: the footprint
    /// each cuts through its wall, from the canonical wall source. Openings
    /// of walls not drawn in this plan are skipped.
    pub fn paint_openings(
        &self,
        painter: &egui::Painter,
        session: &multicad_core::commands::Session,
        camera: Camera,
        rect: egui::Rect,
        openings: &BTreeSet<EntityId>,
    ) {
        let document = session.document();
        for id in openings {
            let Some(host) = multicad_core::model::opening_host(document, *id) else {
                continue;
            };
            if !self.sources.contains(&host.part) {
                continue;
            }
            let Some(corners) =
                multicad_core::model::opening_footprint(document, session.parameters(), *id)
            else {
                continue;
            };
            let mut points: Vec<_> = corners
                .iter()
                .map(|&p| project_plan(camera, rect, p))
                .collect();
            points.push(points[0]);
            let color = egui::Color32::from_rgb(90, 170, 255);
            painter.add(egui::Shape::line(points, egui::Stroke::new(2.5, color)));
        }
    }
    pub fn paint(
        &self,
        painter: &egui::Painter,
        scene: &Scene,
        camera: Camera,
        rect: egui::Rect,
        selected: &BTreeSet<EntityId>,
        hovered: Option<EntityId>,
    ) {
        let visible: BTreeSet<_> = scene
            .instances()
            .iter()
            .map(|instance| instance.id)
            .collect();
        for vector in &self.vectors {
            if !visible.contains(&vector.source) {
                continue;
            }
            let points: Vec<_> = vector
                .preview_mm
                .iter()
                .map(|&point| project_plan(camera, rect, point))
                .collect();
            let highlighted = selected.contains(&vector.source) || hovered == Some(vector.source);
            let color = if highlighted {
                egui::Color32::from_rgb(90, 170, 255)
            } else if let Some([r, g, b]) = vector.color_rgb {
                egui::Color32::from_rgb(r, g, b)
            } else {
                match vector.role {
                    VectorRole::Section => egui::Color32::from_gray(235),
                    VectorRole::Hatch => egui::Color32::from_gray(155),
                    VectorRole::Grain => egui::Color32::from_gray(120),
                    VectorRole::Visible => egui::Color32::from_gray(225),
                    VectorRole::Hidden => egui::Color32::from_gray(150),
                }
            };
            let stroke =
                egui::Stroke::new((vector.line_width_mm as f32 * 4.).clamp(0.5, 2.), color);
            if matches!(
                vector.curve,
                multicad_core::drawings::VectorCurve::HatchTriangle { .. }
            ) {
                painter.add(egui::Shape::convex_polygon(
                    points,
                    color,
                    egui::Stroke::NONE,
                ));
            } else if vector.role == VectorRole::Hidden {
                painter.extend(egui::Shape::dashed_line(&points, stroke, 5., 3.));
            } else {
                painter.add(egui::Shape::line(points, stroke));
            }
        }
    }
}

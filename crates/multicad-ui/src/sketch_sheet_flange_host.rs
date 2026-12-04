//! Pick one canonical straight sketch curve for a sheet flange.
use super::*;
use crate::{
    modeling::{
        gizmo::math::{Point, add, cross, dot, mul, sub},
        sheet_bend::{BendReferencePlane, paint_fold_reference},
    },
    viewport::Scene,
};
use multicad_core::{
    constraint_sketch::CurveKind,
    model::{FlangeFoldSide, FlangeReference},
    project_file::ProjectResources,
};

const PICK_PX: f32 = 9.;
const LINE_COLOR: Color32 = Color32::from_rgb(112, 221, 239);

struct BendLineHit {
    sketch: EntityId,
    curve: EntityId,
    authored: [Point; 2],
    shown: [Point; 2],
    screen_distance: f32,
    depth: f64,
}

impl SketchEditor {
    pub(crate) fn cancel_sheet_sketch_reference_pick(&mut self) -> bool {
        self.model.cancel_sheet_sketch_reference_pick()
    }

    pub(super) fn sheet_sketch_reference_viewport(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Scene>,
        overlay: &egui::Painter,
    ) {
        if self.measurement.active() || self.editing {
            return;
        }
        let selected = self.model.sheet_reference_line();
        if selected.is_none() && !self.model.sheet_sketch_reference_picking() {
            return;
        }
        let document = session.document();
        let hash = session.source_hash().ok();
        if selected.is_some() {
            let segment = selected.and_then(|(sketch, curve)| {
                let sketch = self.sketch_evaluation.current(sketch)?;
                if sketch.stamp.document != document.id()
                    || sketch.stamp.revision != session.revision()
                    || Some(sketch.stamp.source_hash) != hash
                {
                    return None;
                }
                sketch.evaluated.solved()?;
                sketch.geometry.iter().find_map(|geometry| match geometry {
                    Geometry::Line { id, a, b } if *id == curve => {
                        Some([*a, *b].map(|point| sketch.evaluated.frame.point(point)))
                    }
                    _ => None,
                })
            });
            if self.model.set_sheet_reference_segment(segment) {
                ui.ctx().request_repaint();
            }
        }

        let Some(plane) = self.model.sheet_reference_plane(session, resources, scene) else {
            return;
        };
        let pointer = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
            .or_else(|| response.hover_pos());
        let Some(hit) = self.sheet_bend_hit(session, scene, response.rect, overlay, pointer, plane)
        else {
            if response.clicked() {
                self.message = crate::localization::text(
                    "Click a straight sketch line to position the flange.",
                )
                .into();
                ui.ctx().request_repaint();
            }
            return;
        };
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let direction = sub(hit.shown[1], hit.shown[0]);
        let fold = cross(direction, plane.shown_normal);
        paint_fold_reference(overlay, self.camera, response.rect, hit.shown, fold);

        if response.clicked() {
            let reference = FlangeReference::SketchLine {
                sketch: hit.sketch,
                curve: hit.curve,
                side: FlangeFoldSide::Right,
            };
            self.message = match self.model.pick_sheet_sketch_reference(
                session,
                resources,
                reference,
                hit.authored,
            ) {
                Ok(_) => crate::localization::text("Sheet flange sketch line chosen.").into(),
                Err(error) => error,
            };
            ui.ctx().request_repaint();
        }
    }

    fn sheet_bend_hit(
        &self,
        session: &Session,
        scene: Option<&Scene>,
        rect: Rect,
        overlay: &egui::Painter,
        pointer: Option<Pos2>,
        plane: BendReferencePlane,
    ) -> Option<BendLineHit> {
        let doc = session.document();
        let hash = session.source_hash().ok()?;
        let ray = pointer.and_then(|point| self.camera.ray(point, rect));
        let section = self.modeling_section();
        let nearest_surface = ray.and_then(|ray| scene?.pick_face_section(ray, section));
        let mut closest: Option<BendLineHit> = None;
        for presentation in self.sketch_evaluation.current_presentations() {
            let sketch = presentation.evaluated.sketch;
            let source = presentation.evaluated.frame;
            if presentation.stamp.document != doc.id()
                || presentation.stamp.revision != session.revision()
                || presentation.stamp.source_hash != hash
                || presentation.evaluated.solved().is_none()
                || !self.overlay_visible(sketch)
                || !self.tree.show_sources() && self.solid_source_sketches.contains(&sketch)
                || super::developed_sheet::chart(doc, sketch).is_some()
                || dot(source.n, plane.source_normal).abs() < 1. - 1e-8
            {
                continue;
            }
            let shown_frame = self.display_frame(sketch, source);
            let authored_lines = presentation
                .evaluated
                .canonical()
                .sketch
                .curves
                .iter()
                .filter(|curve| matches!(curve.kind, CurveKind::Line { .. }))
                .map(|curve| curve.id)
                .collect::<std::collections::BTreeSet<_>>();
            for geometry in presentation.geometry.iter() {
                let Geometry::Line { id, a, b } = geometry else {
                    continue;
                };
                if !authored_lines.contains(id) {
                    continue;
                }
                let shown = [*a, *b].map(|point| shown_frame.point(point));
                let Some(segment) = self.camera.segment(shown[0], shown[1], rect) else {
                    continue;
                };
                if segment[0].distance(segment[1]) < 3. {
                    continue;
                }
                // Visible authored straight curves remain legible on the
                // selected sheet even when its thickness lies in front of them.
                overlay.line_segment(segment, Stroke::new(1.5, LINE_COLOR.gamma_multiply(0.65)));
                let (Some(pointer), Some(ray)) = (pointer, ray) else {
                    continue;
                };
                let (screen_distance, along) = segment_distance(pointer, segment);
                if screen_distance > PICK_PX {
                    continue;
                }
                let world = add(shown[0], mul(sub(shown[1], shown[0]), f64::from(along)));
                let depth = dot(sub(world, ray.origin()), ray.direction());
                if !depth.is_finite()
                    || depth < 0.
                    || section.is_some_and(|section| !section.contains(world))
                    || nearest_surface.as_ref().is_some_and(|hit| {
                        hit.instance != plane.body
                            && hit.instance != plane.target
                            && hit.geometry != plane.feature
                            && hit.distance_mm < depth - 1e-5
                    })
                {
                    continue;
                }
                if closest
                    .as_ref()
                    .is_none_or(|old| (screen_distance, depth) < (old.screen_distance, old.depth))
                {
                    closest = Some(BendLineHit {
                        sketch,
                        curve: *id,
                        shown,
                        authored: [*a, *b].map(|point| source.point(point)),
                        screen_distance,
                        depth,
                    });
                }
            }
        }
        closest
    }
}

fn segment_distance(pointer: Pos2, [start, end]: [Pos2; 2]) -> (f32, f32) {
    let line = end - start;
    let along = ((pointer - start).dot(line) / line.length_sq()).clamp(0., 1.);
    (pointer.distance(start + line * along), along)
}

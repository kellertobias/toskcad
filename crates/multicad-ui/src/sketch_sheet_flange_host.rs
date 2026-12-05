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
    pub(crate) fn selected_sheet_for_flange(&self, session: &Session) -> Option<EntityId> {
        self.selected_sheet_part(session).or_else(|| {
            self.preselected_flange_line(session.document())?;
            let mut sheets = session.document().entities().filter(|entity| {
                matches!(entity.data, EntityData::Part { .. })
                    && crate::modeling::ModelToolController::sheet_flange_availability(
                        session.document(),
                        entity.id,
                    )
                    .is_ok()
            });
            let sheet = sheets.next()?;
            sheets.next().is_none().then_some(sheet.id)
        })
    }

    fn preselected_flange_line(&self, document: &Document) -> Option<(EntityId, EntityId)> {
        let (sketch, curve) = (self.selected?, self.element?);
        if super::developed_sheet::chart(document, sketch).is_some() {
            return None;
        }
        shape_list::canonical(document, sketch)?
            .sketch
            .curves
            .iter()
            .any(|entry| entry.id == curve && matches!(entry.kind, CurveKind::Line { .. }))
            .then_some((sketch, curve))
    }

    fn current_flange_line(
        &self,
        session: &Session,
        sketch: EntityId,
        curve: EntityId,
    ) -> Option<(Point, [Point; 2])> {
        let current = self.sketch_evaluation.current(sketch)?;
        if current.stamp.document != session.document().id()
            || current.stamp.revision != session.revision()
            || current.stamp.source_hash != session.source_hash().ok()?
        {
            return None;
        }
        current.evaluated.solved()?;
        let frame = current.evaluated.frame;
        current.geometry.iter().find_map(|geometry| match geometry {
            Geometry::Line { id, a, b } if *id == curve => {
                Some((frame.n, [*a, *b].map(|point| frame.point(point))))
            }
            _ => None,
        })
    }

    pub(super) fn seed_preselected_flange(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Result<(), String> {
        if let Some((sketch, curve)) = self.preselected_flange_line(session.document())
            && let Some((normal, segment)) = self.current_flange_line(session, sketch, curve)
            && let Some(plane) =
                self.model
                    .sheet_reference_plane(session, resources, self.display_scene.as_deref())
            && dot(normal, plane.source_normal).abs() >= 1. - 1e-8
        {
            self.model
                .seed_flange_sketch_line(session, resources, sketch, curve, Some(segment))?;
        }
        Ok(())
    }

    pub(super) fn start_flange_sketch(
        &mut self,
        session: &mut Session,
        scene: Option<&Scene>,
        target: EntityId,
        body: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let scene = scene
            .filter(|scene| {
                scene.stamp().document == session.document().id()
                    && scene.stamp().revision == session.revision()
            })
            .ok_or("Wait for the current sheet model before drawing its bend line")?;
        let face = scene
            .sheet_faces()
            .iter()
            .find(|face| face.part == body && face.face == model::CutoutFace::Base)
            .ok_or("The current sheet has no planar base for a bend sketch")?;
        let frame = Frame {
            origin: face.origin_mm,
            u: face.u,
            v: face.v,
            n: cross(face.u, face.v),
        };
        let (pose, path) = if let Some(instance) = scene
            .instances()
            .iter()
            .find(|instance| instance.id == body)
        {
            (instance.transform, None)
        } else {
            let mut leaves = scene
                .assembly_evaluation()
                .into_iter()
                .flat_map(|evaluation| &evaluation.leaves)
                .filter(|leaf| {
                    leaf.component == body
                        && (target == body
                            || leaf.path.root == target
                            || leaf.path.members.contains(&target))
                });
            let leaf = leaves
                .next()
                .filter(|_| leaves.next().is_none())
                .ok_or("Select one placed sheet before drawing its bend line")?;
            (
                crate::viewport::Transform::from_rigid_pose(leaf.pose)
                    .map_err(|error| error.to_string())?,
                Some(leaf.path.clone()),
            )
        };
        let world = Frame {
            origin: pose.point(frame.origin),
            u: pose.vector(frame.u),
            v: pose.vector(frame.v),
            n: pose.vector(frame.n),
        };
        let name = crate::modeling::names::GeneratedNames::new(session.document())
            .numbered("Bend sketch", "");
        let created = sketch::prepare_new(
            session,
            session.revision(),
            Actor::local(channel),
            &name,
            sketch::CreationPlane::Fixed(frame),
            Default::default(),
        )
        .map_err(|e| e.to_string())?;
        session
            .commit(created.prepared)
            .map_err(|e| e.to_string())?;
        self.model.cancel();
        self.activate_sketch(created.sketch)?;
        self.creation_evaluation = None;
        self.occurrence = (target != body).then_some(target);
        if let Some(path) = path {
            self.sketch_occurrences.insert(created.sketch, path);
        }
        self.refresh_contexts(session.document(), session.revision());
        self.orient_to(world);
        self.fresh_sketch = Some((created.sketch, session.revision()));
        self.flange_sketch_return = Some((target, created.sketch));
        self.set_tool(DrawTool::Line)?;
        self.message =
            "Draw one straight bend line across the sheet, then finish the sketch.".into();
        Ok(())
    }

    pub(crate) fn resume_flange_sketch(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        accept_line: bool,
    ) -> Result<bool, String> {
        let Some((target, sketch)) = self.flange_sketch_return.take() else {
            return Ok(false);
        };
        self.model
            .begin_sheet_flange(session, resources, target, channel)?;
        if accept_line
            && let Some(source) = shape_list::canonical(session.document(), sketch)
            && let [curve] = source.sketch.curves.as_slice()
            && matches!(curve.kind, CurveKind::Line { .. })
            && self
                .model
                .seed_flange_sketch_line(
                    session,
                    resources,
                    sketch,
                    curve.id,
                    self.current_flange_line(session, sketch, curve.id)
                        .map(|(_, line)| line),
                )
                .is_err()
        {
            self.model.cancel();
            self.model
                .begin_sheet_flange(session, resources, target, channel)?;
        }
        Ok(true)
    }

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
        if selected.is_some() {
            let segment = selected
                .and_then(|(sketch, curve)| self.current_flange_line(session, sketch, curve))
                .map(|(_, line)| line);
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

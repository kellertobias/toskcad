//! Whole-sketch placement keeps the solved geometry in its original 2D coordinates.
use super::*;
use crate::{localization::text, sketch_plane::FacePlane};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Draft {
    pub(super) world: Option<Frame>,
    pub(super) detach: bool,
    pub(super) picking: bool,
    pub(super) picker: PlanePicker,
    pub(super) rotate: bool,
    pub(super) angles: [f64; 3],
    face: Option<Arc<FacePlane>>,
}

impl SketchEditor {
    pub(super) fn move_attached(&self, doc: &Document) -> bool {
        self.selected.and_then(|id|doc.get(id)).is_some_and(|e|matches!(&e.data,EntityData::Sketch{plane,..} if crate::sketch_plane::geometry_attached(doc,*plane)))
    }
    pub(super) fn move_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        use crate::inspector_actions::{self, Button, Owner};
        crate::controls::inspector_tool_label(ui, "Move sketch");
        let mut changed = false;
        if self.placement.picking {
            ui.label(text(
                "Click a planar face to align the sketch origin and axes.",
            ));
            if self.placement.face.is_some() {
                ui.label(text("Face selected · preview only"));
            }
            if ui.button(text("Back to free placement")).clicked() {
                self.cancel_move();
            }
        } else {
            let attached = self.move_attached(session.document());
            if attached {
                changed |= ui
                    .checkbox(&mut self.placement.detach, text("Detach from face"))
                    .changed();
                if !self.placement.detach {
                    self.preview = None;
                    self.placement.world = None;
                    changed = false;
                }
            }
            ui.add_enabled_ui(!attached || self.placement.detach, |ui| {
                ui.horizontal(|ui| {
                    for (coords, label) in [
                        (Coordinates::World, "World"),
                        (Coordinates::Object, "Object"),
                    ] {
                        if ui
                            .selectable_value(&mut self.coordinates, coords, text(label))
                            .changed()
                        {
                            self.cancel_move();
                            self.placement.detach = attached;
                        }
                    }
                });
                if matches!(self.coordinates, Coordinates::Custom(_)) {
                    changed |=
                        crate::numeric_field::NumericField::new(text("Custom axis angle"), "deg")
                            .id(ui.make_persistent_id("sketch-move-axis-angle"))
                            .value(ui, &mut self.custom_angle_deg, -360.0..=360.0)
                            .input
                            .changed();
                }
                ui.label(crate::localization::localized_format!(
                    "{} coordinates · mm",
                    "{} Koordinaten · mm",
                    self.coordinates.label()
                ));
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.placement.rotate, false, text("Move"));
                    ui.selectable_value(&mut self.placement.rotate, true, text("Rotate"));
                });
                ui.small(text(
                    "Drag the handles or enter values. Rotation uses the sketch origin.",
                ));
                for (i, label) in ["X / U", "Y / V", "Z / N"].into_iter().enumerate() {
                    let (value, unit, key) = if self.placement.rotate {
                        (&mut self.placement.angles[i], "deg", "sketch-move-angle")
                    } else {
                        (&mut self.delta[i], "mm", "sketch-move-delta")
                    };
                    changed |= crate::numeric_field::NumericField::new(label, unit)
                        .id(ui.make_persistent_id((key, i)))
                        .value(ui, value, -1e9..=1e9)
                        .input
                        .changed();
                }
            });
            if ui.button(text("Attach to face")).clicked() {
                self.cancel_move();
                self.placement.picking = true;
                changed = false;
            }
        }
        if changed {
            self.refresh_move(session);
        }
        if let Some(frame) = self.placement.world {
            ui.small(format!(
                "{}  {:.2}, {:.2}, {:.2} mm",
                text("Pivot"),
                frame.origin[0],
                frame.origin[1],
                frame.origin[2]
            ));
        }
        let clicked = inspector_actions::row(
            ui,
            Owner::Move,
            None,
            Button::new(
                text("Apply move"),
                self.preview.is_some(),
                "Commit the prepared sketch move in one Undo step",
            ),
            Button::new(text("Cancel move"), true, "Discard the uncommitted move"),
        );
        if clicked.apply
            && let Err(error) = self.apply_move(session)
        {
            self.message = error;
        }
        if clicked.cancel {
            self.cancel_move();
            self.moving = false;
        }
    }

    fn refresh_move(&mut self, session: &Session) {
        if let Err(error) = self.prepare_move(session) {
            self.message = error;
        } else {
            self.message = text("Preview · Apply move or Cancel move").into();
        }
    }
    pub(super) fn pick_move_face(
        &mut self,
        session: &Session,
        choice: Result<PlanePreview, String>,
    ) {
        self.preview = None;
        self.placement.world = None;
        self.placement.face = None;
        match choice {
            Ok(PlanePreview {
                choice: PlaneChoice::Face(face),
                ..
            }) => {
                self.placement.face = Some(face);
                self.refresh_move(session);
            }
            Ok(_) => self.message = text("Select a planar face").into(),
            Err(error) => self.message = error,
        }
    }

    pub(super) fn prepare_move(&mut self, session: &Session) -> Result<(), String> {
        self.preview = None;
        self.placement.world = None;
        if self.repair.has_pending() || self.constraints.dirty() {
            return Err("Apply or discard pending edits before transforming".into());
        }
        let id = self.selected.ok_or("Select a sketch to move")?;
        if self.waiting_for_sketch_pose(id) {
            return Err(
                "Wait for the selected sketch occurrence placement before transforming".into(),
            );
        }
        let doc = session.document();
        let name = &doc.get(id).ok_or("Missing sketch")?.name;
        let (target, world) = if let Some(face) = &self.placement.face {
            (
                sketch::PlacementTarget::Face {
                    snapshot: &face.snapshot,
                    key: face.key,
                    anchor: &face.anchor,
                },
                face.world_frame,
            )
        } else {
            let attached = self.move_attached(doc);
            if attached && !self.placement.detach {
                return Err(text("Detach from face").into());
            }
            let (_, frame, _) = self
                .read_source(doc, id, session.revision())
                .map_err(|e| format!("{name} · {e}"))?;
            let mut world = self.display_frame(id, frame);
            let basis = self.basis(doc, session.revision())?;
            let delta = basis.vector(self.delta);
            world.origin = std::array::from_fn(|i| world.origin[i] + delta[i]);
            for (axis, degrees) in [basis.u, basis.v, basis.n]
                .into_iter()
                .zip(self.placement.angles)
            {
                if degrees == 0. {
                    continue;
                }
                let rot = model::NumericTransform {
                    axis,
                    angle: model::angle(degrees),
                    ..Default::default()
                }
                .resolve(session.parameters())
                .map_err(|e| e.to_string())?;
                world.u = rot.vector(world.u);
                world.v = rot.vector(world.v);
                world.n = rot.vector(world.n);
            }
            let mut local = world;
            if let Some(pose) = self.sketch_pose(id) {
                let inverse = pose.rigid_pose().inverse().map_err(|e| e.to_string())?;
                local = Frame {
                    origin: inverse.point(world.origin),
                    u: inverse.vector(world.u),
                    v: inverse.vector(world.v),
                    n: inverse.vector(world.n),
                };
            }
            (sketch::PlacementTarget::Free(local), world)
        };
        let mut prepared = sketch::prepare_placement(
            session,
            Actor::local(Channel::Ui),
            id,
            self.evaluated.as_ref(),
            target,
        )
        .map_err(|e| format!("{name} · {e}"))?;
        // A face can be the sole reason for a displayed occurrence. If the
        // detached sketch has no component of its own, keep it in world space.
        if self.placement.detach
            && self.sketch_pose(id).is_some()
            && self.display_scene.as_deref().is_some_and(|scene| {
                crate::sketch_context::occurrence(prepared.document(), id, scene, self.occurrence)
                    .is_none()
            })
        {
            prepared = sketch::prepare_placement(
                session,
                Actor::local(Channel::Ui),
                id,
                self.evaluated.as_ref(),
                sketch::PlacementTarget::Free(world),
            )
            .map_err(|e| format!("{name} · {e}"))?;
        }
        self.preview = Some(prepared);
        self.placement.world = Some(world);
        Ok(())
    }
    pub(super) fn apply_move(&mut self, session: &mut Session) -> Result<(), String> {
        if self.repair.has_pending() || self.constraints.dirty() {
            return Err("Apply or discard pending edits before transforming".into());
        }
        let id = self.selected.ok_or("Select a sketch to move")?;
        if let Some(face) = &self.placement.face
            && self
                .display_scene
                .as_ref()
                .is_none_or(|s| s.stamp() != face.stamp)
        {
            self.preview = None;
            return Err("The selected face is stale; select it again on the current model".into());
        }
        session
            .commit(self.preview.take().ok_or("Preview a move first")?)
            .map_err(|e| e.to_string())?;
        if self.placement.detach || self.placement.face.is_some() {
            self.sketch_occurrences.remove(&id);
            self.occurrence = self.placement.face.as_ref().map(|f| f.occurrence);
            if let Some(path) = self
                .placement
                .face
                .as_ref()
                .and_then(|f| f.occurrence_path.clone())
            {
                self.sketch_occurrences.insert(id, path);
            }
            self.context_key = None;
            self.refresh_contexts(session.document(), session.revision());
        }
        self.cancel_move();
        self.moving = false;
        self.message = "Moved sketch in one transaction".into();
        Ok(())
    }
    pub(super) fn rotation_handles(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        basis: Frame,
        start: Pos2,
        pivot: [f64; 3],
        rect: Rect,
    ) {
        let axes = [basis.u, basis.v, basis.n];
        for (axis, color) in [
            Color32::LIGHT_RED,
            Color32::LIGHT_GREEN,
            Color32::LIGHT_BLUE,
        ]
        .into_iter()
        .enumerate()
        {
            let radius = (65. + axis as f32 * 10.) / self.camera.scale;
            let project = |angle: f64| {
                let (s, c) = angle.portable_sin_cos();
                let p = std::array::from_fn(|i| {
                    pivot[i] as f32
                        + radius
                            * (axes[(axis + 1) % 3][i] * c + axes[(axis + 2) % 3][i] * s) as f32
                });
                let [x, y, _] = self.camera.project(p, rect);
                Pos2::new(x, y)
            };
            let ring = (0..=64)
                .map(|k| project(k as f64 * std::f64::consts::TAU / 64.))
                .collect::<Vec<_>>();
            ui.painter()
                .add(egui::Shape::line(ring, Stroke::new(1.5, color)));
            // Pick an oblique point with a usable projected tangent, including
            // when viewed edge-on. Drag distance is measured along that tangent.
            let (handle, tangent) = [0.78, 2.36, 3.93, 5.50]
                .into_iter()
                .map(|a| {
                    let p = project(a);
                    (p, project(a + 0.5) - project(a - 0.5))
                })
                .max_by(|a, b| {
                    ((a.0 - start).length() * a.1.length())
                        .total_cmp(&((b.0 - start).length() * b.1.length()))
                })
                .unwrap();
            let response = ui.interact(
                Rect::from_center_size(handle, Vec2::splat(22.)),
                ui.id().with(("rotate-sketch", axis)),
                Sense::drag(),
            );
            ui.painter().circle_filled(handle, 9., color);
            ui.painter().text(
                handle,
                Align2::CENTER_CENTER,
                ["X", "Y", "Z"][axis],
                FontId::proportional(11.),
                Color32::BLACK,
            );
            if response.drag_started() {
                self.drag = Some(MoveDrag {
                    axis,
                    initial: self.placement.angles[axis],
                    start: ui.input(|i| i.pointer.press_origin()).unwrap_or(handle),
                    screen: tangent.normalized(),
                    length: 1.,
                });
            }
            if response.dragged()
                && let Some(drag) = &self.drag
                && drag.axis == axis
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let angle = drag.initial + (pointer - drag.start).dot(drag.screen) as f64;
                self.placement.angles[axis] = if self.snap && !ui.input(|i| i.modifiers.shift) {
                    (angle / 5.).round() * 5.
                } else {
                    angle
                };
                self.refresh_move(session);
            }
            if response.drag_stopped() {
                self.drag = None;
            }
        }
    }
}

#[test]
fn rotations_use_fixed_world_or_original_local_axes_about_translated_origin() {
    let mut session = Session::new(Document::new("Placement").unwrap()).unwrap();
    let mut editor = SketchEditor::default();
    editor.create(&mut session, Datum::Xz, Channel::Ui).unwrap();
    let before = session.document().clone();
    for (basis, axis, normal, u) in [
        (Coordinates::World, 0, [0., 0., -1.], [1., 0., 0.]),
        (Coordinates::World, 1, [0., -1., 0.], [0., 0., -1.]),
        (Coordinates::World, 2, [1., 0., 0.], [0., 1., 0.]),
        (Coordinates::Object, 2, [0., -1., 0.], [0., 0., 1.]),
    ] {
        editor.coordinates = basis;
        editor.delta = [3., 4., 5.];
        editor.placement.angles[axis] = 90.;
        editor.prepare_move(&session).unwrap();
        let frame = editor.placement.world.unwrap();
        assert_eq!(frame.n, normal);
        assert_eq!(frame.u, u);
        assert_eq!(
            frame.origin,
            editor
                .basis(session.document(), session.revision())
                .unwrap()
                .vector(editor.delta)
        );
        editor.cancel_move();
        assert_eq!(session.document(), &before);
    }
}

#[test]
fn ring_drag_accumulates_across_frames_and_stays_a_preview() {
    use super::tests::input;
    let ctx = egui::Context::default();
    let mut session = Session::new(Document::new("Handles").unwrap()).unwrap();
    let mut editor = SketchEditor::default();
    editor.create(&mut session, Datum::Xy, Channel::Ui).unwrap();
    editor.placement.rotate = true;
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000., 700.));
    let frame = |editor: &mut SketchEditor, events| {
        let mut handle = None;
        ctx.run_ui(input(events), |ui| {
            editor.rotation_handles(
                ui,
                &session,
                Datum::Xy.frame(),
                rect.center(),
                [0.; 3],
                rect,
            );
            handle = ui
                .ctx()
                .read_response(ui.id().with(("rotate-sketch", 2usize)))
                .map(|r| r.rect.center());
        })
        .drop_without_applying_deltas();
        handle
    };
    frame(&mut editor, vec![]);
    let start = frame(&mut editor, vec![]).unwrap();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(start), button(start, true)],
    );
    frame(
        &mut editor,
        vec![egui::Event::PointerMoved(start + Vec2::new(20., 0.))],
    );
    let direction = editor.drag.as_ref().unwrap().screen;
    for distance in [45., 90.] {
        frame(
            &mut editor,
            vec![egui::Event::PointerMoved(start + direction * distance)],
        );
        assert_eq!(editor.placement.angles[2], distance as f64);
    }
    frame(&mut editor, vec![button(start + direction * 90., false)]);
    assert_eq!(session.revision(), 1);
    assert!(editor.preview.is_some());
    assert_eq!(editor.placement.world.unwrap().u, [0., 1., 0.]);
}

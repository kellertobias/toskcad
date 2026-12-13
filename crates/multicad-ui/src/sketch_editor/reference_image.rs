//! Reference images share the regular model and sketch camera. Only the
//! active placement owns pointer input, so tracing never selects the image.
use super::*;
use crate::{
    inspector_actions::{self, Button, Owner},
    localization::text,
};
use multicad_core::{
    commands::SessionStamp,
    model::imports::raster::{self, Depth, Image, Placement},
    references::ReferenceFrame,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Handle {
    Move,
    Scale,
    Rotate,
}
pub(super) struct Draft {
    stamp: SessionStamp,
    id: EntityId,
    name: String,
    image: Image,
    pick_face: bool,
    rotation: f64,
    axis: usize,
    drag: Option<(Handle, Placement, [f64; 2])>,
    error: Option<String>,
}
fn rotate(f: &mut ReferenceFrame, angle: f64) {
    let (s, c) = angle.portable_sin_cos();
    let (u, v) = (f.u, f.v);
    f.u = std::array::from_fn(|i| c * u[i] + s * v[i]);
    f.v = std::array::from_fn(|i| c * v[i] - s * u[i]);
}
fn frame(f: ReferenceFrame) -> Frame {
    Frame {
        origin: f.origin_mm,
        u: f.u,
        v: f.v,
        n: f.normal(),
    }
}

impl Draft {
    fn controls(&mut self, ui: &mut egui::Ui) -> inspector_actions::Clicks {
        let label = ui.label(text("Name"));
        ui.add(crate::controls::inspector_text_edit(&mut self.name).desired_width(f32::INFINITY))
            .labelled_by(label.id);
        let p = &mut self.image.placement;
        ui.strong(text("Align to plane"));
        ui.horizontal(|ui| {
            for plane in Datum::ALL {
                let f = plane.frame();
                if ui
                    .selectable_label(
                        p.frame.u == f.u && p.frame.v == f.v && !self.pick_face,
                        plane.label(),
                    )
                    .clicked()
                {
                    p.frame.u = f.u;
                    p.frame.v = f.v;
                    p.frame.origin_mm[plane_axis(f)] = 0.;
                    self.pick_face = false;
                }
            }
            ui.toggle_value(&mut self.pick_face, text("Pick face"));
        });
        if self.pick_face {
            ui.small(text("Click a flat face to place the centre."));
        } else {
            ui.small(text("Drag the centre to move, the blue corner to resize or the orange handle to rotate."));
        }
        let [w, h] = self.image.size;
        egui::Grid::new("reference-image-transform")
            .num_columns(2)
            .show(ui, |ui| {
                for (axis, component) in ["X", "Y", "Z"].into_iter().zip(&mut p.frame.origin_mm) {
                    let label = ui.label(axis);
                    ui.add(
                        egui::DragValue::new(component)
                            .speed(0.1)
                            .range(-1e9..=1e9)
                            .suffix(" mm"),
                    )
                    .labelled_by(label.id);
                    ui.end_row();
                }
                let caption = ui.label(text("Width"));
                ui.add(
                    egui::DragValue::new(&mut p.width_mm)
                        .speed(0.1)
                        .range(0.001..=1e7)
                        .suffix(" mm"),
                )
                .labelled_by(caption.id);
                ui.end_row();
                ui.label(text("Height"));
                ui.label(format!(
                    "{:.2} mm",
                    p.width_mm * f64::from(h) / f64::from(w)
                ));
                ui.end_row();
                ui.label(text("Rotate about"));
                ui.horizontal(|ui| {
                    for (axis, label) in ["U", "V", text("Normal")].into_iter().enumerate() {
                        ui.selectable_value(&mut self.axis, axis, label);
                    }
                });
                ui.end_row();
                let caption = ui.label(text("Rotate by"));
                ui.horizontal(|ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.rotation)
                            .range(-360.0..=360.0)
                            .suffix("°"),
                    )
                    .labelled_by(caption.id);
                    if ui.button(text("Rotate")).clicked() {
                        let angle = self.rotation.to_radians();
                        let (s, c) = angle.portable_sin_cos();
                        let normal = p.frame.normal();
                        match self.axis {
                            0 => {
                                p.frame.v =
                                    std::array::from_fn(|i| c * p.frame.v[i] + s * normal[i])
                            }
                            1 => {
                                p.frame.u =
                                    std::array::from_fn(|i| c * p.frame.u[i] - s * normal[i])
                            }
                            _ => rotate(&mut p.frame, angle),
                        }
                    }
                });
                ui.end_row();
            });
        ui.separator();
        ui.strong(text("Display"));
        for (depth, label) in [
            (Depth::Behind, "Behind model"),
            (Depth::Model, "At model depth"),
            (Depth::Front, "In front of model"),
        ] {
            ui.radio_value(&mut p.depth, depth, text(label));
        }
        let mut opacity = p.opacity * 100.;
        if ui
            .add(
                egui::Slider::new(&mut opacity, 0.0..=100.0)
                    .text(text("Opacity"))
                    .suffix("%"),
            )
            .changed()
        {
            p.opacity = opacity / 100.;
        }
        if let Some(error) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
        }
        inspector_actions::row(
            ui,
            Owner::Drawing,
            None,
            Button::new(
                text("Apply"),
                !self.pick_face && !self.name.trim().is_empty(),
                text("Save reference image"),
            ),
            Button::new(text("Cancel"), true, text("Discard changes")),
        )
    }

    fn pointer(&mut self, response: &egui::Response, painter: &egui::Painter, camera: Camera) {
        let rect = response.rect;
        let p = &mut self.image.placement;
        let project = |v: [f64; 3]| {
            let [x, y, _] = camera.project(v.map(|x| x as f32), rect);
            egui::pos2(x, y)
        };
        let corners = p.corners(self.image.size).map(project);
        let centre = project(p.frame.origin_mm);
        if corners
            .iter()
            .chain([&centre])
            .any(|point| !point.is_finite())
        {
            return;
        }
        let blue = Color32::from_rgb(60, 175, 250);
        let orange = Color32::from_rgb(249, 161, 53);
        painter.add(egui::Shape::closed_line(
            corners.into(),
            Stroke::new(1.5, blue),
        ));
        let top = corners[0].lerp(corners[1], 0.5);
        let rot = top + (top - centre).normalized() * 24.;
        painter.line_segment([top, rot], Stroke::new(1.5, orange));
        let grips = [
            (Handle::Move, centre, Color32::WHITE),
            (Handle::Scale, corners[2], blue),
            (Handle::Rotate, rot, orange),
        ];
        for (_, pt, color) in grips {
            painter.circle(pt, 5., color, Stroke::new(1., Color32::BLACK));
        }
        if self.pick_face {
            return;
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = response.ctx.input(|i| i.pointer.press_origin())
            && let Some((kind, _, _)) = grips
                .into_iter()
                .find(|(_, pt, _)| pt.distance(start) <= 12.)
            && let Some(at) = camera.on_plane(start, rect, frame(p.frame))
        {
            self.drag = Some((kind, *p, at));
        }
        if let Some((kind, initial, [x, y])) = self.drag
            && let Some(cursor) = response.interact_pointer_pos()
            && let Some([a, b]) = camera.on_plane(cursor, rect, frame(initial.frame))
        {
            let mut next = initial;
            match kind {
                Handle::Move => next.frame.origin_mm = frame(initial.frame).point([a - x, b - y]),
                Handle::Scale => {
                    next.width_mm = (initial.width_mm * a.portable_hypot(b)
                        / x.portable_hypot(y).max(1e-10))
                    .clamp(0.001, 1e7)
                }
                Handle::Rotate => {
                    rotate(&mut next.frame, b.portable_atan2(a) - y.portable_atan2(x))
                }
            }
            if next.validate().is_ok() {
                *p = next;
            }
            response.ctx.request_repaint();
        }
        if !response.ctx.input(|i| i.pointer.primary_down()) {
            self.drag = None;
        }
        if response.clicked()
            && let Some(cursor) = response.interact_pointer_pos()
            && !grips.iter().any(|(_, pt, _)| pt.distance(cursor) <= 12.)
            && let Some(at) = camera.on_plane(cursor, rect, frame(p.frame))
        {
            p.frame.origin_mm = frame(p.frame).point(at);
            response.ctx.request_repaint();
        }
    }
}
fn plane_axis(frame: Frame) -> usize {
    frame.n.iter().position(|v| v.abs() > 0.5).unwrap_or(2)
}

impl SketchEditor {
    pub(crate) fn image_active(&self) -> bool {
        self.reference_image.is_some()
    }
    pub(crate) fn begin_image(
        &mut self,
        session: &Session,
        id: Option<EntityId>,
        name: String,
        mut image: Image,
    ) -> Result<(), String> {
        if !self.mesh_placement_ready() {
            return Err("Finish the current operation before placing an image".into());
        }
        if id.is_none() {
            if let Some(hit) = self.selected_face_hit()
                && let Ok(plane) = self.selected_face_preview(session)
            {
                let f = plane.world_frame;
                image.placement.frame = ReferenceFrame {
                    origin_mm: f.point(f.coordinates(hit.point_mm)),
                    u: f.u,
                    v: f.v,
                };
                image.placement.depth = Depth::Front;
            } else {
                image.placement.frame.origin_mm = self.camera.target.map(f64::from);
            }
        }
        self.selected = None;
        self.whole_sketch = None;
        self.tree_selection.clear();
        self.solid.clear();
        self.cancel_profile_clicks();
        self.architecture.set_plan(false, &mut self.camera);
        self.show_inspector = true;
        self.reference_image = Some(Draft {
            stamp: session.stamp(),
            id: id.unwrap_or_default(),
            name,
            image,
            pick_face: false,
            drag: None,
            rotation: 90.,
            axis: 2,
            error: None,
        });
        Ok(())
    }
    pub(crate) fn apply_image(
        &mut self,
        session: &mut Session,
        remove: bool,
    ) -> Result<(), String> {
        let d = self
            .reference_image
            .as_ref()
            .ok_or("Choose a reference image")?;
        session
            .validate_stamp(&d.stamp)
            .map_err(|e| e.to_string())?;
        if d.pick_face && !remove {
            return Err("Choose a planar face first".into());
        }
        let prepared = raster::prepare(
            session,
            session.revision(),
            Actor::local(Channel::Ui),
            d.id,
            (!remove).then_some((d.name.as_str(), &d.image)),
        )
        .map_err(|e| e.to_string())?;
        session.commit(prepared).map_err(|e| e.to_string())?;
        self.tree_selection.clear();
        if !remove {
            self.tree_selection.insert(d.id);
        }
        self.message = if remove {
            text("Reference image removed")
        } else {
            text("Reference image saved")
        }
        .into();
        self.reference_image = None;
        Ok(())
    }
    pub(super) fn image_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        let d = self.reference_image.as_mut().unwrap();
        let remove = session.document().get(d.id).is_some()
            && inspector_action(ui, text("Remove reference image"), true).clicked();
        let action = d.controls(ui);
        if action.cancel {
            self.cancel_model();
        } else if (remove || action.apply)
            && let Err(error) = self.apply_image(session, remove)
        {
            self.reference_image.as_mut().unwrap().error = Some(error);
        }
    }

    pub(super) fn image_pointer(
        &mut self,
        response: &egui::Response,
        painter: &egui::Painter,
        session: &Session,
        scene: Option<&crate::viewport::Scene>,
    ) {
        let section = self.modeling_section();
        let Some(d) = self.reference_image.as_mut() else {
            return;
        };
        if d.pick_face && response.clicked() {
            let result = (|| {
                let scene = scene.ok_or("Wait for the current model")?;
                let hit = response
                    .interact_pointer_pos()
                    .and_then(|pt| scene.screen_ray(self.camera, response.rect, pt))
                    .and_then(|ray| scene.pick_face_section(ray, section))
                    .ok_or("Choose a planar face")?;
                let context = PlaneContext {
                    document: session.document(),
                    revision: session.revision(),
                    scene: Some(scene),
                    report: self.evaluated.as_ref(),
                    occurrence: Some(hit.instance),
                    section,
                };
                let f = crate::sketch_plane::selected_face(context, &hit)?.world_frame;
                d.image.placement.frame = ReferenceFrame {
                    origin_mm: f.point(f.coordinates(hit.point_mm)),
                    u: f.u,
                    v: f.v,
                };
                d.image.placement.depth = Depth::Front;
                d.pick_face = false;
                Ok::<_, String>(())
            })();
            d.error = result.err();
            response.ctx.request_repaint();
        } else {
            d.pointer(response, painter, self.camera);
        }
    }
}

use crate::viewport::ReferencePlane;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Cache {
    stamp: Option<SessionStamp>,
    saved: Vec<(EntityId, ReferencePlane)>,
    draft: Option<ReferencePlane>,
}

fn plane(image: &Image) -> Result<ReferencePlane, String> {
    Ok(ReferencePlane {
        hash: image.hash,
        size: image.size,
        placement: image.placement,
        rgba: image.rgba().map_err(|e| e.to_string())?.into(),
    })
}
impl SketchEditor {
    pub(super) fn refresh_images(&mut self, session: &Session, developed: bool) {
        if developed {
            self.solid.references = Arc::default();
            return;
        }
        let stamp = session.stamp();
        if self.image_cache.stamp.as_ref() != Some(&stamp) {
            let mut saved = Vec::new();
            for entity in raster::images(session.document()) {
                if !self.overlay_visible(entity.id) {
                    continue;
                }
                let result = raster::read(entity)
                    .map_err(|e| e.to_string())
                    .and_then(|image| {
                        if let Some((_, cached)) = self
                            .image_cache
                            .saved
                            .iter()
                            .find(|(_, p)| p.hash == image.hash && p.size == image.size)
                        {
                            return Ok(ReferencePlane {
                                placement: image.placement,
                                ..cached.clone()
                            });
                        }
                        plane(&image)
                    });
                match result {
                    Ok(p) => saved.push((entity.id, p)),
                    Err(error) => self.message = error,
                }
            }
            self.image_cache.saved = saved;
            self.image_cache.stamp = Some(stamp);
        }
        let draft = self.reference_image.as_ref();
        let mut references: Vec<_> = self
            .image_cache
            .saved
            .iter()
            .filter(|(id, _)| draft.is_none_or(|d| d.id != *id))
            .map(|(_, plane)| plane.clone())
            .collect();
        if let Some(d) = draft {
            if self
                .image_cache
                .draft
                .as_ref()
                .is_none_or(|p| p.hash != d.image.hash)
            {
                self.image_cache.draft = plane(&d.image).ok();
            }
            if let Some(p) = &self.image_cache.draft {
                references.push(ReferencePlane {
                    placement: d.image.placement,
                    ..p.clone()
                });
            }
        } else {
            self.image_cache.draft = None;
        }
        self.solid.references = references.into();
    }
}

#[cfg(test)]
impl SketchEditor {
    pub(crate) fn displayed_reference(&self) -> Option<Placement> {
        self.solid.references.first().map(|p| p.placement)
    }
}

//! World-space drawing with a camera-relative depth for unsnapped clicks.
use super::*;
use crate::{
    inspector_actions::{self, Button, Owner},
    localization::text,
    modeling::{SnapPoint, nearest_snap_point, snap_points},
};
use multicad_core::{
    commands::SessionStamp,
    model::spatial::{self, Point, Segment},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grip {
    Start,
    Through(usize),
    End(usize),
}
impl Grip {
    fn point(self, sketch: &mut spatial::Sketch) -> &mut Point {
        match self {
            Self::Start => &mut sketch.start,
            Self::Through(i) => sketch.segments[i].through.as_mut().expect("arc grip"),
            Self::End(i) => &mut sketch.segments[i].end,
        }
    }
}

mod workplanes;
pub(super) use workplanes::WorkplaneEdit;

pub(super) struct Draft {
    plane: Option<Datum>,
    stamp: SessionStamp,
    pub(super) id: EntityId,
    name: String,
    channel: Channel,
    pub(super) sketch: Option<spatial::Sketch>,
    depth: String,
    arc: bool,
    through: Option<Point>,
    grip: Option<Grip>,
    xyz: [String; 3],
    error: Option<String>,
}
impl Draft {
    fn origin(&self) -> Point {
        self.sketch.as_ref().map_or([0.; 3], |s| s.end())
    }
    fn add(&mut self, p: Point) -> Result<(), String> {
        if p.iter().any(|v| !v.is_finite() || v.abs() > 1e9) {
            return Err("Use finite coordinates within ±1 billion mm".into());
        }
        let starting = self.sketch.is_none();
        let mut next = self.sketch.clone();
        if let Some(s) = next.as_mut() {
            if let Some(grip) = self.grip {
                *grip.point(s) = p;
            } else if self.arc && self.through.is_none() {
                if p == s.end() {
                    return Err("Choose a point away from the arc start".into());
                }
                self.depth = "0".into();
                self.through = Some(p);
                self.xyz = p.map(|x| x.to_string());
                return Ok(());
            } else {
                s.segments.push(Segment::new(self.through, p));
            }
            s.validate().map_err(|e| e.to_string())?;
        } else {
            next = Some(spatial::Sketch {
                start: p,
                segments: vec![],
            });
        }
        self.depth = "0".into();
        self.sketch = next;
        self.grip = None;
        self.through = None;
        self.arc &= starting;
        self.xyz = self.origin().map(|x| x.to_string());
        Ok(())
    }
    fn anchor(&self) -> Point {
        match (&self.sketch, self.grip) {
            (Some(s), Some(Grip::Start)) => s.start,
            (Some(s), Some(Grip::Through(i))) => s.segments[i].through.expect("arc grip"),
            (Some(s), Some(Grip::End(i))) => s.segments[i].end,
            _ => self.through.unwrap_or_else(|| self.origin()),
        }
    }

    fn coordinates(&self) -> Result<Point, String> {
        let mut point = [0.; 3];
        for (v, input) in point.iter_mut().zip(&self.xyz) {
            *v = input
                .trim()
                .replace(',', ".")
                .parse()
                .map_err(|_| "Enter X, Y and Z in millimeters")?;
        }
        Ok(point)
    }
    fn typed(&mut self) -> Result<(), String> {
        self.add(self.coordinates()?)
    }
    fn action(&self) -> &'static str {
        if self.grip.is_some() {
            "Update point"
        } else if self.sketch.is_none() {
            "Set start point"
        } else if !self.arc {
            "Add line"
        } else if self.through.is_none() {
            "Set point on arc"
        } else {
            "Set arc end"
        }
    }
    fn ready(&self) -> bool {
        self.sketch.is_some()
            && self.through.is_none()
            && self.grip.is_none()
            && !self.name.trim().is_empty()
    }
    fn controls(&mut self, ui: &mut egui::Ui) -> inspector_actions::Clicks {
        let label = ui.label(text("Name"));
        ui.add(crate::controls::inspector_text_edit(&mut self.name).desired_width(f32::INFINITY))
            .labelled_by(label.id);
        let caption = ui.label(text("Depth offset (mm)"));
        ui.add(crate::controls::inspector_text_edit(&mut self.depth).desired_width(f32::INFINITY))
            .labelled_by(caption.id);
        ui.small(text("Click at the last point’s depth or enter XYZ. Positive offsets move toward you. Hold Shift to skip snaps."));
        if self.sketch.is_some() && self.grip.is_none() {
            ui.horizontal(|ui| {
                if ui
                    .selectable_value(&mut self.arc, false, text("Line"))
                    .changed()
                {
                    self.through = None;
                }
                ui.selectable_value(&mut self.arc, true, text("Arc"));
            });
        }
        let mut enter = false;
        for (label, value) in ["X", "Y", "Z"].into_iter().zip(&mut self.xyz) {
            ui.horizontal(|ui| {
                let caption = ui.label(label);
                let r = ui
                    .add(crate::controls::inspector_text_edit(value).desired_width(f32::INFINITY))
                    .labelled_by(caption.id);
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            });
        }
        if inspector_action(ui, text(self.action()), true).clicked() || enter {
            self.error = self.typed().err();
        }
        if let Some(msg) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(msg));
        }
        if let Some(s) = &mut self.sketch {
            if self.grip.is_some() || self.through.is_some() {
                if inspector_action(ui, text("Cancel point"), true).clicked() {
                    self.through = None;
                    self.grip = None;
                    self.error = None;
                    self.depth = "0".into();
                    self.xyz = s.end().map(|x| x.to_string());
                }
            } else {
                if !s.segments.is_empty()
                    && inspector_action(ui, text("Remove last segment"), true).clicked()
                {
                    s.segments.pop();
                    self.depth = "0".into();
                    self.xyz = s.end().map(|x| x.to_string());
                    self.error = None;
                }
                ui.separator();
                ui.strong(text("Edit points"));
                let mut pick = None;
                let mut row = |ui: &mut egui::Ui, grip, label: &str, p: Point| {
                    let [x, y, z] = p;
                    if ui
                        .selectable_label(false, format!("{label}  {x:.2}, {y:.2}, {z:.2}"))
                        .clicked()
                    {
                        pick = Some(grip);
                    }
                };
                row(ui, Grip::Start, text("Start"), s.start);
                for (i, c) in s.segments.iter().enumerate() {
                    if let Some(p) = c.through {
                        row(
                            ui,
                            Grip::Through(i),
                            &format!("{} {}", i + 1, text("Arc")),
                            p,
                        )
                    }
                    row(
                        ui,
                        Grip::End(i),
                        &format!("{} {}", i + 1, text("End")),
                        c.end,
                    );
                }
                if let Some(grip) = pick {
                    self.depth = "0".into();
                    self.grip = Some(grip);
                    self.xyz = grip.point(s).map(|x| x.to_string());
                }
            }
        }
        inspector_actions::row(
            ui,
            Owner::Drawing,
            None,
            Button::new(text("Apply"), self.ready(), text("Save the 3D sketch")),
            Button::new(text("Cancel"), true, text("Discard the 3D sketch draft")),
        )
    }
}

impl SketchEditor {
    pub(crate) fn spatial_active(&self) -> bool {
        self.spatial.is_some()
    }
    pub(crate) fn begin_spatial(
        &mut self,
        session: &Session,
        id: Option<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        if self.has_pending_edits() || self.picking || self.editing || self.measurement.active() {
            return Err("Finish the active tool before opening 3D Sketch".into());
        }
        let document = session.document();
        let sketch = id
            .map(|id| spatial::read(document, id))
            .transpose()
            .map_err(|e| e.to_string())?;
        let name = id
            .and_then(|id| document.get(id))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| {
                format!(
                    "{} {}",
                    text("3D Sketch"),
                    1 + document
                        .entities()
                        .filter(|e| spatial::is_sketch(&e.data))
                        .count()
                )
            });
        self.selected = None;
        self.whole_sketch = None;
        self.tree_selection.clear();
        self.solid.clear();
        self.cancel_profile_clicks();
        let xyz = sketch
            .as_ref()
            .map_or([0.; 3], |s| s.end())
            .map(|x| x.to_string());
        self.spatial_return = None;
        self.show_inspector = true;
        self.spatial = Some(Draft {
            plane: Some(Datum::Xy),
            stamp: session.stamp(),
            id: id.unwrap_or_default(),
            name,
            sketch,
            channel,
            depth: "0".into(),
            arc: false,
            through: None,
            grip: None,
            xyz,
            error: None,
        });
        Ok(())
    }
    pub(crate) fn apply_spatial(&mut self, session: &mut Session) -> Result<(), String> {
        let draft = self
            .spatial
            .as_ref()
            .filter(|d| d.ready())
            .ok_or("Finish entering the 3D sketch point first")?;
        session
            .validate_stamp(&draft.stamp)
            .map_err(|e| e.to_string())?;
        let path = draft.sketch.as_ref().unwrap();
        if !session.document().get(draft.id).is_some_and(|entity| {
            entity.name == draft.name
                && spatial::read(session.document(), draft.id).as_ref().ok() == Some(path)
        }) {
            let prepared = spatial::prepare(
                session,
                session.revision(),
                Actor::local(draft.channel),
                draft.id,
                draft.name.clone(),
                path,
            )
            .map_err(|e| e.to_string())?;
            session.commit(prepared).map_err(|e| e.to_string())?;
        }
        self.tree_selection = std::collections::BTreeSet::from([draft.id]);
        self.message = format!("{} · {}", draft.name, text("3D sketch saved"));
        self.spatial = None;
        Ok(())
    }
    pub(super) fn spatial_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        if self.workplane_controls(ui, session) {
            return;
        }
        let action = self.spatial.as_mut().unwrap().controls(ui);
        if action.cancel {
            self.cancel_model();
        } else if action.apply
            && let Err(error) = self.apply_spatial(session)
        {
            self.spatial.as_mut().unwrap().error = Some(error);
        }
    }

    pub(super) fn spatial_pointer(
        &mut self,
        passive: &[super::PaneView],
        response: &egui::Response,
        session: &Session,
        scene: Option<&crate::viewport::Scene>,
        rect: Rect,
        painter: &egui::Painter,
    ) {
        let Some(draft) = &self.spatial else { return };
        let Some(pointer) = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
            .or_else(|| response.hover_pos())
        else {
            return;
        };
        if !rect.contains(pointer) {
            return;
        }
        let snap = if self.geometry_snap && !response.ctx.input(|i| i.modifiers.shift) {
            let mut candidates = scene
                .map(|s| snap_points(session, s, |_| true, |p| p))
                .unwrap_or_default();
            candidates.extend(self.visible_solved_sketch_snap(session, rect, Some(pointer)));
            for e in session.document().entities().filter(|e| {
                e.id != draft.id
                    && spatial::is_sketch(&e.data)
                    && self.overlay_visible(e.id)
                    && (self.tree.show_sources() || !self.solid_source_sketches.contains(&e.id))
            }) {
                if let Ok(path) = spatial::read(session.document(), e.id) {
                    candidates.extend(
                        std::iter::once(path.start)
                            .chain(
                                path.segments
                                    .iter()
                                    .flat_map(|s| s.through.into_iter().chain([s.end])),
                            )
                            .map(|p| SnapPoint {
                                owner: Some(e.id),
                                canonical: p,
                                shown: p,
                                label: "Sketch reference",
                            }),
                    );
                }
            }
            let section = self.modeling_section();
            candidates.retain(|p| section.is_none_or(|plane| plane.contains(p.shown)));
            nearest_snap_point(self.camera, rect, pointer, &candidates)
        } else {
            None
        };
        let point = if let Some((
            SnapPoint {
                canonical, label, ..
            },
            pos,
        )) = snap
        {
            painter.circle_stroke(pos, 6., Stroke::new(2., Color32::LIGHT_GREEN));
            painter.text(
                pos + Vec2::new(9., -9.),
                Align2::LEFT_BOTTOM,
                text(label),
                FontId::proportional(12.),
                Color32::LIGHT_GREEN,
            );
            canonical
        } else {
            let offset = draft
                .depth
                .trim()
                .replace(',', ".")
                .parse::<f64>()
                .ok()
                .filter(|n| n.is_finite() && n.abs() <= 1e9);
            let Some(point) =
                offset.and_then(|d| at_depth(self.camera, rect, pointer, draft.anchor(), d))
            else {
                painter.text(
                    pointer + Vec2::new(12., 10.),
                    Align2::LEFT_TOP,
                    text("Enter a visible depth in mm"),
                    FontId::proportional(12.),
                    Color32::LIGHT_RED,
                );
                return;
            };
            painter.circle_stroke(pointer, 4., Stroke::new(1.5, Color32::LIGHT_GREEN));
            point
        };
        for pane in passive {
            pane.working_point(point);
        }
        let [x, y, z] = point;
        painter.text(
            pointer + Vec2::new(12., 10.),
            Align2::LEFT_TOP,
            format!("{x:.2}, {y:.2}, {z:.2} mm"),
            FontId::monospace(12.),
            Color32::WHITE,
        );
        if response.clicked() {
            let draft = self.spatial.as_mut().unwrap();
            draft.error = draft.add(point).err();
        } else if draft.sketch.is_some() && draft.grip.is_none() {
            draw_leg(
                painter,
                self.camera,
                rect,
                draft.origin(),
                &Segment {
                    id: EntityId::nil(),
                    through: draft.through,
                    end: point,
                },
                Color32::LIGHT_GREEN,
            );
        }
    }
}

/// Intersect the pointer ray at the anchor’s view depth. In perspective
/// an offset must change the distance along the ray to keep the cursor aligned.
fn at_depth(
    camera: Camera,
    rect: Rect,
    pointer: egui::Pos2,
    anchor: Point,
    offset: f64,
) -> Option<Point> {
    let [u, v, n] = camera.basis().map(|a| a.map(f64::from));
    let frame = multicad_core::sketch::Frame {
        origin: std::array::from_fn(|i| anchor[i] + offset * n[i]),
        u,
        v,
        n,
    };
    camera
        .on_plane(pointer, rect, frame)
        .map(|uv| frame.point(uv))
}

fn draw_leg(
    painter: &egui::Painter,
    camera: Camera,
    rect: Rect,
    start: Point,
    leg: &Segment,
    color: Color32,
) {
    let Ok(bend) = leg.bend(start) else { return };
    let count = bend.map_or(1, |b| (b.radians * 24.).ceil() as usize);
    let mut previous = start;
    for i in 1..=count {
        let next = if i == count {
            leg.end
        } else {
            bend.unwrap().point(start, i as f64 / count as f64)
        };
        if let Some(line) = camera.segment(previous, next, rect) {
            painter.line_segment(line, Stroke::new(2., color));
        }
        previous = next;
    }
}

pub(super) fn paint(
    painter: &egui::Painter,
    camera: Camera,
    rect: Rect,
    sketch: &spatial::Sketch,
    selected: bool,
) {
    let color = if selected {
        Color32::GOLD
    } else {
        Color32::LIGHT_BLUE
    };
    let point = |p: Point| {
        let [x, y, z] = camera.project(p.map(|v| v as f32), rect);
        if !camera.perspective || z > 0.1 {
            painter.circle_filled(egui::pos2(x, y), 3.5, color);
        }
    };
    let mut from = sketch.start;
    point(from);
    for leg in &sketch.segments {
        draw_leg(painter, camera, rect, from, leg, color);
        if let Some(mid) = leg.through {
            point(mid)
        }
        point(leg.end);
        from = leg.end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spatial_pointer_stays_at_the_cursor_when_depth_changes_in_any_projection() {
        let rect = Rect::from_min_size(egui::pos2(45., 85.), egui::vec2(740., 550.));
        let cursor = rect.center() + Vec2::new(73., -48.);
        let last = [12., 8., 5.];
        for perspective in [true, false] {
            for pitch in [0., 0.6, std::f32::consts::FRAC_PI_2] {
                let camera = Camera {
                    perspective,
                    pitch,
                    ..Default::default()
                };
                let n = camera.basis()[2].map(f64::from);
                for depth in [-25., 0., 25.] {
                    let p = at_depth(camera, rect, cursor, last, depth).unwrap();
                    let delta = std::array::from_fn(|i| p[i] - last[i]);
                    assert!((multicad_core::sketch::dot(delta, n) - depth).abs() < 0.001);
                    let [x, y, _] = camera.project(p.map(|v| v as f32), rect);
                    assert!(egui::pos2(x, y).distance(cursor) < 0.001);
                }
            }
        }
    }
}

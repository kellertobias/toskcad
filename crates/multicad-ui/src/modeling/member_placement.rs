//! Shared direct placement for a Batten or a single Metal frame member.
use super::controller::MemberPlacementReferences;
use super::gizmo::{
    Interaction, PlacementViewport,
    math::{Point, add, axis_angle, dot, mul, plane_point, sub},
};
use super::placement::points;
use crate::{camera::Camera, egui, numeric_field::NumericField, preferences};
use multicad_core::{
    model::{self, NumericTransform},
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Pose {
    pub points: [Point; 2],
    pub roll_deg: f64,
    pub reference: Option<[Point; 2]>,
}
impl Pose {
    fn span(self) -> Point {
        sub(self.points[1], self.points[0])
    }
    fn length(self) -> f64 {
        dot(self.span(), self.span()).sqrt()
    }
    fn axis(self) -> Point {
        let length = self.length();
        if length > 1e-6 {
            mul(self.span(), 1. / length)
        } else {
            [1., 0., 0.]
        }
    }
    fn section_reference(self) -> Option<Point> {
        self.reference
            .map(|[u, normal]| model::frame_section_reference(self.axis(), u, normal))
    }
    /// Orientation from the unturned member along its drawing plane's U.
    fn rotation_reference(self) -> Result<(Point, f64), String> {
        let reference_axis = self.reference.map_or([1., 0., 0.], |[u, _]| u);
        let reference_height = self
            .reference
            .map(|[u, normal]| model::frame_section_reference(reference_axis, u, normal));
        let original = model::member_frame(reference_axis, reference_height, 0.);
        let current = model::member_frame(
            self.axis(),
            self.section_reference(),
            self.roll_deg.to_radians(),
        );
        let rotation = std::array::from_fn(|row| {
            std::array::from_fn(|column| {
                current.x[row] * original.x[column]
                    + current.y[row] * original.y[column]
                    + current.axis[row] * original.axis[column]
            })
        });
        axis_angle(rotation)
    }
    fn moved_end(mut self, end: usize, target: Point, fixed_length: bool) -> Self {
        if !fixed_length {
            self.points[end] = target;
        } else if end == 0 {
            let delta = sub(target, self.points[0]);
            self.points = self.points.map(|point| add(point, delta));
        } else {
            let direction = sub(target, self.points[0]);
            let length = dot(direction, direction).sqrt();
            if length > 1e-6 {
                self.points[1] = add(self.points[0], mul(direction, self.length() / length));
            }
        }
        self
    }
    fn transformed(
        self,
        transform: &NumericTransform,
        parameters: &EvaluatedParameters,
    ) -> Result<Self, String> {
        let rigid = transform
            .resolve(parameters)
            .map_err(|error| error.to_string())?;
        Ok(self.placed(rigid))
    }
    pub(super) fn placed(self, rigid: model::RigidPose) -> Self {
        if rigid == model::RigidPose::default() {
            return self;
        }
        let mut next = Self {
            points: self.points.map(|point| rigid.point(point)),
            ..self
        };
        let old = model::member_frame(
            self.axis(),
            self.section_reference(),
            self.roll_deg.to_radians(),
        );
        let neutral = model::member_frame(next.axis(), next.section_reference(), 0.);
        let turned_x = rigid.vector(old.x);
        let roll = dot(turned_x, neutral.y)
            .portable_atan2(dot(turned_x, neutral.x))
            .to_degrees();
        let delta = (roll - self.roll_deg + 180.).rem_euclid(360.) - 180.;
        if delta.abs() > 1e-8 {
            next.roll_deg = self.roll_deg + delta;
        }
        next
    }
    fn valid(self) -> bool {
        self.points
            .iter()
            .flatten()
            .all(|coordinate| coordinate.is_finite())
            && self.length() > 1e-6
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum MemberSelection {
    #[default]
    Start,
    End,
    Whole,
}

impl MemberSelection {
    pub(super) fn endpoint(self) -> Option<usize> {
        match self {
            Self::Start => Some(0),
            Self::End => Some(1),
            Self::Whole => None,
        }
    }
}

struct EndDrag {
    end: usize,
    pose: Pose,
    plane_normal: Point,
    pointer_origin: Point,
    press: egui::Pos2,
    moved: bool,
    camera: crate::camera::Camera,
    rect: egui::Rect,
}
struct GizmoDrag {
    pose: Pose,
    numeric: NumericTransform,
}
#[derive(Default)]
pub(super) struct MemberPlacement {
    direction_length: bool,
    selection: MemberSelection,
    end_drag: Option<EndDrag>,
    gizmo_drag: Option<GizmoDrag>,
    gizmo: Interaction,
    fit_checked: bool,
}
pub(super) struct PlacementEdit {
    pub pose: Option<Pose>,
    pub owned: bool,
}

fn empty_member_space(
    input: &PlacementViewport<'_>,
    references: MemberPlacementReferences,
    pixels: [Option<egui::Pos2>; 2],
    pointer: egui::Pos2,
) -> bool {
    if !input.rect.contains(pointer)
        || pixels
            .into_iter()
            .flatten()
            .any(|point| point.distance(pointer) <= 10.)
    {
        return false;
    }
    if let [Some(a), Some(b)] = pixels {
        let line = b - a;
        let fraction = ((pointer - a).dot(line) / line.length_sq().max(1e-6)).clamp(0., 1.);
        if pointer.distance(a + line * fraction) <= 8. {
            return false;
        }
    }
    input.camera.ray(pointer, input.rect).is_some_and(|ray| {
        input
            .scene
            .is_none_or(|scene| scene.pick_face_section(ray, references.section).is_none())
    })
}

impl MemberSelection {
    pub(super) fn coordinate_labels(self) -> Option<(usize, &'static str, [&'static str; 3])> {
        match self {
            Self::Start => Some((0, "Start coordinates", ["Start X", "Start Y", "Start Z"])),
            Self::End => Some((1, "End coordinates", ["End X", "End Y", "End Z"])),
            Self::Whole => None,
        }
    }
}
pub(super) fn paint_section(
    ui: &egui::Ui,
    input: &PlacementViewport<'_>,
    start: Vec<Point>,
    end: Vec<Point>,
) {
    for (camera, rect) in std::iter::once((input.camera, input.rect))
        .chain(input.passive.iter().map(|pane| (pane.camera, pane.rect)))
    {
        let painter = ui.painter_at(rect);
        let color = egui::Color32::from_rgba_unmultiplied(160, 200, 230, 160);
        let stroke = egui::Stroke::new(1., color);
        for outline in [&start, &end] {
            for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
                if let Some(line) = camera.segment(a, b, rect) {
                    painter.line_segment(line, stroke);
                }
            }
        }
        for (&a, &b) in start.iter().zip(&end).step_by((start.len() / 8).max(1)) {
            if let Some(line) = camera.segment(a, b, rect) {
                painter.line_segment(line, stroke);
            }
        }
    }
}

impl MemberPlacement {
    pub(super) fn selection(&self) -> MemberSelection {
        self.selection
    }

    pub(super) fn select(&mut self, selection: MemberSelection) {
        if self.selection != selection {
            self.selection = selection;
            self.reset_gestures();
        }
    }

    fn reset_gestures(&mut self) {
        self.end_drag = None;
        self.gizmo_drag = None;
        self.gizmo = Interaction::default();
    }

    pub fn dragging(&self) -> bool {
        self.end_drag.is_some() || self.gizmo.active()
    }
    pub fn use_point_fields(&self) -> bool {
        !self.direction_length
    }
    pub fn take_fit(
        &mut self,
        pose: Pose,
        camera: crate::camera::Camera,
        rect: egui::Rect,
    ) -> Option<[Point; 2]> {
        if std::mem::replace(&mut self.fit_checked, true) {
            return None;
        }
        let visible = rect.shrink(32.);
        if pose.points.iter().all(|point| {
            let [x, y, depth] = camera.project(point.map(|v| v as f32), rect);
            visible.contains(egui::pos2(x, y)) && (!camera.perspective || depth > 0.1)
        }) {
            return None;
        }
        let [a, b] = pose.points;
        let pad = (pose.length() * 0.1).max(25.);
        Some([
            std::array::from_fn(|i| a[i].min(b[i]) - pad),
            std::array::from_fn(|i| a[i].max(b[i]) + pad),
        ])
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        pose: Pose,
        allow_exact_points: bool,
    ) -> Option<Pose> {
        use crate::localization::text;
        let mut next = pose;
        let previous_tool = self.direction_length;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.direction_length, false, text("Point to point"));
            ui.selectable_value(
                &mut self.direction_length,
                true,
                text("Start point, direction and length"),
            );
        });
        if previous_tool != self.direction_length {
            self.reset_gestures();
        }
        if self.selection() == MemberSelection::Whole {
            ui.small(text(
                "Drag an axis to move the member or a ring to rotate it about its center.",
            ));
        } else {
            ui.small(text(if self.direction_length {
                "Drag Start to position the member. Drag Direction to turn it while keeping its length."
            } else {
                "Select or drag either endpoint. Click empty space to move or rotate the whole member."
            }));
        }

        if self.direction_length {
            let axis = pose.axis();
            let mut azimuth = axis[1].portable_atan2(axis[0]).to_degrees();
            let mut elevation = axis[2]
                .portable_atan2(axis[0].portable_hypot(axis[1]))
                .to_degrees();
            let unit = preferences::length_unit();
            let mut length = unit.from_mm(pose.length());
            let entered_azimuth = NumericField::new(crate::localization::text("Azimuth"), "deg")
                .id(ui.make_persistent_id("member-azimuth"))
                .value(ui, &mut azimuth, -360. ..=360.)
                .input
                .changed();
            let entered_elevation =
                NumericField::new(crate::localization::text("Elevation angle"), "deg")
                    .id(ui.make_persistent_id("member-elevation"))
                    .value(ui, &mut elevation, -90. ..=90.)
                    .input
                    .changed();
            let entered_length =
                NumericField::new(crate::localization::text("Length"), unit.symbol())
                    .id(ui.make_persistent_id("member-length"))
                    .value(ui, &mut length, 0.001..=unit.from_mm(1e9))
                    .input
                    .changed();
            if entered_azimuth || entered_elevation || entered_length {
                let direction = if entered_azimuth || entered_elevation {
                    let (sn, cs) = azimuth.to_radians().portable_sin_cos();
                    let (up, horizontal) = elevation.to_radians().portable_sin_cos();
                    [cs * horizontal, sn * horizontal, up]
                } else {
                    axis
                };
                next.points[1] = add(next.points[0], mul(direction, unit.to_mm(length)));
            }
        } else if allow_exact_points
            && let Some((end, title, labels)) = self.selection().coordinate_labels()
        {
            let unit = preferences::length_unit();
            ui.strong(text(title));
            for (axis, label) in labels.into_iter().enumerate() {
                let mut value = unit.from_mm(next.points[end][axis]);
                if NumericField::new(text(label), unit.symbol())
                    .id(ui.make_persistent_id(("member-point", end, axis)))
                    .value(ui, &mut value, -1e9..=1e9)
                    .input
                    .changed()
                {
                    next.points[end][axis] = unit.to_mm(value);
                }
            }
        }
        (next != pose && next.valid()).then_some(next)
    }

    pub fn viewport(
        &mut self,
        ui: &mut egui::Ui,
        input: &PlacementViewport<'_>,
        session: &multicad_core::commands::Session,
        pose: Pose,
        references: MemberPlacementReferences,
    ) -> Result<PlacementEdit, String> {
        let parameters = session.parameters();
        let pixels = Self::endpoint_pixels(input.rect, input.camera, pose.points);
        let (pointer, press, clicked, released, down) = ui.input(|events| {
            (
                events.pointer.interact_pos(),
                events.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                }),
                events.pointer.primary_clicked(),
                events.pointer.primary_released(),
                events.pointer.primary_down(),
            )
        });
        let mut marker_pressed = false;
        if !self.dragging()
            && input.start_allowed
            && let Some(press) = press
            && let Some(end) = pixels
                .iter()
                .enumerate()
                .filter_map(|(end, pixel)| Some((end, (*pixel)?.distance(press))))
                .filter(|(_, distance)| *distance <= 10.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(end, _)| end)
        {
            marker_pressed = true;
            self.select(if end == 0 {
                MemberSelection::Start
            } else {
                MemberSelection::End
            });
            let normal = input.camera.basis()[2].map(f64::from);
            if let Some(pointer_origin) = input
                .camera
                .ray(press, input.rect)
                .and_then(|ray| plane_point(ray, pose.points[end], normal))
            {
                self.end_drag = Some(EndDrag {
                    end,
                    pose,
                    plane_normal: normal,
                    pointer_origin,
                    press,
                    moved: false,
                    camera: input.camera,
                    rect: input.rect,
                });
            }
            ui.ctx().request_repaint();
        }
        self.paint_markers(&ui.painter_at(input.rect), pixels);

        let endpoint = self.selection.endpoint();
        let rotation_reference = if endpoint.is_none() {
            Some(pose.rotation_reference()?)
        } else {
            None
        };
        self.gizmo.set_exact_rotation_reference(rotation_reference);
        let numeric = self.gizmo_drag.as_ref().map_or_else(
            || NumericTransform {
                pivot: endpoint
                    .map_or_else(
                        || mul(add(pose.points[0], pose.points[1]), 0.5),
                        |end| pose.points[end],
                    )
                    .map(model::length),
                ..Default::default()
            },
            |drag| drag.numeric.clone(),
        );
        let handles = PlacementViewport {
            start_allowed: input.start_allowed && self.end_drag.is_none() && !marker_pressed,
            ..*input
        };
        let help = if endpoint.is_some() {
            "Drag an axis to move the selected endpoint"
        } else {
            "Drag to move or rotate the whole member"
        };
        let initial = self
            .gizmo_drag
            .as_ref()
            .map_or(&pose.points, |drag| &drag.pose.points);
        let points = endpoint.map_or(initial.as_slice(), |end| &initial[end..=end]);
        let snap = input
            .scene
            .filter(|_| references.geometry_snap && !(self.direction_length && endpoint == Some(1)))
            .map(|scene| super::gizmo::MoveSnap {
                document: session.document(),
                scene,
                section: references.section,
                moving: super::gizmo::Moving::Draft {
                    points,
                    excluded: references.excluded_part,
                },
            });
        let gesture = self.gizmo.show_handles(
            ui,
            &handles,
            &numeric,
            parameters,
            super::gizmo::HandleOptions {
                help: crate::localization::text(help),
                axes_only: endpoint.is_some(),
                move_snap: snap,
            },
        );
        let gesture = match gesture {
            Ok(gesture) => gesture,
            Err(error) => {
                self.reset_gestures();
                return Err(error);
            }
        };
        if self.end_drag.is_some() {
            return self.drag_endpoint(ui, input, references, pose, session, released || !down);
        }

        if gesture.started {
            self.gizmo_drag = Some(GizmoDrag { pose, numeric });
        }
        let mut next = None;
        if let Some(mut numeric) = gesture.changed
            && let Some(drag) = &mut self.gizmo_drag
        {
            let moved = if let Some(end) = endpoint {
                let rigid = numeric
                    .resolve(parameters)
                    .map_err(|error| error.to_string())?;
                let start = drag.pose.points[end];
                let moved = drag
                    .pose
                    .moved_end(end, rigid.point(start), self.direction_length);
                numeric.translation = sub(moved.points[end], start).map(model::length);
                moved
            } else {
                drag.pose.transformed(&numeric, parameters)?
            };
            if moved.valid() {
                next = Some(moved);
                drag.numeric = numeric;
            }
        }
        if gesture.released {
            self.gizmo_drag = None;
        }

        let clicked_empty = !marker_pressed
            && !gesture.input_owned
            && input.start_allowed
            && clicked
            && pointer
                .is_some_and(|pointer| empty_member_space(input, references, pixels, pointer));
        if clicked_empty {
            self.select(MemberSelection::Whole);
            ui.ctx().request_repaint();
        }
        Ok(PlacementEdit {
            pose: next.filter(|candidate| *candidate != pose),
            owned: marker_pressed || gesture.input_owned || clicked_empty,
        })
    }

    fn endpoint_pixels(
        rect: egui::Rect,
        camera: Camera,
        points: [Point; 2],
    ) -> [Option<egui::Pos2>; 2] {
        points.map(|point| {
            let [x, y, depth] = camera.project(point.map(|v| v as f32), rect);
            let pixel = egui::pos2(x, y);
            (rect.contains(pixel) && (!camera.perspective || depth > 0.1)).then_some(pixel)
        })
    }

    pub(super) fn paint_passive_markers(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: Camera,
        points: [Point; 2],
    ) {
        self.paint_markers(painter, Self::endpoint_pixels(rect, camera, points));
    }

    fn paint_markers(&self, painter: &egui::Painter, pixels: [Option<egui::Pos2>; 2]) {
        let cyan = egui::Color32::from_rgb(112, 215, 242);
        if let [Some(a), Some(b)] = pixels {
            painter.line_segment([a, b], egui::Stroke::new(1.5, cyan));
        }
        for (index, point) in pixels.into_iter().enumerate() {
            if let Some(point) = point {
                let selected = self.selection.endpoint() == Some(index);
                let color = if selected { egui::Color32::WHITE } else { cyan };
                painter.circle(
                    point,
                    6.,
                    crate::theme::PANEL,
                    egui::Stroke::new(if selected { 2.5 } else { 2. }, color),
                );
                let label = if index == 0 {
                    "Start"
                } else if self.direction_length {
                    "Direction"
                } else {
                    "End"
                };
                painter.text(
                    point + egui::vec2(8., -8.),
                    egui::Align2::LEFT_BOTTOM,
                    crate::localization::text(label),
                    egui::FontId::proportional(11.),
                    color,
                );
            }
        }
    }

    fn drag_endpoint(
        &mut self,
        ui: &egui::Ui,
        input: &PlacementViewport<'_>,
        references: MemberPlacementReferences,
        pose: Pose,
        session: &multicad_core::commands::Session,
        finished: bool,
    ) -> Result<PlacementEdit, String> {
        let drag = self.end_drag.as_mut().expect("captured endpoint drag");
        if drag.camera != input.camera || drag.rect != input.rect {
            self.reset_gestures();
            return Err("The view changed during the endpoint drag".into());
        }
        let (pointer, shift) =
            ui.input(|events| (events.pointer.interact_pos(), events.modifiers.shift));
        let next = pointer.and_then(|pointer| {
            drag.moved |= pointer.distance_sq(drag.press) > 4.;
            if !drag.moved {
                return None;
            }
            let start = drag.pose.points[drag.end];
            let ray = input.camera.ray(pointer, input.rect)?;
            let world = plane_point(ray, start, drag.plane_normal)?;
            let snapped = if references.geometry_snap && !shift {
                let mut candidates = input.scene.map_or_else(Vec::new, |scene| {
                    let selected = references.excluded_part.into_iter().collect();
                    let excluded = points::moving_instances(session.document(), scene, &selected);
                    points::snap_points(session, scene, |id| !excluded.contains(&id), |p| p)
                });
                candidates.extend(references.sketch_snap);
                candidates.retain(|point| {
                    references
                        .section
                        .is_none_or(|plane| plane.contains(point.shown))
                });
                points::nearest(input.camera, input.rect, pointer, &candidates)
            } else {
                None
            };
            let target = snapped.map_or_else(
                || add(start, sub(world, drag.pointer_origin)),
                |(point, _)| point.canonical,
            );
            let result = drag.pose.moved_end(drag.end, target, self.direction_length);
            for pane in input.passive {
                pane.working_point(result.points[drag.end]);
            }
            let difference = sub(result.points[drag.end], target);
            if let Some((point, screen)) = snapped
                && dot(difference, difference) <= 1e-12
            {
                let painter = ui.painter_at(input.rect);
                let color = crate::viewport::REFERENCE_COLOR;
                painter.circle_stroke(screen, 6., egui::Stroke::new(2., color));
                painter.text(
                    screen + egui::vec2(8., 7.),
                    egui::Align2::LEFT_TOP,
                    crate::localization::text(point.label),
                    egui::FontId::proportional(11.),
                    color,
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            Some(result)
        });
        if finished {
            self.end_drag = None;
        }
        Ok(PlacementEdit {
            pose: next.filter(|candidate| *candidate != pose && candidate.valid()),
            owned: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_ring_angles_start_from_the_members_actual_frame_orientation() {
        let parameters = multicad_core::parameters::evaluate(
            &multicad_core::document::Document::new("Member ring reference").unwrap(),
        )
        .unwrap();
        for (start_axis, reference) in [
            ([1., 0., 0.], None),
            ([0., 1., 0.], Some([[0., 1., 0.], [0., 0., 1.]])),
        ] {
            let pose = Pose {
                points: [[0.; 3], start_axis.map(|value| value * 1000.)],
                roll_deg: 0.,
                reference,
            };
            assert_eq!(pose.rotation_reference().unwrap().1, 0.);
            let rotated = pose
                .transformed(
                    &NumericTransform {
                        angle: model::angle(45.),
                        axis: [0., 0., 1.],
                        ..Default::default()
                    },
                    &parameters,
                )
                .unwrap();
            let (axis, degrees) = rotated.rotation_reference().unwrap();
            assert!((axis[2] * degrees - 45.).abs() < 1e-8);
        }
    }

    #[test]
    fn a_rigid_turn_keeps_the_section_axes_when_a_frame_member_becomes_vertical() {
        let parameters = multicad_core::parameters::evaluate(
            &multicad_core::document::Document::new("Member placement").unwrap(),
        )
        .unwrap();
        let transform = NumericTransform {
            pivot: [500., 0., 0.].map(model::length),
            axis: [0., 1., 0.],
            angle: model::angle(90.),
            ..Default::default()
        };
        let rigid = transform.resolve(&parameters).unwrap();
        for reference in [None, Some([[1., 0., 0.], [0., 0., 1.]])] {
            let pose = Pose {
                points: [[0., 0., 0.], [1000., 0., 0.]],
                roll_deg: 23.,
                reference,
            };
            let turned = pose.transformed(&transform, &parameters).unwrap();
            assert!((turned.length() - 1000.).abs() < 1e-8);
            let from = model::member_frame(
                pose.axis(),
                pose.section_reference(),
                pose.roll_deg.to_radians(),
            );
            let to = model::member_frame(
                turned.axis(),
                turned.section_reference(),
                turned.roll_deg.to_radians(),
            );
            for (source, rotated) in [(from.x, to.x), (from.y, to.y)] {
                assert!(dot(rigid.vector(source), rotated) > 1. - 1e-12);
            }
        }
    }
}

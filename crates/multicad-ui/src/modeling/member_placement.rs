//! Shared direct placement for a Batten or a single Metal frame member.
use super::gizmo::{
    Interaction, PlacementViewport,
    math::{Point, add, dot, mul, plane_point, sub},
};
use crate::{egui, numeric_field::NumericField, preferences};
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
        Ok(next)
    }
    fn valid(self) -> bool {
        self.points
            .iter()
            .flatten()
            .all(|coordinate| coordinate.is_finite())
            && self.length() > 1e-6
    }
}

struct EndDrag {
    end: usize,
    pose: Pose,
    plane_normal: Point,
    pointer_origin: Point,
    camera: crate::camera::Camera,
    rect: egui::Rect,
}
struct WholeDrag {
    pose: Pose,
    numeric: NumericTransform,
}
#[derive(Default)]
pub(super) struct MemberPlacement {
    direction_length: bool,
    whole_member: bool,
    end_drag: Option<EndDrag>,
    whole_drag: Option<WholeDrag>,
    gizmo: Interaction,
    fit_checked: bool,
}
pub(super) struct PlacementEdit {
    pub pose: Option<Pose>,
    pub owned: bool,
}
pub(super) fn paint_section(
    ui: &egui::Ui,
    input: &PlacementViewport<'_>,
    start: Vec<Point>,
    end: Vec<Point>,
) {
    let painter = ui.painter_at(input.rect);
    let color = egui::Color32::from_rgba_unmultiplied(160, 200, 230, 160);
    let stroke = egui::Stroke::new(1., color);
    for outline in [&start, &end] {
        for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            if let Some(line) = input.camera.segment(a, b, input.rect) {
                painter.line_segment(line, stroke);
            }
        }
    }
    for (&a, &b) in start.iter().zip(&end).step_by((start.len() / 8).max(1)) {
        if let Some(line) = input.camera.segment(a, b, input.rect) {
            painter.line_segment(line, stroke);
        }
    }
}

impl MemberPlacement {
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
        let mut next = pose;
        let previous_tool = (self.direction_length, self.whole_member);
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.direction_length,
                false,
                crate::localization::text("Point to point"),
            );
            ui.selectable_value(
                &mut self.direction_length,
                true,
                "Start point, direction and length",
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(
                &mut self.whole_member,
                false,
                crate::localization::text("Adjust endpoints"),
            );
            ui.selectable_value(
                &mut self.whole_member,
                true,
                crate::localization::text("Move / rotate member"),
            );
        });
        if previous_tool != (self.direction_length, self.whole_member) {
            self.end_drag = None;
            self.whole_drag = None;
            self.gizmo = Interaction::default();
        }
        if self.whole_member {
            ui.small(crate::localization::text(
                "Drag an axis to move the member or a ring to rotate it about its center.",
            ));
        } else {
            ui.small(if self.direction_length {
                "Drag Start to position the member. Drag Direction to turn it while keeping its length."
            } else {
                "Drag Start and End in the viewport. Orbit to adjust depth or enter exact coordinates."
            });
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
        } else if allow_exact_points {
            let unit = preferences::length_unit();
            for (end, name) in ["Start", "End"].into_iter().enumerate() {
                ui.collapsing(format!("{name} coordinates"), |ui| {
                    for (axis, coordinate) in ["X", "Y", "Z"].into_iter().enumerate() {
                        let mut value = unit.from_mm(next.points[end][axis]);
                        if NumericField::new(&format!("{name} {coordinate}"), unit.symbol())
                            .id(ui.make_persistent_id(("member-point", end, axis)))
                            .value(ui, &mut value, -1e9..=1e9)
                            .input
                            .changed()
                        {
                            next.points[end][axis] = unit.to_mm(value);
                        }
                    }
                });
            }
        }
        (next != pose && next.valid()).then_some(next)
    }

    pub fn viewport(
        &mut self,
        ui: &mut egui::Ui,
        input: &PlacementViewport<'_>,
        parameters: &EvaluatedParameters,
        pose: Pose,
    ) -> Result<PlacementEdit, String> {
        let points = pose.points.map(|point| {
            let [x, y, depth] = input.camera.project(point.map(|v| v as f32), input.rect);
            let pixel = egui::pos2(x, y);
            (input.rect.contains(pixel) && (!input.camera.perspective || depth > 0.1))
                .then_some(pixel)
        });
        let painter = ui.painter_at(input.rect);
        if let [Some(a), Some(b)] = points {
            painter.line_segment(
                [a, b],
                egui::Stroke::new(1.5, egui::Color32::from_rgb(112, 215, 242)),
            );
        }
        for (index, point) in points.into_iter().enumerate() {
            if let Some(point) = point {
                let color = egui::Color32::from_rgb(112, 215, 242);
                painter.circle(point, 6., crate::theme::PANEL, egui::Stroke::new(2., color));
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
                    label,
                    egui::FontId::proportional(11.),
                    color,
                );
            }
        }

        if self.whole_member {
            let numeric = self.whole_drag.as_ref().map_or_else(
                || NumericTransform {
                    pivot: mul(add(pose.points[0], pose.points[1]), 0.5).map(model::length),
                    ..Default::default()
                },
                |drag| drag.numeric.clone(),
            );
            let gesture = match self.gizmo.show_with_help(
                ui,
                input,
                &numeric,
                parameters,
                "Drag to move or rotate the whole member",
            ) {
                Ok(gesture) => gesture,
                Err(error) => {
                    self.gizmo = Interaction::default();
                    self.whole_drag = None;
                    return Err(error);
                }
            };
            if gesture.started {
                self.whole_drag = Some(WholeDrag { pose, numeric });
            }
            let mut next = None;
            if let Some(numeric) = gesture.changed
                && let Some(drag) = &mut self.whole_drag
            {
                next = Some(drag.pose.transformed(&numeric, parameters)?);
                drag.numeric = numeric;
            }
            if gesture.released {
                self.whole_drag = None;
            }
            return Ok(PlacementEdit {
                pose: next.filter(|p| *p != pose && p.valid()),
                owned: gesture.input_owned,
            });
        }

        let (pointer, pressed, released, down) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.events.iter().rev().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } => Some(*pos),
                    _ => None,
                }),
                input.pointer.primary_released(),
                input.pointer.primary_down(),
            )
        });
        if self.end_drag.is_none()
            && input.start_allowed
            && let Some(pointer) = pressed
            && let Some(end) = points
                .into_iter()
                .enumerate()
                .filter_map(|(end, p)| Some((end, p?.distance(pointer))))
                .filter(|(_, distance)| *distance <= 10.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(end, _)| end)
        {
            let normal = input.camera.basis()[2].map(f64::from);
            let origin = input
                .camera
                .ray(pointer, input.rect)
                .and_then(|ray| plane_point(ray, pose.points[end], normal));
            if let Some(pointer_origin) = origin {
                self.end_drag = Some(EndDrag {
                    end,
                    pose,
                    plane_normal: normal,
                    pointer_origin,
                    camera: input.camera,
                    rect: input.rect,
                });
            }
        }
        if self
            .end_drag
            .as_ref()
            .is_some_and(|drag| drag.camera != input.camera || drag.rect != input.rect)
        {
            self.end_drag = None;
            return Err("The view changed during the endpoint drag".into());
        }
        let owned = self.end_drag.is_some();
        let next = self.end_drag.as_ref().and_then(|drag| {
            let ray = input.camera.ray(pointer?, input.rect)?;
            let world = plane_point(ray, drag.pose.points[drag.end], drag.plane_normal)?;
            let displacement = sub(world, drag.pointer_origin);
            let target = add(drag.pose.points[drag.end], displacement);
            Some(drag.pose.moved_end(drag.end, target, self.direction_length))
        });
        if released || !down {
            self.end_drag = None;
        }
        Ok(PlacementEdit {
            pose: next.filter(|p| *p != pose && p.valid()),
            owned,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

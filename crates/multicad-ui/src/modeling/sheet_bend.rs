//! A signed rotation dial in the cross-section of a checked flange guide.
use crate::{
    camera::Camera,
    egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke},
    modeling::{
        PlacementViewport,
        gizmo::math::{Point, add, cross, dot, mul, plane_point, sub},
    },
};
use multicad_core::document::EntityId;
use multicad_precision::PortableMath as _;

const COLOR: Color32 = Color32::from_rgb(77, 205, 224);
const HANDLE_RADIUS: f32 = 5.;
const HIT_RADIUS: f32 = 11.;

#[derive(Clone, Copy)]
pub(super) struct ViewportBend {
    /// Selected bend reference before folding, in occurrence world space.
    pub span: [Point; 2],
    pub fold: Point,
    pub normal: Point,
    pub angle_degrees: f64,
    pub limit_degrees: f64,
    pub bend_start: Point,
    pub free_end: Point,
}

#[derive(Clone, Copy)]
pub(crate) struct BendReferencePlane {
    pub body: EntityId,
    pub feature: EntityId,
    pub target: EntityId,
    /// Basis normal of the flat sketch UV plane before any occurrence pose.
    pub source_normal: Point,
    /// Basis normal transformed into the active viewport occurrence.
    pub shown_normal: Point,
}

#[derive(Default)]
pub(super) struct BendInteraction {
    drag: Option<BendDrag>,
    last_bend: Option<ViewportBend>,
}

#[derive(Default)]
pub(super) struct BendGesture {
    pub angle: Option<f64>,
    pub owned: bool,
}

#[derive(Clone, Copy)]
struct Dial {
    center: Point,
    fold: Point,
    normal: Point,
    camera: Camera,
    rect: Rect,
}

impl Dial {
    fn new(bend: ViewportBend, camera: Camera, rect: Rect) -> Self {
        Self {
            center: mul(add(bend.span[0], bend.span[1]), 0.5),
            fold: bend.fold,
            normal: bend.normal,
            camera,
            rect,
        }
    }

    fn point(self, degrees: f64, radius: f64) -> Point {
        let (sine, cosine) = degrees.to_radians().portable_sin_cos();
        add(
            self.center,
            mul(add(mul(self.fold, cosine), mul(self.normal, sine)), radius),
        )
    }

    fn radius(self) -> f64 {
        let depth = self
            .camera
            .project(self.center.map(|v| v as f32), self.rect)[2];
        let perspective_scale = if self.camera.perspective {
            depth / (self.rect.height().max(1.) / self.camera.scale * 2.)
        } else {
            1.
        };
        f64::from(54. * perspective_scale / self.camera.scale)
    }

    fn pointer_angle(self, pointer: Pos2) -> Option<f64> {
        let axis = cross(self.fold, self.normal);
        let ray = self.camera.ray(pointer, self.rect)?;
        if dot(ray.direction(), axis).abs() < 0.08 {
            return None;
        }
        let relative = sub(plane_point(ray, self.center, axis)?, self.center);
        if dot(relative, relative) < (0.13 * self.radius()).powi(2) {
            return None;
        }
        Some(
            dot(relative, self.normal)
                .portable_atan2(dot(relative, self.fold))
                .to_degrees(),
        )
    }

    fn project(self, point: Point) -> Option<Pos2> {
        let [x, y, depth] = self.camera.project(point.map(|v| v as f32), self.rect);
        (x.is_finite() && y.is_finite() && (!self.camera.perspective || depth > 0.1))
            .then_some(egui::pos2(x, y))
    }
}

struct BendDrag {
    dial: Dial,
    limit_degrees: f64,
    previous_pointer_angle: f64,
    angle: f64,
    displayed_angle: f64,
}

impl BendDrag {
    fn advance(&mut self, pointer: Pos2) -> Option<f64> {
        let measured = self.dial.pointer_angle(pointer)?;
        // Unwrap successive pointer samples so reversing at the end of the
        // range cannot map +180° to -180° in a single frame.
        let delta = (measured - self.previous_pointer_angle + 180.).rem_euclid(360.) - 180.;
        self.previous_pointer_angle = measured;
        if delta == 0. {
            return None;
        }
        self.angle = (self.angle + delta).clamp(-self.limit_degrees, self.limit_degrees);
        let rounded = (self.angle * 10.).round() / 10.;
        // A flat sheet has no bend. Keep its nearest valid sample on the
        // crossed side while the dial travels smoothly through zero.
        let angle = if rounded == 0. {
            if self.angle < 0. { -0.1 } else { 0.1 }
        } else {
            rounded
        };
        (std::mem::replace(&mut self.displayed_angle, angle) != angle).then_some(angle)
    }
}

impl BendInteraction {
    pub fn active(&self) -> bool {
        self.drag.is_some()
    }

    pub fn show(
        &mut self,
        ui: &egui::Ui,
        input: &PlacementViewport<'_>,
        bend: Option<ViewportBend>,
    ) -> BendGesture {
        if let Some(bend) = bend {
            self.last_bend = Some(bend);
        }
        let Some(bend) = bend.or(self.drag.as_ref().and(self.last_bend)) else {
            return BendGesture::default();
        };
        if self
            .drag
            .as_ref()
            .is_some_and(|drag| drag.dial.camera != input.camera || drag.dial.rect != input.rect)
        {
            self.drag = None;
            return BendGesture {
                owned: true,
                ..Default::default()
            };
        }
        let (dial, shown_before) = self.drag.as_ref().map_or_else(
            || {
                (
                    Dial::new(bend, input.camera, input.rect),
                    bend.angle_degrees,
                )
            },
            |drag| (drag.dial, drag.displayed_angle),
        );
        let radius = dial.radius();
        let Some(knob) = dial.project(dial.point(shown_before, radius)) else {
            return BendGesture::default();
        };
        let (press, samples, released, down, hover) = ui.input(|input| {
            let press = input.events.iter().enumerate().rfind(|(_, event)| {
                matches!(
                    event,
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    }
                )
            });
            let samples = if self.drag.is_some() || press.is_some() {
                input
                    .events
                    .iter()
                    .skip(press.map_or(0, |(num, _)| num + 1))
                    .filter_map(|event| match event {
                        egui::Event::PointerMoved(pos)
                        | egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: false,
                            ..
                        } => Some(*pos),
                        _ => None,
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let press = press.and_then(|(_, event)| match event {
                egui::Event::PointerButton { pos, .. } => Some(*pos),
                _ => None,
            });
            (
                press,
                samples,
                input.pointer.primary_released(),
                input.pointer.primary_down(),
                input.pointer.hover_pos(),
            )
        });
        let mut owned = self.drag.is_some();
        let mut angle = None;
        if self.drag.is_none()
            && input.start_allowed
            && let Some(point) = press.filter(|point| point.distance(knob) <= HIT_RADIUS)
            && let Some(previous_pointer_angle) = dial.pointer_angle(point)
        {
            self.drag = Some(BendDrag {
                dial,
                limit_degrees: bend.limit_degrees,
                previous_pointer_angle,
                angle: bend.angle_degrees,
                displayed_angle: bend.angle_degrees,
            });
            owned = true;
        }
        if let Some(drag) = &mut self.drag {
            for sample in samples {
                if let Some(value) = drag.advance(sample) {
                    angle = Some(value);
                }
            }
        }
        let shown_angle = self
            .drag
            .as_ref()
            .map_or(shown_before, |drag| drag.displayed_angle);
        if released || !down {
            self.drag = None;
        }
        let hot = input.start_allowed && hover.is_some_and(|pos| pos.distance(knob) <= HIT_RADIUS);
        if owned || hot {
            let cursor = if owned {
                CursorIcon::Grabbing
            } else if dial.pointer_angle(knob).is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            };
            ui.ctx().set_cursor_icon(cursor);
        }
        let painter = crate::viewport::overlay_painter(ui, input.rect);
        paint_fold_reference(&painter, input.camera, input.rect, bend.span, bend.fold);
        if let Some(path) = (-36..=36)
            .map(|i| dial.project(dial.point(f64::from(i) * bend.limit_degrees / 36., radius)))
            .collect::<Option<Vec<_>>>()
        {
            painter.add(egui::Shape::line(path, Stroke::new(1.25, COLOR)));
        }
        if let Some(point) = dial.project(dial.point(shown_angle, radius)) {
            painter.circle_filled(point, HANDLE_RADIUS, COLOR);
            if owned || hot {
                let caption = if dial.pointer_angle(knob).is_some() {
                    format!("{shown_angle:.1}°")
                } else {
                    crate::localization::text("Orbit to drag the bend angle").to_owned()
                };
                marker(&painter, point + egui::vec2(0., 15.), &caption, COLOR);
            }
        }
        if let Some(start) = dial.project(bend.bend_start) {
            let shape = Rect::from_center_size(start, egui::vec2(8., 8.));
            painter.rect_filled(shape, 0., Color32::from_rgb(244, 200, 104));
            marker(
                &painter,
                start + egui::vec2(0., -12.),
                crate::localization::text("Bend start"),
                Color32::from_rgb(244, 200, 104),
            );
        }
        if let Some(end) = dial.project(bend.free_end) {
            let color = Color32::from_rgb(237, 241, 247);
            painter.circle_stroke(end, 4., Stroke::new(2., color));
            marker(
                &painter,
                end + egui::vec2(0., -12.),
                crate::localization::text("Free end"),
                color,
            );
        }
        BendGesture { angle, owned }
    }
}

pub(crate) fn paint_fold_reference(
    painter: &egui::Painter,
    camera: Camera,
    rect: Rect,
    span: [Point; 2],
    fold: Point,
) {
    let gold = Color32::from_rgb(244, 200, 104);
    if let Some(segment) = camera.segment(span[0], span[1], rect) {
        painter.line_segment(segment, Stroke::new(2., gold));
    }
    let center = mul(add(span[0], span[1]), 0.5);
    let at = |distance| camera.project(add(center, mul(fold, distance)).map(|v| v as f32), rect);
    let [x, y, depth] = at(0.);
    let [end_x, end_y, _] = at(1.);
    let origin = egui::pos2(x, y);
    let pixels = egui::pos2(end_x, end_y) - origin;
    if depth > 0.1 && pixels.is_finite() && pixels.length() > 0.08 {
        let start = origin + pixels.normalized() * 5.;
        let direction = pixels.normalized() * 23.;
        painter.arrow(start, direction, Stroke::new(2., gold));
        marker(
            painter,
            start + direction * 1.65,
            crate::localization::text("Folding side"),
            gold,
        );
    }
}

fn marker(painter: &egui::Painter, point: Pos2, text: &str, color: Color32) {
    let galley = painter.layout_no_wrap(text.into(), egui::FontId::proportional(11.), color);
    let bounds = egui::Align2::CENTER_CENTER.anchor_size(point, galley.size());
    painter.rect_filled(bounds.expand(2.), 3., Color32::from_black_alpha(185));
    painter.galley(bounds.min, galley, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flange_dial_crosses_flat_and_reverses_the_signed_angle() {
        let mut camera = Camera {
            target: [0.; 3],
            scale: 4.,
            ..Default::default()
        };
        camera.look_from([1., 0., 0.]);
        let dial = Dial {
            center: [0.; 3],
            fold: [0., 1., 0.],
            normal: [0., 0., 1.],
            camera,
            rect: Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 600.)),
        };
        let point = |angle| dial.project(dial.point(angle, dial.radius())).unwrap();
        let mut drag = BendDrag {
            dial,
            limit_degrees: 180.,
            previous_pointer_angle: dial.pointer_angle(point(60.)).unwrap(),
            angle: 60.,
            displayed_angle: 60.,
        };
        assert_eq!(drag.advance(point(20.)), Some(20.));
        assert!(drag.advance(point(0.)).unwrap().abs() <= 0.1);
        assert_eq!(drag.advance(point(-15.)), Some(-15.));
        assert_eq!(drag.advance(point(-40.)), Some(-40.));
        assert_eq!(drag.advance(point(0.)).unwrap().abs(), 0.1);
        assert_eq!(drag.advance(point(35.)), Some(35.));
        drag.limit_degrees = 90.;
        assert_eq!(drag.advance(point(115.)), Some(90.));
    }
}

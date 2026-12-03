//! Draft rectangle dimensions anchored to the placed sheet's local U and V sides.
use super::SheetPanel;
use crate::{
    camera::Camera,
    egui::{self, Pos2, Rect},
    modeling::{
        PlacementViewport,
        drag_snap::DragSnap,
        gizmo::math::{Point, add, axis_parameter, mul},
        primitive::corner_inputs::{CornerField, CornerInputs},
    },
};
use multicad_core::{commands::Session, model::SheetFrame};

const HANDLE_RADIUS: f32 = 8.;
const DRAG_THRESHOLD: f32 = 4.;
const LABELS: [&str; 2] = ["Length", "Width"];

#[derive(Default)]
pub(super) struct ViewportDimensions {
    press: Option<Press>,
    editor: Option<(usize, CornerInputs)>,
    last_frame: Option<(SheetFrame, [f64; 2])>,
}

impl ViewportDimensions {
    pub(super) fn active(&self) -> bool {
        self.dragging() || self.editor.is_some()
    }

    pub(super) fn dragging(&self) -> bool {
        self.press.is_some()
    }

    pub(super) fn focused(&self) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|(_, editor)| editor.focused())
    }
}

struct Press {
    axis: usize,
    value: f64,
    at: Pos2,
    anchor: Point,
    direction: Point,
    camera: Camera,
    rect: Rect,
    snap: DragSnap,
    start: Option<f64>,
    moved: bool,
}

impl Press {
    fn value_at(&self, pointer: Pos2, shift: bool) -> Option<f64> {
        let ray = self.camera.ray(pointer, self.rect)?;
        let delta = axis_parameter(ray, self.anchor, self.direction)? - self.start?;
        if delta.abs() < 1e-8 {
            return Some(self.value);
        }
        self.snap.with_free(shift).length(self.value + delta)
    }
}

struct Handle {
    point: Pos2,
    label: Rect,
    text: std::sync::Arc<egui::Galley>,
}

impl Handle {
    fn project(
        view: &PlacementViewport<'_>,
        painter: &egui::Painter,
        point: Point,
        center: Point,
        axis: usize,
        size: f64,
    ) -> Option<Self> {
        let project = |world: Point| {
            let p = view.camera.project(world.map(|v| v as f32), view.rect);
            (p.iter().all(|v| v.is_finite()) && (!view.camera.perspective || p[2] > 0.1))
                .then(|| egui::pos2(p[0], p[1]))
        };
        let point = project(point).filter(|p| view.rect.shrink(2.).contains(*p))?;
        let outward = project(center).map_or(egui::Vec2::ZERO, |center| point - center);
        let outward = if outward.length_sq() >= 4. {
            outward.normalized()
        } else if axis == 0 {
            egui::vec2(1., 0.)
        } else {
            egui::vec2(0., -1.)
        };
        let text = painter.layout_no_wrap(
            format!(
                "{} · {}",
                crate::localization::text(LABELS[axis]),
                crate::preferences::format_mm(size),
            ),
            egui::FontId::proportional(12.),
            egui::Color32::WHITE,
        );
        let half = (text.size() + egui::vec2(12., 6.)) * 0.5;
        let inset = view.rect.shrink2(half + egui::Vec2::splat(2.));
        if !inset.is_positive() {
            return None;
        }
        let distance = 10. + outward.abs().dot(half);
        let label = Rect::from_center_size(
            (point + outward * distance).clamp(inset.min, inset.max),
            half * 2.,
        );
        Some(Self { point, label, text })
    }

    fn hit(&self, p: Pos2) -> Option<f32> {
        let distance = self.point.distance(p);
        (self.label.contains(p) || distance <= HANDLE_RADIUS).then_some(distance)
    }

    fn paint(self, painter: &egui::Painter, emphasized: bool) {
        let line = if emphasized {
            egui::Color32::WHITE
        } else {
            egui::Color32::from_rgb(94, 187, 235)
        };
        painter.line_segment(
            [self.point, self.label.center()],
            egui::Stroke::new(1., line),
        );
        painter.circle_filled(self.point, if emphasized { 4. } else { 3. }, line);
        painter.rect_filled(
            self.label,
            4.,
            egui::Color32::from_rgba_unmultiplied(28, 38, 51, 238),
        );
        painter.galley(
            self.label.center() - self.text.size() / 2.,
            self.text,
            egui::Color32::WHITE,
        );
    }
}

impl SheetPanel {
    pub(super) fn show_viewport_dimensions(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        view: &PlacementViewport<'_>,
        resolved: Option<(SheetFrame, [f64; 2])>,
    ) -> (bool, bool) {
        let state = &mut self.viewport_dimensions;
        if let Some(resolved) = resolved {
            state.last_frame = Some(resolved);
        }
        let Some((frame, size)) = state.last_frame else {
            return (false, false);
        };
        // The pointer is interpreted in the view captured at press time. If
        // navigation or layout moves that view, keep the last staged size.
        let interrupted = state
            .press
            .as_ref()
            .is_some_and(|press| press.camera != view.camera || press.rect != view.rect);
        if interrupted {
            state.press = None;
        }
        let axes = [frame.u, frame.v];
        let center = add(
            frame.origin,
            add(mul(frame.u, size[0] / 2.), mul(frame.v, size[1] / 2.)),
        );
        let anchors =
            std::array::from_fn::<_, 2, _>(|axis| add(center, mul(axes[axis], size[axis] / 2.)));
        let painter = ui.painter_at(view.rect);
        let handles = std::array::from_fn::<_, 2, _>(|axis| {
            Handle::project(view, &painter, anchors[axis], center, axis, size[axis])
        });
        let (pointer, press, release, down, shift, crossed) = ui.input(|input| {
            let pointer = input.pointer.interact_pos();
            let mut start = state.press.as_ref().map(|pressed| pressed.at);
            let mut press = None;
            let mut release = None;
            let mut crossed = false;
            let beyond = |start: Option<Pos2>, point: Pos2| {
                start
                    .is_some_and(|start| start.distance_sq(point) > DRAG_THRESHOLD * DRAG_THRESHOLD)
            };
            for event in &input.events {
                match *event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        ..
                    } if start.is_none() => {
                        start = Some(pos);
                        press = Some(pos);
                    }
                    egui::Event::PointerMoved(pos) => crossed |= beyond(start, pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } if start.is_some() => {
                        release = Some(pos);
                        break;
                    }
                    _ => {}
                }
            }
            crossed |= release
                .or(pointer)
                .is_some_and(|point| beyond(start, point));
            (
                pointer,
                press,
                release,
                input.pointer.primary_down(),
                input.modifiers.shift,
                crossed,
            )
        });
        let over_editor = pointer.is_some_and(|point| {
            state
                .editor
                .as_ref()
                .is_some_and(|(_, editor)| editor.contains_pointer(point))
        });
        let hovered = press
            .or(pointer)
            .filter(|_| resolved.is_some() && view.start_allowed && !over_editor)
            .and_then(|point| {
                handles
                    .iter()
                    .enumerate()
                    .filter_map(|(axis, handle)| Some((axis, handle.as_ref()?.hit(point)?)))
                    .min_by(|(_, a), (_, b)| a.total_cmp(b))
                    .map(|(axis, _)| axis)
            });
        if !interrupted
            && state.press.is_none()
            && let (Some(axis), Some(at)) = (hovered, press)
        {
            let anchor = anchors[axis];
            let direction = axes[axis];
            state.press = Some(Press {
                axis,
                value: size[axis],
                at,
                anchor,
                direction,
                camera: view.camera,
                rect: view.rect,
                snap: DragSnap::new(view.snap.grid_mm, false),
                start: view
                    .camera
                    .ray(at, view.rect)
                    .and_then(|ray| axis_parameter(ray, anchor, direction)),
                moved: false,
            });
        }

        let mut changed = false;
        let mut opened_editor = false;
        let owns_pointer = interrupted || state.press.is_some() || over_editor;
        if let Some(press) = &mut state.press {
            press.moved |= crossed;
            if resolved.is_some()
                && press.moved
                && let Some(point) = release.or(pointer)
            {
                let axis = press.axis;
                if let Some(value) = press.value_at(point, shift)
                    && (value - size[axis]).abs() > 1e-8
                {
                    let field = if axis == 0 {
                        &mut self.length
                    } else {
                        &mut self.width
                    };
                    field.set_exact_literal(value, "mm");
                    changed = true;
                }
            }
            if release.is_some() || !down {
                if !press.moved && release.is_some() {
                    let mut editor = CornerInputs::default();
                    editor.open(press.axis);
                    state.editor = Some((press.axis, editor));
                    opened_editor = true;
                    ui.ctx().request_repaint();
                }
                state.press = None;
            }
        }
        let active = state
            .press
            .as_ref()
            .map(|press| press.axis)
            .or_else(|| state.editor.as_ref().map(|(axis, _)| *axis));
        if let Some(axis) = hovered {
            ui.ctx().set_cursor_icon(if state.press.is_some() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
            if let Some(handle) = &handles[axis] {
                ui.interact(
                    handle.label,
                    ui.id().with(("sheet-dimension-tip", axis)),
                    egui::Sense::hover(),
                )
                .on_hover_text(crate::localization::text(
                    "Click to enter a dimension, or drag to resize",
                ));
            }
        }
        for (axis, handle) in handles.into_iter().enumerate() {
            if let Some(handle) = handle {
                handle.paint(&painter, active.or(hovered) == Some(axis));
            }
        }

        // The click releasing the viewport handle is outside the text field.
        // Let it finish before the shared editor requests keyboard focus.
        if !opened_editor && let Some((axis, editor)) = &mut state.editor {
            let field = if *axis == 0 {
                &mut self.length
            } else {
                &mut self.width
            };
            let edit = editor.show(
                ui,
                self.body,
                view.rect,
                view.camera,
                anchors,
                session,
                &mut [CornerField {
                    label: LABELS[*axis],
                    value: field,
                }],
                &[],
                true,
            );
            changed |= edit.changed;
            if edit.confirm || !editor.active() {
                state.editor = None;
            }
        }
        if changed {
            self.edited();
            ui.ctx().request_repaint();
        }
        (changed, owns_pointer)
    }
}

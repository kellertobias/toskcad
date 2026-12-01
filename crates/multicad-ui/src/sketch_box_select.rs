//! Box selection in the sketch Select tool (CAD-455). With no tool active, a
//! primary drag on the canvas draws a selection rectangle. Dragged to the
//! right it selects the curves lying completely inside (window); dragged to
//! the left it selects every curve it touches (crossing). Shift adds to the
//! current selection instead of replacing it.
use super::*;

const WINDOW_COLOR: Color32 = Color32::from_rgb(110, 170, 255);
const CROSSING_COLOR: Color32 = Color32::from_rgb(120, 220, 150);

#[derive(Default)]
pub(super) struct BoxSelect {
    /// Screen point where the drag started.
    origin: Option<Pos2>,
}

/// Whether the segment `a`–`b` touches `rect` (Liang–Barsky clipping).
fn segment_touches(rect: Rect, a: Pos2, b: Pos2) -> bool {
    if rect.contains(a) || rect.contains(b) {
        return true;
    }
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-d.x, a.x - rect.min.x),
        (d.x, rect.max.x - a.x),
        (-d.y, a.y - rect.min.y),
        (d.y, rect.max.y - a.y),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Curves selected by a box from `from` to `to` on screen.
pub(super) fn boxed_curves(
    from: Pos2,
    to: Pos2,
    geometry: &[Geometry],
    screen: impl Fn([f64; 2]) -> Pos2,
) -> Vec<EntityId> {
    let rect = Rect::from_two_pos(from, to);
    let crossing = to.x < from.x;
    geometry
        .iter()
        .filter(|g| {
            let segments: Vec<[Pos2; 2]> = g
                .segments()
                .into_iter()
                .map(|[a, b]| [screen(a), screen(b)])
                .collect();
            !segments.is_empty()
                && if crossing {
                    segments.iter().any(|[a, b]| segment_touches(rect, *a, *b))
                } else {
                    segments
                        .iter()
                        .all(|[a, b]| rect.contains(*a) && rect.contains(*b))
                }
        })
        .map(Geometry::id)
        .collect()
}

impl SketchEditor {
    /// The plain Select state: a sketch open for editing with no draw tool,
    /// edit operation or other interaction active.
    pub(super) fn box_select_available(&self) -> bool {
        self.editing
            && self.tool.is_none()
            && self.operations.tool().is_none()
            && !self.external.active()
            && !self.moving
            && !self.has_pending_edits()
    }
    /// Drive the selection rectangle. Returns whether a drag owned the canvas.
    pub(super) fn box_select_canvas(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        session: &Session,
        rect: Rect,
        painter: &egui::Painter,
    ) -> bool {
        if !self.box_select_available() {
            self.box_select.origin = None;
            return false;
        }
        if response.drag_started_by(egui::PointerButton::Primary) {
            self.box_select.origin = ui.input(|i| i.pointer.press_origin());
        }
        let Some(origin) = self.box_select.origin else {
            return false;
        };
        let Some(pointer) = ui.input(|i| i.pointer.latest_pos()) else {
            return true;
        };
        let crossing = pointer.x < origin.x;
        let color = if crossing {
            CROSSING_COLOR
        } else {
            WINDOW_COLOR
        };
        let shown = Rect::from_two_pos(origin, pointer);
        painter.rect_filled(shown, 0, color.gamma_multiply(0.12));
        if crossing {
            let corners = [
                shown.left_top(),
                shown.right_top(),
                shown.right_bottom(),
                shown.left_bottom(),
                shown.left_top(),
            ];
            for pair in corners.windows(2) {
                painter.extend(egui::Shape::dashed_line(
                    pair,
                    Stroke::new(1.2, color),
                    5.0,
                    4.0,
                ));
            }
        } else {
            painter.rect_stroke(shown, 0, Stroke::new(1.2, color), egui::StrokeKind::Inside);
        }
        if !response.drag_stopped() {
            ui.ctx().request_repaint();
            return true;
        }
        self.box_select.origin = None;
        // The release event carries the modifiers held at that moment, like
        // a click (selection_input::click_modifiers).
        let modifiers = ui.input(|i| {
            i.events
                .iter()
                .rev()
                .find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers,
                        ..
                    } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or(i.modifiers)
        });
        let extend = modifiers.shift || modifiers.command;
        let Some(id) = self.selected else {
            return true;
        };
        let Some(presentation) = self.sketch_evaluation.current(id).cloned() else {
            self.message = "Wait for the current sketch solution, then select again".into();
            return true;
        };
        let Ok((_, frame, _)) = self.read_sketch(session.document(), id, session.revision()) else {
            return true;
        };
        let camera = self.camera;
        let curves = boxed_curves(origin, pointer, &presentation.geometry, |p| {
            let s = camera.project(frame.point(p).map(|v| v as f32), rect);
            Pos2::new(s[0], s[1])
        });
        self.reset_profile_clicks();
        self.profiles.clear();
        self.constraints.select_many(curves.iter().copied(), extend);
        let last = self.constraints.selection().last().copied();
        self.element = last.filter(|e| presentation.geometry.iter().any(|g| g.id() == *e));
        self.select_element_of_curve(session.document(), id, self.element);
        self.message = crate::localization::localized_format!(
            "{} selected sketch entities · {} · Shift adds",
            "{} ausgewählte Skizzenelemente · {} · Shift fügt hinzu",
            self.constraints.selection().len(),
            if crossing {
                "crossing selection"
            } else {
                "window selection"
            }
        );
        true
    }
}

//! Canvas bridge for transient sketch placement aids (CAD-136). It resolves the
//! pointer against current solved geometry and paints crosses, the reference
//! midpoint marker, dotted assistive lines and the target label. Nothing here
//! changes the document; placement commits keep using the shared draw API.
use super::*;
use crate::viewport::{GUIDE_COLOR, REFERENCE_COLOR, paint_reference_guides};
use snap::{Axis, Marker, Query, SnapGeometry, TargetKind};

/// Vertex and corner snaps use a stronger color than other targets.
const VERTEX_COLOR: Color32 = Color32::from_rgb(255, 220, 90);

/// The pointer shape while a target is shown: a precise crosshair at points
/// (vertices, centers, midpoints, constructed points), a cell cursor on an
/// edge, and the ordinary cursor in empty space and along plain alignment.
pub(super) fn snap_cursor(kind: TargetKind) -> Option<egui::CursorIcon> {
    match kind.marker() {
        Marker::Vertex | Marker::Center | Marker::Midpoint | Marker::Construction => {
            Some(egui::CursorIcon::Crosshair)
        }
        Marker::Edge => Some(egui::CursorIcon::Cell),
        Marker::Alignment => None,
    }
}

fn to_screen(camera: Camera, frame: Surface, rect: Rect) -> impl Fn([f64; 2]) -> Option<[f32; 2]> {
    move |p| {
        let s = camera.project(frame.point(p).map(|v| v as f32), rect);
        (s[0].is_finite() && s[1].is_finite()).then_some([s[0], s[1]])
    }
}

impl SketchEditor {
    /// Starts a canvas frame. References live only while a draw tool is
    /// active in an editing sketch; leaving that state clears them.
    pub(super) fn begin_snap_frame(&mut self) {
        self.snap_assist.begin_frame();
        if !self.editing || self.tool.is_none() {
            self.snap_assist.clear();
        }
    }
    /// Start of the line segment being drawn (Line, or the current Polyline
    /// segment); perpendicular and tangent targets are relative to it.
    fn line_start(&self) -> Option<[f64; 2]> {
        matches!(self.tool, Some(DrawTool::Line | DrawTool::Polyline))
            .then_some(self.first)
            .flatten()
    }
    /// Explicitly removes all acquired references and pending dwell.
    pub fn clear_snap_references(&mut self) {
        self.snap_assist.clear();
    }
    /// Resolves the displayed and committed placement for one pointer sample.
    /// Geometry targets win over the grid; the grid applies only otherwise.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn snap_pointer(
        &mut self,
        ui: &egui::Ui,
        session: &Session,
        sketch: EntityId,
        frame: Frame,
        rect: Rect,
        pointer: Pos2,
        raw: [f64; 2],
    ) -> ([f64; 2], Option<EntityId>) {
        let grid = self.snap.then_some(self.spacing);
        self.snap_assist.bind(sketch);
        self.support_snap = None;
        if !self.geometry_snap {
            self.snap_assist.pointer_left();
            return snap::placement(None, raw, grid);
        }
        let support_edges = self.support_edges(session, sketch);
        let start = self.line_start();
        let free =
            ui.input(|input| crate::selection_input::primary_click_modifiers(input, rect).shift);
        let mut geometry = self
            .read_solved_source(session.document(), sketch, session.revision())
            .map(|(source, _, _)| SnapGeometry::from_sketch(&source.sketch))
            .unwrap_or_default()
            .with_support(self.support_corners(session, sketch));
        if let Some(start) = start.filter(|_| !free) {
            geometry = geometry.with_face_departure(start, &support_edges);
        }
        let geometry = geometry.with_support_edges(support_edges);
        self.snap_assist.revalidate(&geometry);
        let project = to_screen(
            self.camera,
            self.surface(session, sketch, frame).unwrap_or(frame.into()),
            rect,
        );
        let query = Query {
            pointer_mm: raw,
            pointer_px: [pointer.x, pointer.y],
            to_screen: &project,
            from: start,
        };
        let now = ui.input(|i| i.time);
        let outcome = self.snap_assist.update(&geometry, &query, now);
        if let Some(wait) = outcome.repaint_after {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait.max(0.)));
        }
        match outcome.event {
            Some(snap::DwellEvent::Acquired(_)) => {
                self.message = crate::localization::localized_format!(
                    "Reference acquired ({} held) · follow its X, Y or edge-extension guides · dwell again to release",
                    "Referenz erfasst ({} gehalten) · X-, Y- oder Kantenverlängerung folgen · Zum Lösen erneut kurz stillhalten",
                    self.snap_assist.references().len()
                );
            }
            Some(snap::DwellEvent::Released(_)) => {
                self.message = "Reference released".into();
            }
            None => {}
        }
        self.support_snap = outcome.target.as_ref().and_then(|t| match t.key {
            snap::TargetKey::Support(key) | snap::TargetKey::SupportCenter(key) => Some(key),
            _ => None,
        });
        if let Some(icon) = outcome.target.as_ref().and_then(|t| snap_cursor(t.kind)) {
            ui.ctx().set_cursor_icon(icon);
        }
        snap::placement(outcome.target.as_ref(), raw, grid)
    }
    /// Paints references, the reference midpoint and the current target. Aids
    /// are projected from sketch coordinates every frame, so they stay
    /// anchored through pan and zoom.
    pub(super) fn paint_snap_aids(&self, painter: &egui::Painter, session: &Session, rect: Rect) {
        if !self.editing
            || self.tool.is_none()
            || self.snap_assist.references().is_empty() && self.snap_assist.shown().is_none()
        {
            return;
        }
        let Some(id) = self.selected else { return };
        let Ok((_, frame, _)) = self.read_sketch(session.document(), id, session.revision()) else {
            return;
        };
        let project = to_screen(
            self.camera,
            self.surface(session, id, frame).unwrap_or(frame.into()),
            rect,
        );
        let screen = |p: [f64; 2]| project(p).map(|s| Pos2::new(s[0], s[1]));
        let references = self.snap_assist.references();
        paint_reference_guides(painter, rect, references, screen);
        if let [a, b] = references
            && let Some(m) = screen([
                (a.position[0] + b.position[0]) / 2.,
                (a.position[1] + b.position[1]) / 2.,
            ])
        {
            let d = 4.;
            painter.add(egui::Shape::closed_line(
                vec![
                    m + Vec2::new(0., -d),
                    m + Vec2::new(d, 0.),
                    m + Vec2::new(0., d),
                    m + Vec2::new(-d, 0.),
                ],
                Stroke::new(1., REFERENCE_COLOR),
            ));
        }
        let Some(target) = self.snap_assist.shown() else {
            return;
        };
        let Some(at) = screen(target.position) else {
            return;
        };
        for guide in &target.guides {
            let Some(from) = screen(guide.from) else {
                continue;
            };
            let direction = at - from;
            let extension = if direction.length() > 1e-3 {
                direction.normalized() * 24.
            } else {
                Vec2::ZERO
            };
            painter.extend(egui::Shape::dotted_line(
                &[from, at + extension],
                GUIDE_COLOR,
                5.,
                1.,
            ));
        }
        // Incoming perpendiculars are marked at the target. For a line
        // leaving a face edge, the right-angle mark belongs at its start.
        if let (
            TargetKind::Perpendicular | TargetKind::Tangent | TargetKind::FaceDeparture,
            Some(start),
        ) = (target.kind, self.line_start().and_then(screen))
        {
            let (corner, along) = if target.kind == TargetKind::FaceDeparture {
                (start, at - start)
            } else {
                (at, start - at)
            };
            if along.length() > 1e-3 {
                let u = along.normalized();
                let v = u.rot90();
                let stroke = Stroke::new(1.5, GUIDE_COLOR);
                if target.kind == TargetKind::Tangent {
                    painter.circle_stroke(at, 4., stroke);
                } else {
                    let d = 7.;
                    painter.line_segment([corner + v * d, corner + v * d + u * d], stroke);
                    painter.line_segment([corner + u * d, corner + v * d + u * d], stroke);
                }
            }
        }
        let marker = target.kind.marker();
        let color = if marker == Marker::Vertex {
            VERTEX_COLOR
        } else {
            GUIDE_COLOR
        };
        let stroke = Stroke::new(2., color);
        match marker {
            Marker::Vertex => {
                let square = Rect::from_center_size(at, Vec2::splat(10.));
                painter.rect_filled(square, 0., color.gamma_multiply(0.35));
                painter.rect_stroke(square, 0., stroke, egui::StrokeKind::Middle);
            }
            Marker::Center => {
                painter.circle_stroke(at, 5.5, stroke);
                painter.circle_filled(at, 1.8, color);
            }
            Marker::Midpoint => {
                let d = 6.;
                painter.add(egui::Shape::closed_line(
                    vec![
                        at + Vec2::new(0., -d),
                        at + Vec2::new(d, d * 0.7),
                        at + Vec2::new(-d, d * 0.7),
                    ],
                    stroke,
                ));
            }
            Marker::Construction => {
                let d = 4.5;
                painter.line_segment([at - Vec2::splat(d), at + Vec2::splat(d)], stroke);
                painter.line_segment([at + Vec2::new(-d, d), at + Vec2::new(d, -d)], stroke);
            }
            Marker::Edge => {
                painter.circle_stroke(at, 4., Stroke::new(1.5, color));
                painter.circle_filled(at, 1.5, color);
            }
            Marker::Alignment => {}
        }
        let label = match target.kind {
            TargetKind::Guide(Axis::Horizontal) => "Horizontal",
            TargetKind::Guide(Axis::Vertical) => "Vertical",
            TargetKind::Guide(Axis::Edge(_)) => "Extension",
            TargetKind::FaceDeparture => {
                let text = crate::localization::localized_format!(
                    "90° · Shift for free angle",
                    "90° · Umschalt für freien Winkel"
                );
                painter.text(
                    self.line_start().and_then(screen).unwrap_or(at) + Vec2::new(12., -12.),
                    Align2::LEFT_BOTTOM,
                    text,
                    FontId::proportional(11.),
                    color,
                );
                return;
            }
            kind => kind.label(),
        };
        painter.text(
            at + Vec2::new(10., -10.),
            Align2::LEFT_BOTTOM,
            label,
            FontId::proportional(11.),
            color,
        );
    }
}

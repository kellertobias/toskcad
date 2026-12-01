//! Quick trim (CAD-456). While the Trim tool is open on a sketch without
//! splines, the canvas trims directly: hovering a line, arc or circle shows in
//! red the span between its nearest crossings with the other curves, a click
//! removes that span, and a primary drag works like an eraser, removing every
//! span the stroke touches. A curve that nothing crosses is removed whole.
//! Each removal is one ordinary undoable commit, so Undo restores it.
//!
//! Sketches with splines keep the explicit Trim form, because spline
//! intersections need the exact background worker.
use super::*;
use crate::{icons::Icon, sketch_operations::OperationTool};
use multicad_core::{
    constraint_sketch::CurveKind,
    sketch_trim::{
        Action, DerivedGeometry, GeometryStamp, TrimCurve, TrimErrorKind, TrimPolicy, TrimRequest,
    },
};
use std::collections::BTreeSet;

/// Screen distance between eraser samples along a stroke.
const STROKE_STEP_PX: f32 = 3.;
const REMOVE_COLOR: Color32 = Color32::from_rgb(255, 92, 92);

/// What a pick at one point would remove.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Removal {
    /// The span between two crossings, as sampled sketch points.
    Span(Vec<[f64; 2]>),
    /// Nothing crosses the curve; all of it goes.
    Whole,
}

#[derive(Default)]
pub(super) struct QuickTrim {
    /// Pointer positions of the current stroke not yet tested for curves.
    stroke: Vec<Pos2>,
    /// The stroke's primary button is still down.
    dragging: bool,
    /// Curves at this revision whose pick could not be trimmed, so a stroke
    /// does not retry them every sample.
    refused: Option<(u64, BTreeSet<EntityId>)>,
    /// Hover preview cache: revision, curve, sketch pick and its removal.
    pub(super) hover: Option<(u64, EntityId, [f64; 2], Option<Removal>)>,
}

/// The closest point on a solved curve to `p`.
fn project_on(geometry: &Geometry, p: [f64; 2]) -> Option<[f64; 2]> {
    match geometry {
        Geometry::Line { a, b, .. } => {
            let d = [b[0] - a[0], b[1] - a[1]];
            let len2 = d[0] * d[0] + d[1] * d[1];
            if len2 <= 0. {
                return None;
            }
            let t = (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / len2).clamp(0., 1.);
            Some([a[0] + d[0] * t, a[1] + d[1] * t])
        }
        Geometry::Arc { center, a, .. } => {
            let r = (a[0] - center[0]).portable_hypot(a[1] - center[1]);
            on_circle(*center, r, p)
        }
        Geometry::Circle {
            center, radius_mm, ..
        } => on_circle(*center, *radius_mm, p),
        _ => None,
    }
}
fn on_circle(center: [f64; 2], r: f64, p: [f64; 2]) -> Option<[f64; 2]> {
    let d = [p[0] - center[0], p[1] - center[1]];
    let len = d[0].portable_hypot(d[1]);
    (len > 0. && r > 0.).then(|| [center[0] + d[0] / len * r, center[1] + d[1] / len * r])
}
/// Sketch points along the removed part of a trim action.
fn removed_points(action: &Action) -> Option<Vec<[f64; 2]>> {
    match action {
        Action::Trim { removed_mm } => Some(removed_mm.to_vec()),
        Action::TrimArc {
            removed_mm,
            center_mm,
            radius_mm,
            clockwise,
            removed_sweep_rad,
        } => {
            let start =
                (removed_mm[0][1] - center_mm[1]).portable_atan2(removed_mm[0][0] - center_mm[0]);
            let sweep = if *clockwise {
                -removed_sweep_rad.abs()
            } else {
                removed_sweep_rad.abs()
            };
            let steps = ((sweep.abs() / 0.05).ceil() as usize).clamp(2, 256);
            Some(
                (0..=steps)
                    .map(|i| {
                        let angle = start + sweep * i as f64 / steps as f64;
                        [
                            center_mm[0] + radius_mm * angle.portable_cos(),
                            center_mm[1] + radius_mm * angle.portable_sin(),
                        ]
                    })
                    .collect(),
            )
        }
        _ => None,
    }
}

impl SketchEditor {
    /// Quick trim runs while Trim is open on a sketch whose curves are all
    /// lines, arcs or circles.
    /// Quick trim is open and the current solution is ready for a pick.
    #[cfg(test)]
    pub(crate) fn quick_trim_ready(&self, session: &Session) -> bool {
        self.quick_trim_active(session)
            && self.selected.is_some_and(|id| {
                self.sketch_evaluation
                    .current(id)
                    .is_some_and(|p| p.stamp.revision == session.revision())
            })
    }
    pub(crate) fn quick_trim_active(&self, session: &Session) -> bool {
        self.editing
            && self.tool.is_none()
            && self.operations.tool() == Some(OperationTool::Trim)
            && !self.has_pending_edits()
            && self.selected.is_some_and(|id| {
                self.read_source(session.document(), id, session.revision())
                    .is_ok_and(|(source, _, _)| {
                        !source
                            .sketch
                            .curves
                            .iter()
                            .any(|c| matches!(c.kind, CurveKind::BSpline { .. }))
                    })
            })
    }
    /// What picking `curve` near `point` would remove, from the current solved
    /// presentation. `Err` explains a pick that cannot be trimmed.
    pub(super) fn quick_trim_removal(
        &self,
        session: &Session,
        curve: EntityId,
        point: [f64; 2],
    ) -> Result<(TrimRequest, Removal), String> {
        let id = self.selected.ok_or("Open a sketch first")?;
        let presentation = self
            .sketch_evaluation
            .current(id)
            .filter(|p| p.stamp.revision == session.revision())
            .ok_or("Wait for the current sketch solution")?;
        let evaluated = &presentation.evaluated;
        let canonical = evaluated.canonical();
        let geometry = presentation
            .geometry
            .iter()
            .find(|g| g.id() == curve)
            .ok_or("The picked curve has no solved geometry")?;
        let pick = project_on(geometry, point).ok_or("Only lines, arcs and circles trim here")?;
        let boundaries = canonical
            .sketch
            .curves
            .iter()
            .filter(|c| c.id != curve && !matches!(c.kind, CurveKind::BSpline { .. }))
            .map(|c| c.id)
            .collect();
        let request = TrimRequest::TrimCurve(TrimCurve {
            target: curve,
            pick_mm: pick,
            boundaries,
        });
        let stamp = GeometryStamp {
            document: evaluated.stamp.document,
            sketch: evaluated.sketch,
            revision: evaluated.stamp.revision,
            document_hash: evaluated.stamp.source_hash,
        };
        let canonical_hash =
            multicad_core::sketch_trim::canonical_hash(canonical).map_err(|e| e.to_string())?;
        match multicad_core::sketch_trim::draft(
            canonical,
            stamp,
            DerivedGeometry {
                stamp,
                canonical_hash,
                solved: evaluated.solved(),
            },
            &request,
            TrimPolicy::default(),
        ) {
            Ok(draft) => {
                let points =
                    removed_points(&draft.report.action).ok_or("This pick does not trim")?;
                Ok((request, Removal::Span(points)))
            }
            Err(error) if error.kind == TrimErrorKind::NoIntersection => {
                Ok((request, Removal::Whole))
            }
            Err(error) => Err(error.to_string()),
        }
    }
    /// Remove what a pick of `curve` at `point` selects, in one commit.
    pub(super) fn quick_trim(
        &mut self,
        session: &mut Session,
        curve: EntityId,
        point: [f64; 2],
    ) -> Result<(), String> {
        let id = self.selected.ok_or("Open a sketch first")?;
        let (request, removal) = self.quick_trim_removal(session, curve, point)?;
        let name = self
            .read_source(session.document(), id, session.revision())
            .ok()
            .and_then(|(source, _, _)| {
                source
                    .sketch
                    .curves
                    .iter()
                    .find(|c| c.id == curve)
                    .map(|c| match c.kind {
                        CurveKind::Line { .. } => "line",
                        CurveKind::Arc { .. } => "arc",
                        CurveKind::Circle { .. } => "circle",
                        CurveKind::BSpline { .. } => "spline",
                    })
            })
            .unwrap_or("curve");
        match removal {
            Removal::Whole => {
                self.element = Some(curve);
                self.shape = None;
                self.delete(session, Channel::Ui)?;
                self.message = crate::localization::localized_format!(
                    "Removed the {name} · nothing crosses it · Undo restores it",
                    "{name} entfernt · Keine kreuzende Geometrie · „Rückgängig“ stellt das Element wieder her"
                );
            }
            Removal::Span(_) => {
                let edit = multicad_solver::prepare_trim(
                    session,
                    session.revision(),
                    Actor::local(Channel::Ui),
                    id,
                    self.evaluated.as_ref(),
                    &request,
                    TrimPolicy::default(),
                )
                .map_err(|e| e.to_string())?;
                let preview = edit
                    .edit
                    .preview
                    .ok_or("Trimming this span did not produce a valid sketch")?;
                session.commit(preview).map_err(|e| e.to_string())?;
                self.message = crate::localization::localized_format!(
                    "Trimmed the {name} · Undo restores it",
                    "{name} getrimmt · „Rückgängig“ stellt die Geometrie wieder her"
                );
            }
        }
        self.element = None;
        self.shape = None;
        self.constraints.clear_geometry_selection();
        self.profiles.clear();
        self.cancel_profile_clicks();
        self.quick_trim.hover = None;
        Ok(())
    }
    /// Canvas input and feedback for quick trim. Returns whether it owned the
    /// canvas this frame.
    pub(super) fn quick_trim_canvas(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        session: &mut Session,
        rect: Rect,
        painter: &egui::Painter,
    ) -> bool {
        if !self.quick_trim_active(session) {
            self.quick_trim.stroke.clear();
            self.quick_trim.dragging = false;
            self.quick_trim.hover = None;
            return false;
        }
        let Some(id) = self.selected else {
            return false;
        };
        let Ok((_, frame, _)) = self.read_sketch(session.document(), id, session.revision()) else {
            return false;
        };
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        // Stroke input: a press starts it, a drag extends it, release ends it.
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.quick_trim.stroke = vec![origin];
            self.quick_trim.dragging = true;
        }
        if self.quick_trim.dragging
            && response.dragged_by(egui::PointerButton::Primary)
            && let Some(p) = response.interact_pointer_pos()
        {
            self.quick_trim.stroke.push(p);
        }
        if response.drag_stopped() {
            self.quick_trim.dragging = false;
        }
        if response.clicked()
            && let Some(p) = response.interact_pointer_pos()
        {
            self.quick_trim.stroke = vec![p];
        }
        let revision = session.revision();
        if self
            .quick_trim
            .refused
            .as_ref()
            .is_none_or(|(r, _)| *r != revision)
        {
            self.quick_trim.refused = Some((revision, BTreeSet::new()));
        }
        self.quick_trim_stroke(session, rect, frame);
        if !self.quick_trim.stroke.is_empty() || self.quick_trim.dragging {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        // Hover preview: the span a click would remove, in red.
        if let Some(pointer) = pointer.filter(|p| rect.contains(*p)) {
            self.quick_trim_hover(session, rect, frame, pointer, painter);
            ui.ctx().set_cursor_icon(egui::CursorIcon::Default);
            let badge = pointer + Vec2::new(18., 18.);
            let overlay = ui.new_child(egui::UiBuilder::new().layer_id(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("quick-trim-cursor"),
            )));
            overlay
                .painter()
                .circle_filled(badge, 11., Color32::from_black_alpha(190));
            crate::icons::paint_sized(&overlay, Icon::Trim, badge, REMOVE_COLOR, 16.);
        }
        true
    }
    fn quick_trim_hover(
        &mut self,
        session: &Session,
        rect: Rect,
        frame: Frame,
        pointer: Pos2,
        painter: &egui::Painter,
    ) {
        let Some(id) = self.selected else { return };
        let Some(presentation) = self
            .sketch_evaluation
            .current(id)
            .filter(|p| p.stamp.revision == session.revision())
            .cloned()
        else {
            return;
        };
        let Some(crate::sketch_selection::Hit::Curve(curve)) =
            crate::sketch_selection::pick_geometry(
                pointer,
                self.camera,
                rect,
                frame,
                &[],
                &presentation.geometry,
            )
        else {
            self.quick_trim.hover = None;
            return;
        };
        let Some(point) = self.camera.on_plane(pointer, rect, frame) else {
            return;
        };
        let revision = session.revision();
        let cached = self
            .quick_trim
            .hover
            .as_ref()
            .filter(|(r, c, p, _)| *r == revision && *c == curve && *p == point)
            .map(|(_, _, _, removal)| removal.clone());
        let removal = cached.unwrap_or_else(|| {
            let removal = self
                .quick_trim_removal(session, curve, point)
                .ok()
                .map(|(_, removal)| removal);
            self.quick_trim.hover = Some((revision, curve, point, removal.clone()));
            removal
        });
        let stroke = Stroke::new(3., REMOVE_COLOR);
        let to_screen = |p: [f64; 2]| {
            let s = self.camera.project(frame.point(p).map(|v| v as f32), rect);
            Pos2::new(s[0], s[1])
        };
        match removal {
            Some(Removal::Span(points)) => {
                painter.add(egui::Shape::line(
                    points.into_iter().map(to_screen).collect(),
                    stroke,
                ));
            }
            Some(Removal::Whole) => {
                if let Some(geometry) = presentation.geometry.iter().find(|g| g.id() == curve) {
                    for [a, b] in geometry.segments() {
                        painter.line_segment([to_screen(a), to_screen(b)], stroke);
                    }
                }
            }
            None => {}
        }
    }
    /// Test the pending stroke against the current solved curves. One trim
    /// commits per frame; the rest of the stroke waits for the new solution.
    fn quick_trim_stroke(&mut self, session: &mut Session, rect: Rect, frame: Frame) {
        if self.quick_trim.stroke.is_empty() {
            return;
        }
        let Some(id) = self.selected else { return };
        let Some(presentation) = self
            .sketch_evaluation
            .current(id)
            .filter(|p| p.stamp.revision == session.revision())
            .cloned()
        else {
            return;
        };
        let stroke = std::mem::take(&mut self.quick_trim.stroke);
        let mut samples = vec![];
        for (i, &p) in stroke.iter().enumerate() {
            if i == 0 {
                samples.push((i, p));
                continue;
            }
            let a = stroke[i - 1];
            let steps = ((a.distance(p) / STROKE_STEP_PX).ceil() as usize).max(1);
            for s in 1..=steps {
                samples.push((i, a.lerp(p, s as f32 / steps as f32)));
            }
        }
        for (index, sample) in samples {
            let Some(crate::sketch_selection::Hit::Curve(curve)) =
                crate::sketch_selection::pick_geometry(
                    sample,
                    self.camera,
                    rect,
                    frame,
                    &[],
                    &presentation.geometry,
                )
            else {
                continue;
            };
            if self
                .quick_trim
                .refused
                .as_ref()
                .is_some_and(|(_, refused)| refused.contains(&curve))
            {
                continue;
            }
            let Some(point) = self.camera.on_plane(sample, rect, frame) else {
                continue;
            };
            match self.quick_trim(session, curve, point) {
                Ok(()) => {
                    // Keep the untested rest of the stroke for the next solution.
                    let mut rest = vec![sample];
                    rest.extend(stroke.iter().skip(index + 1));
                    if rest.len() > 1 || self.quick_trim.dragging {
                        self.quick_trim.stroke = rest;
                    }
                    return;
                }
                Err(error) => {
                    self.message = error;
                    if let Some((_, refused)) = &mut self.quick_trim.refused {
                        refused.insert(curve);
                    }
                }
            }
        }
        // Everything tested; a held button keeps only the last position.
        if self.quick_trim.dragging
            && let Some(last) = stroke.last()
        {
            self.quick_trim.stroke = vec![*last];
        }
    }
}

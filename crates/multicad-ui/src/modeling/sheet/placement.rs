//! Sheet draft handles edit a rigid pose of the authored base.
use super::{RigidPose, Session, SheetFrame, SheetPanel};
use crate::{
    egui,
    modeling::{PlacementViewport, primitive::PrimitiveViewportResult},
};
use multicad_core::{
    model::{PrimitiveFrame, length},
    parameters::Unit,
};

impl SheetPanel {
    pub(in crate::modeling) fn placement_active(&self) -> bool {
        self.pose_gizmo.active() || self.viewport_dimensions.dragging()
    }

    pub(in crate::modeling) fn viewport_dimension_input_focused(&self) -> bool {
        self.viewport_dimensions.focused()
    }

    pub(in crate::modeling) fn draft_placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        mut view: PlacementViewport<'_>,
        guide: bool,
    ) -> PrimitiveViewportResult {
        let mut result = PrimitiveViewportResult::default();
        if self.existing.is_some() {
            return result;
        }

        let base = self.authored_frame(session);
        let placed = base.and_then(|frame| frame.placed(self.placement.unwrap_or_default()).ok());
        if self.kept_base.is_none() {
            let size = self.rectangle_size(session);
            let size_view = PlacementViewport {
                start_allowed: view.start_allowed && !self.pose_gizmo.active(),
                ..view
            };
            let was_dragging = self.viewport_dimensions.dragging();
            let (changed, owned) =
                self.show_viewport_dimensions(ui, session, &size_view, placed.zip(size));
            result.changed = changed;
            result.input_owned = owned;
            result.released = was_dragging && !self.viewport_dimensions.dragging();
        }

        if let (Some(base), Some(placed)) = (base, placed) {
            view.start_allowed &= !result.input_owned && !self.viewport_dimensions.active();
            let frame = PrimitiveFrame {
                origin: placed.origin.map(length),
                u: placed.u,
                v: placed.v,
            };
            let gesture = self.pose_gizmo.show_with_help(
                ui,
                &view,
                &frame,
                session.parameters(),
                "drag to place the sheet; choose Apply or press Enter to confirm",
            );
            match gesture {
                Ok(gesture) => {
                    result.input_owned |= gesture.input_owned;
                    result.released |= gesture.released;
                    if let Some(frame) = gesture.changed {
                        match self.apply_draft_pose(base, frame, session) {
                            Ok(changed) => result.changed |= changed,
                            Err(error) => self.error = Some(error),
                        }
                    }
                }
                Err(error) => {
                    self.pose_gizmo = Default::default();
                    self.error = Some(error);
                }
            }
        }
        if (guide || result.changed || self.placement_active())
            && let Some(base) = base
            && let Ok(frame) = base.placed(self.placement.unwrap_or_default())
        {
            self.paint_placement_guide(ui, session, &view, frame);
        }
        result
    }

    fn authored_frame(&self, session: &Session) -> Option<SheetFrame> {
        if self.kept_base.is_some() {
            return self.profile_preview.as_ref().map(|(frame, _)| *frame);
        }
        let [x, y, z] = &self.origin;
        let (u, v) = self.plane.axes();
        let origin = [
            length_value(x, session)?,
            length_value(y, session)?,
            length_value(z, session)?,
        ];
        Some(SheetFrame { origin, u, v })
    }

    fn rectangle_size(&self, session: &Session) -> Option<[f64; 2]> {
        let size = [
            length_value(&self.length, session)?,
            length_value(&self.width, session)?,
        ];
        size.iter().all(|length| *length > 0.).then_some(size)
    }

    fn paint_placement_guide(
        &self,
        ui: &egui::Ui,
        session: &Session,
        view: &PlacementViewport<'_>,
        frame: SheetFrame,
    ) {
        let painter = ui.painter().with_clip_rect(view.rect);
        let frame = multicad_core::sketch::Frame {
            origin: frame.origin,
            u: frame.u,
            v: frame.v,
            n: frame.normal(),
        };
        if let Some((_, Some(fill))) = &self.profile_preview {
            fill.paint(&painter, view.camera, view.rect, frame, false);
        } else if self.kept_base.is_none()
            && let Some([length, width]) = self.rectangle_size(session)
        {
            let corners = [[0., 0.], [length, 0.], [length, width], [0., width]];
            let stroke = egui::Stroke::new(1.5, ui.visuals().widgets.active.fg_stroke.color);
            for (start, end) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
                if let Some(segment) =
                    view.camera
                        .segment(frame.point(start), frame.point(end), view.rect)
                {
                    painter.line_segment(segment, stroke);
                }
            }
        }
    }

    fn apply_draft_pose(
        &mut self,
        base: SheetFrame,
        changed: PrimitiveFrame,
        session: &Session,
    ) -> Result<bool, String> {
        let [x, y, z] = changed.origin;
        let millimeters = |dimension: multicad_core::constraint_sketch::Dimension| {
            dimension.value_in(Unit::Millimeter, Some(session.parameters()))
        };
        let frame = SheetFrame {
            origin: [millimeters(x)?, millimeters(y)?, millimeters(z)?],
            u: changed.u,
            v: changed.v,
        };
        let placement = frame_pose(base)
            .inverse()
            .and_then(|inverse| inverse.then(frame_pose(frame)))
            .map_err(|error| error.to_string())?;
        let placement = (placement != RigidPose::default()).then_some(placement);
        if self.placement == placement {
            return Ok(false);
        }
        self.placement = placement;
        self.edited();
        Ok(true)
    }
}

fn length_value(field: &super::DimensionField, session: &Session) -> Option<f64> {
    field
        .resolve(session.document())
        .ok()?
        .value_in(Unit::Millimeter, Some(session.parameters()))
        .ok()
}

fn frame_pose(frame: SheetFrame) -> RigidPose {
    let axes = [frame.u, frame.v, frame.normal()];
    RigidPose {
        rotation: std::array::from_fn(|row| axes.map(|axis| axis[row])),
        translation_mm: frame.origin,
    }
}

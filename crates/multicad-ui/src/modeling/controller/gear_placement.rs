//! Standalone gear drafts use the same anchored rigid controls as primitives.
use super::{FormStamp, ModelForm, ModelToolController, PrimitiveFrame, ProjectResources};
use crate::{
    egui,
    modeling::{PlacementViewport, TransformSnap, primitive::pose::PoseGizmo},
    viewport::Scene,
};
use multicad_core::{commands::Session, document::EntityId, model::RigidPose};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct GearPlacement {
    gizmo: PoseGizmo,
    preview: Option<GearPlacementPreview>,
}

struct GearPlacementPreview {
    stamp: FormStamp,
    source: GearPreviewSource,
    view: Arc<Scene>,
}

#[derive(Clone)]
struct GearPreviewSource {
    scene: Arc<Scene>,
    body: EntityId,
    pose: RigidPose,
}

impl GearPlacement {
    pub(super) fn active(&self) -> bool {
        self.gizmo.active()
    }

    pub(super) fn display(&self, stamp: Option<FormStamp>) -> Option<&Arc<Scene>> {
        self.preview
            .as_ref()
            .filter(|preview| Some(preview.stamp) == stamp)
            .map(|preview| &preview.view)
    }

    pub(super) fn clear_preview(&mut self) {
        self.preview = None;
    }
}

impl ModelToolController {
    pub(crate) fn gear_placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        mut view: PlacementViewport<'_>,
    ) -> bool {
        let Some(ModelForm::Gear(panel)) = &self.form else {
            return false;
        };
        if self.current(session, resources, false).is_err() {
            return false;
        }
        let Ok(Some(before)) = panel.placement_frame(session.document()) else {
            self.gear_placement = GearPlacement::default();
            return false;
        };
        view.start_allowed &= ui.is_enabled();
        view.snap = self
            .drag_grid_mm
            .map_or(TransformSnap::OFF, TransformSnap::grid);
        let gesture = match self.gear_placement.gizmo.show_with_help(
            ui,
            &view,
            &before,
            session.parameters(),
            "drag to place the gear; choose Apply or press Enter to confirm",
        ) {
            Ok(gesture) => gesture,
            Err(error) => {
                self.gear_placement = GearPlacement::default();
                self.error = Some(error);
                return false;
            }
        };
        if let Some(after) = gesture.changed {
            let source = self.gear_preview_source(session, resources, &before);
            let Some(ModelForm::Gear(panel)) = &mut self.form else {
                return false;
            };
            if panel.apply_placement_frame(&before, &after) {
                let stamp = panel.stamp();
                // This display carries the last checked mesh through the new
                // pose while the next native evaluation is pending.
                self.gear_placement.preview = source.and_then(|source| {
                    let pose = frame_pose(&after, session)?;
                    let delta = source.pose.inverse().ok()?.then(pose).ok()?;
                    let view = source
                        .scene
                        .presentation_placement(source.body, delta)
                        .ok()?;
                    Some(GearPlacementPreview {
                        stamp,
                        source,
                        view,
                    })
                });
                self.schedule_auto_preview(ui, stamp);
            }
        }
        if gesture.released {
            self.tick_auto_preview(ui, session, resources, true);
        }
        gesture.input_owned
    }

    fn gear_preview_source(
        &self,
        session: &Session,
        resources: &ProjectResources,
        before: &PrimitiveFrame,
    ) -> Option<GearPreviewSource> {
        if self.preview_visible(session, resources)
            && let Some(candidate) = &self.candidate
            && let [output] = candidate.outputs.as_slice()
            && let Some(scene) = &candidate.scene
            && let Some(pose) = frame_pose(before, session)
        {
            return Some(GearPreviewSource {
                scene: scene.clone(),
                body: output.body,
                pose,
            });
        }
        let stamp = self.stamp();
        self.gear_placement
            .preview
            .as_ref()
            .filter(|preview| Some(preview.stamp) == stamp)
            .map(|preview| preview.source.clone())
    }
}

fn frame_pose(frame: &PrimitiveFrame, session: &Session) -> Option<RigidPose> {
    let frame = frame.resolve(session.parameters()).ok()?;
    let axes = [frame.u, frame.v, frame.n];
    Some(RigidPose {
        rotation: std::array::from_fn(|row| axes.map(|axis| axis[row])),
        translation_mm: frame.origin,
    })
}

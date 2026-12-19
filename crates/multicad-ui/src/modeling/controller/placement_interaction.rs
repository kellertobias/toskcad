use super::*;
use crate::modeling::placement::points::{self, PointPick};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct PlacementViewportResult {
    pub outcome: Option<ModelToolOutcome>,
    /// The host must not use this press, drag or release to acquire a target.
    pub input_owned: bool,
}

pub(super) type SnapCandidates = (Vec<points::SnapPoint>, Option<([f64; 3], &'static str)>);

impl ModelToolController {
    pub(super) fn placement_candidates(
        &self,
        session: &Session,
        scene: &Scene,
    ) -> Result<SnapCandidates, String> {
        let Some(ModelForm::Placement(panel)) = &self.form else {
            return Err("Start Move or Copy first".into());
        };
        let pick = panel.point_pick().ok_or("Use press Choose Points first")?;
        let evaluated = session.parameters();
        let pose = panel
            .parameters(session.document())?
            .resolve(evaluated)
            .map_err(|error| error.to_string())?;
        let moving = points::moving_instances(session.document(), scene, panel.selected());
        let candidates = |source: bool| {
            let owner = |id| moving.contains(&id) == source;
            let shown = |p| if source { pose.point(p) } else { p };
            points::snap_points(session, scene, owner, shown)
        };
        Ok(match pick {
            PointPick::Source => (candidates(true), None),
            PointPick::Target { source, label } => {
                let mut candidates = candidates(false);
                candidates.push(points::SnapPoint {
                    owner: None,
                    canonical: [0.; 3],
                    shown: [0.; 3],
                    label: "World origin",
                });
                (candidates, Some((pose.point(source), label)))
            }
        })
    }

    pub(crate) fn mesh_placement_active(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Placement(panel)) if panel.mesh_placement())
    }

    pub(crate) fn take_mesh_fit(&mut self) -> Option<[[f64; 3]; 2]> {
        let scene = self.candidate.as_ref()?.scene.as_ref()?;
        let Some(ModelForm::Placement(panel)) = &mut self.form else {
            return None;
        };
        panel.take_mesh_fit(scene)
    }
    pub(crate) fn reshape_active(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Placement(panel)) if panel.reshape_request().is_some())
    }

    pub fn placement_active(&self) -> bool {
        matches!(self.form, Some(ModelForm::Placement(_)))
    }

    /// Explicit canonical targets, without expanding Part definitions to their
    /// dependent occurrences. The target-acquisition host owns selection UX.
    pub fn placement_targets(&self) -> Option<&BTreeSet<EntityId>> {
        match &self.form {
            Some(ModelForm::Placement(panel)) => Some(panel.selected()),
            _ => None,
        }
    }

    /// Move is waiting for a point-to-point source or target click.
    pub fn placement_point_picking(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Placement(panel)) if panel.point_pick().is_some())
    }

    /// Acquire point-to-point snap points in the viewport. The source must be
    /// on the moving targets (shown at their staged pose); the target on other
    /// canonical geometry or the world origin. Clicks never change selection.
    /// Returns a status message after a successful click.
    pub fn placement_point_viewport(
        &mut self,
        passive: &[crate::sketch_editor::PaneView],
        session: &mut Session,
        resources: &ProjectResources,
        view: super::super::TerminationViewport<'_>,
    ) -> Result<Option<String>, String> {
        let Some(ModelForm::Placement(panel)) = &self.form else {
            return Ok(None);
        };
        let Some(pick) = panel.point_pick() else {
            return Ok(None);
        };
        let Some(scene) = view.scene.filter(|scene| {
            scene.is_full_model()
                && scene.stamp().document == session.document().id()
                && scene.stamp().revision == session.revision()
        }) else {
            return if view.clicked {
                Err("Wait for the current model before choosing points".into())
            } else {
                Ok(None)
            };
        };
        let evaluated = session.parameters();
        let (candidates, source) = self.placement_candidates(session, scene)?;
        let hovered = view
            .pointer
            .and_then(|pointer| points::nearest(view.camera, view.rect, pointer, &candidates))
            .filter(|(point, _)| {
                view.section
                    .is_none_or(|section| section.contains(point.shown))
            });
        let hover = hovered.map(|(point, _)| (point.shown, point.label));
        let (source, target) = match pick {
            PointPick::Source => (hover, None),
            PointPick::Target { .. } => (source, hover),
        };
        points::paint_markers(view.painter, view.camera, view.rect, source, target);
        for pane in passive {
            points::paint_markers(&pane.painter, pane.camera, pane.rect, source, target);
        }
        if !view.clicked {
            return Ok(None);
        }
        let Some((point, _)) = hovered else {
            return Err(match pick {
                PointPick::Source => "Click a highlighted vertex or edge midpoint on the moving part",
                PointPick::Target { .. } => "Click a highlighted vertex or edge midpoint on other geometry, or the world origin",
            }
            .into());
        };
        self.verify_context(session, resources, scene)?;
        let Some(ModelForm::Placement(panel)) = &mut self.form else {
            return Ok(None);
        };
        match pick {
            PointPick::Source => {
                panel.pick_source(point.canonical, point.label);
                Ok(Some(format!(
                    "{} source · {} · click a target point",
                    panel.label(),
                    point.label.to_lowercase()
                )))
            }
            PointPick::Target { .. } => {
                panel.pick_target(session.document(), evaluated, point.canonical, point.label)?;
                let operation = panel.label();
                self.invalidate();
                self.preview(session, resources, Channel::Ui)?;
                Ok(Some(format!(
                    "{operation} staged to {} · Enter applies, Escape cancels",
                    point.label.to_lowercase()
                )))
            }
        }
    }

    /// Retarget a new placement batch while retaining its numeric controls and
    /// copy choice. An empty set keeps those controls but cannot produce Apply.
    pub fn retarget_placement(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        selected: &BTreeSet<EntityId>,
    ) -> Result<(), String> {
        if self.placement_interaction.active() {
            return Err(
                "Finish or cancel the current placement gesture before changing targets".into(),
            );
        }
        self.verify_context(session, resources, scene)?;
        if !scene.is_full_model() {
            return Err("Placement targets require the complete current native model".into());
        }
        let Some(ModelForm::Placement(panel)) = self.form.as_mut() else {
            return Err("Start Move / Copy before choosing its targets".into());
        };
        if panel.selected() == selected {
            return Ok(());
        }
        panel.retarget(session.document(), session.revision(), scene, selected)?;
        self.placement_interaction.clear_edge_snap();
        self.invalidate();
        Ok(())
    }

    /// Paint and operate the rigid-placement handles after the canonical scene
    /// and before target acquisition. Releasing stages a preview for Apply.
    pub fn placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        resources: &ProjectResources,
        input: super::super::PlacementViewport<'_>,
        geometry_snap: bool,
        section: Option<SectionPlane>,
    ) -> Result<PlacementViewportResult, String> {
        let result =
            self.placement_viewport_inner(ui, session, resources, input, geometry_snap, section);
        if let Err(error) = &result {
            self.placement_interaction = Default::default();
            self.candidate = None;
            self.keyboard_confirm = None;
            if let Some(ModelForm::Placement(panel)) = &mut self.form {
                panel.set_copy_modifier(false);
            }
            self.error = Some(error.clone());
        }
        result
    }

    fn placement_viewport_inner(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        resources: &ProjectResources,
        input: super::super::PlacementViewport<'_>,
        geometry_snap: bool,
        section: Option<SectionPlane>,
    ) -> Result<PlacementViewportResult, String> {
        if !self.placement_active() {
            return Ok(PlacementViewportResult::default());
        }
        self.current(session, resources, true)?;
        let Some(scene) = input.scene else {
            if self.placement_interaction.active() {
                return Err("The canonical source model is unavailable; the placement gesture was cancelled".into());
            }
            return Ok(PlacementViewportResult::default());
        };
        self.verify_context(session, resources, scene)?;
        if !scene.is_full_model() {
            return Err("Placement handles require the complete canonical native model".into());
        }
        let Some(ModelForm::Placement(panel)) = &self.form else {
            unreachable!()
        };
        if panel.selected().is_empty() {
            return Ok(PlacementViewportResult::default());
        }
        let imported_mesh = panel.imported_mesh_bounds().is_some();
        let reshaping = panel.reshape_request().is_some();
        let mut parameters = panel.parameters(session.document())?;
        let evaluated = session.parameters();
        let gesture = if reshaping {
            let Some(origin) = panel.reshape_origin(session, scene) else {
                return Ok(PlacementViewportResult::default());
            };
            parameters.pivot = origin.map(model::length);
            self.placement_interaction.show_translation_axes(
                ui,
                &input,
                &parameters,
                evaluated,
                crate::localization::text("Drag a world axis to preview the reshaped part."),
            )?
        } else {
            let move_snap = (geometry_snap && panel.edge_snap_enabled()).then_some(
                crate::modeling::gizmo::MoveSnap {
                    document: session.document(),
                    scene,
                    moving: crate::modeling::gizmo::Moving::Selection(panel.selected()),
                    section,
                },
            );
            self.placement_interaction.show_with_move_snap(
                ui,
                &input,
                &parameters,
                evaluated,
                move_snap,
            )?
        };
        let Some(ModelForm::Placement(panel)) = &mut self.form else {
            unreachable!()
        };
        let modifier_changed = gesture.moved && panel.set_copy_modifier(gesture.copy_modifier);
        let controls_changed = match gesture.changed {
            Some(next) if reshaping && gesture.pointer_drag => {
                panel.set_reshape_drag_parameters(&parameters, &next)
            }
            Some(next) => {
                panel.set_drag_parameters(&next)?;
                true
            }
            None => false,
        };
        if gesture.released {
            panel.finish_copy_gesture();
        }
        if controls_changed || modifier_changed {
            self.invalidate();
            if !imported_mesh && let Err(error) = self.preview(session, resources, Channel::Ui) {
                if !reshaping {
                    return Err(error);
                }
                // A failed displacement clears its candidate but the live
                // handle stays available for the next pointer sample.
                self.error = Some(error);
            }
        }
        if imported_mesh && gesture.released && gesture.moved {
            self.preview(session, resources, Channel::Ui)?;
        }
        if !reshaping
            && (gesture.moved
                || self.pending()
                || imported_mesh && self.placement_interaction.active())
            && !self.preview_visible(session, resources)
            && let Some(ModelForm::Placement(panel)) = &self.form
        {
            let pose = panel
                .parameters(session.document())?
                .resolve(evaluated)
                .map_err(|error| error.to_string())?;
            for (camera, rect) in std::iter::once((input.camera, input.rect))
                .chain(input.passive.iter().map(|pane| (pane.camera, pane.rect)))
            {
                if let Some(bounds) = panel.imported_mesh_bounds() {
                    paint_mesh_placement_guide(ui, camera, rect, bounds, pose);
                } else {
                    paint_placement_guide(ui, scene, camera, rect, panel.selected(), |point| {
                        pose.point(point)
                    });
                }
            }
        }
        if let Some(ModelForm::Placement(panel)) = &self.form
            && let Some(alignment) = panel.alignment()
        {
            let pose = panel
                .parameters(session.document())?
                .resolve(evaluated)
                .map_err(|error| error.to_string())?;
            for (camera, rect) in std::iter::once((input.camera, input.rect))
                .chain(input.passive.iter().map(|pane| (pane.camera, pane.rect)))
            {
                points::paint_markers(
                    &ui.painter_at(rect),
                    camera,
                    rect,
                    Some((pose.point(alignment.source), alignment.source_label)),
                    Some((alignment.target, alignment.target_label)),
                );
            }
        }
        if gesture.started {
            ui.ctx().request_repaint();
        }
        Ok(PlacementViewportResult {
            input_owned: gesture.input_owned,
            ..Default::default()
        })
    }
}

fn paint_mesh_placement_guide(
    ui: &egui::Ui,
    camera: crate::camera::Camera,
    rect: egui::Rect,
    bounds: [[f64; 3]; 2],
    pose: multicad_core::model::RigidPose,
) {
    let painter = ui.painter_at(rect);
    let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(104, 200, 249));
    let corners: [egui::Pos2; 8] = std::array::from_fn(|index| {
        let point = std::array::from_fn(|axis| bounds[(index >> axis) & 1][axis]);
        let [x, y, _] = camera.project(pose.point(point).map(|value| value as f32), rect);
        egui::pos2(x, y)
    });
    for (index, &corner) in corners.iter().enumerate() {
        for axis in [1, 2, 4] {
            if index & axis == 0 {
                painter.line_segment([corner, corners[index | axis]], stroke);
            }
        }
    }
}

/// An immediate wire outline of the targeted geometry while the exact model
/// builds. Display lines carry no candidate receipt and cannot enable Apply.
pub(super) fn paint_placement_guide(
    ui: &egui::Ui,
    scene: &Scene,
    camera: crate::camera::Camera,
    rect: egui::Rect,
    targets: &BTreeSet<EntityId>,
    transform: impl Fn([f64; 3]) -> [f64; 3],
) {
    let painter = ui.painter_at(rect);
    let stroke = egui::Stroke::new(1.5, egui::Color32::from_rgb(104, 200, 249));
    let mut budget = 4096;
    for instance in scene
        .instances()
        .iter()
        .filter(|item| targets.contains(&item.id))
    {
        let Some(geometry) = scene.producer_geometry(instance.geometry) else {
            continue;
        };
        let line = |a, b| {
            if let Some(segment) = camera.segment(transform(a), transform(b), rect) {
                painter.line_segment(segment, stroke);
            }
        };
        let segments = geometry
            .edges()
            .iter()
            .map(|edge| edge.points_mm.len().saturating_sub(1))
            .sum::<usize>();
        if segments > 0 && segments <= budget {
            budget -= segments;
            for edge in geometry.edges() {
                for pair in edge.points_mm.windows(2) {
                    line(
                        instance.transform.point(pair[0]),
                        instance.transform.point(pair[1]),
                    );
                }
            }
        } else if let Some([low, high]) = scene.instance_bounds(instance.id) {
            let corner = |bits: usize| {
                std::array::from_fn(|i| {
                    if bits & (1 << i) == 0 {
                        low[i]
                    } else {
                        high[i]
                    }
                })
            };
            for bits in 0..8 {
                for axis in [1, 2, 4] {
                    if bits & axis == 0 {
                        line(corner(bits), corner(bits | axis));
                    }
                }
            }
        }
    }
}

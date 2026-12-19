//! Viewport picking for point-to-point placement of a new or reopened
//! rectangular panel draft (CAD-375). The source is a draft snap point; the
//! target is a supported snap point on other canonical geometry, including
//! translated or rotated Instances, or the world origin.
use super::*;
use crate::modeling::{cabinet::PanelPointPick, placement::points};
use std::collections::BTreeSet;

impl ModelToolController {
    fn panel_candidates(
        &self,
        session: &Session,
        scene: Option<&Scene>,
    ) -> Result<super::placement_interaction::SnapCandidates, String> {
        let Some(ModelForm::Cabinet(form)) = &self.form else {
            return Err("Open a panel first".into());
        };
        let pick = form.point_pick().ok_or("Use press Choose Points first")?;
        Ok(match pick {
            PanelPointPick::Source => (form.source_points(session), None),
            PanelPointPick::Target { source } => {
                let scene =
                    scene.ok_or("Wait for the current model before choosing a target point")?;
                // A reopened panel never targets its own canonical geometry.
                let own = points::moving_instances(
                    session.document(),
                    scene,
                    &BTreeSet::from([form.body()]),
                );
                let mut candidates =
                    points::snap_points(session, scene, |id| !own.contains(&id), |p| p);
                candidates.push(points::SnapPoint {
                    owner: None,
                    canonical: [0.; 3],
                    shown: [0.; 3],
                    label: "World origin",
                });
                let source = form
                    .source_point(session, source)
                    .map(|point| (point.shown, point.label));
                (candidates, source)
            }
        })
    }
    pub(crate) fn command_snap(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        ordinal: Option<usize>,
        channel: Channel,
    ) -> Result<String, String> {
        use points::PointPick;
        self.verify_context(session, resources, scene)?;
        let (points, _) = if self.panel_point_picking() {
            self.panel_candidates(session, Some(scene))?
        } else {
            self.placement_candidates(session, scene)?
        };
        let Some(ordinal) = ordinal else {
            if points.is_empty() {
                return Err("No snap points available".into());
            }
            return Ok(points
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    format!(
                        "pick snap {} · {} · {:?} · {}",
                        i + 1,
                        p.label,
                        p.shown,
                        p.owner.map(|id| id.to_string()).unwrap_or_default()
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"));
        };
        let point = ordinal
            .checked_sub(1)
            .and_then(|i| points.get(i))
            .ok_or("Use list snaps and choose a current point")?;
        match &mut self.form {
            Some(ModelForm::Cabinet(form)) if form.point_pick() == Some(PanelPointPick::Source) => {
                form.pick_source(session, point.canonical)?;
                return Ok("Source selected · list snaps for targets".into());
            }
            Some(ModelForm::Placement(panel)) if panel.point_pick() == Some(PointPick::Source) => {
                panel.pick_source(point.canonical, point.label);
                return Ok("Source selected · list snaps for targets".into());
            }
            Some(ModelForm::Cabinet(form)) => {
                form.pick_target(session, point.canonical, point.label)?
            }
            Some(ModelForm::Placement(panel)) => panel.pick_target(
                session.document(),
                session.parameters(),
                point.canonical,
                point.label,
            )?,
            _ => return Err("Use press Choose Points first".into()),
        }
        self.invalidate();
        self.preview(session, resources, channel)?;
        Ok(format!(
            "Target {} · Apply when ready or discard",
            point.label
        ))
    }

    /// The panel form is waiting for a point-to-point source or target click.
    pub fn panel_point_picking(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Cabinet(form)) if form.point_pick().is_some())
    }

    /// Show snap candidates and markers; a click stages the pick. Returns a
    /// status message after a successful click. Failures keep the last
    /// valid draft and pick state.
    pub fn panel_point_viewport(
        &mut self,
        passive: &[crate::sketch_editor::PaneView],
        session: &Session,
        resources: &ProjectResources,
        view: super::super::TerminationViewport<'_>,
    ) -> Result<Option<String>, String> {
        let Some(ModelForm::Cabinet(form)) = &self.form else {
            return Ok(None);
        };
        let Some(pick) = form.point_pick() else {
            return Ok(None);
        };
        let scene = view.scene.filter(|scene| {
            scene.is_full_model()
                && scene.stamp().document == session.document().id()
                && scene.stamp().revision == session.revision()
        });
        if scene.is_none() && !view.clicked && matches!(pick, PanelPointPick::Target { .. }) {
            return Ok(None);
        }
        let (candidates, source) = self.panel_candidates(session, scene)?;
        let hovered = view
            .pointer
            .and_then(|pointer| points::nearest(view.camera, view.rect, pointer, &candidates))
            .filter(|(point, _)| {
                view.section
                    .is_none_or(|section| section.contains(point.shown))
            });
        let hover = hovered.map(|(point, _)| (point.shown, point.label));
        let (source, target) = match pick {
            PanelPointPick::Source => (hover, None),
            PanelPointPick::Target { .. } => (source, hover),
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
                PanelPointPick::Source => "Click a highlighted corner or edge midpoint of the new panel",
                PanelPointPick::Target { .. } => "Click a highlighted vertex or edge midpoint on another part, or the world origin",
            }
            .into());
        };
        if let (PanelPointPick::Target { .. }, Some(scene)) = (pick, scene) {
            self.verify_context(session, resources, scene)?;
        }
        let Some(ModelForm::Cabinet(form)) = &mut self.form else {
            return Ok(None);
        };
        match pick {
            PanelPointPick::Source => {
                let label = form.pick_source(session, point.canonical)?;
                Ok(Some(format!(
                    "Panel source: {} · now click a target point",
                    label.to_lowercase()
                )))
            }
            PanelPointPick::Target { .. } => {
                form.pick_target(session, point.canonical, point.label)?;
                self.invalidate();
                // The form stays open if the preview provider reports an error.
                let _ = self.preview(session, resources, Channel::Ui);
                Ok(Some(format!(
                    "Panel placed on {} · Enter applies, Escape cancels",
                    point.label.to_lowercase()
                )))
            }
        }
    }
}

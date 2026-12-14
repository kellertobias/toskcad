//! Advanced tools share current sketch evaluation and native source acquisition.
use super::*;
use crate::{
    modeling::{AdvancedKind, AdvancedSelection, FormStamp},
    sketch_evaluation::{ProfileHit, ProfilePickStamp},
    viewport::{PickFilter, PickOptions, Scene, SceneFeed, Selection},
};
use multicad_core::{
    constraint_sketch::{Curve, CurveKind},
    model::{ProfileSource, SketchPathSource},
    project_file::ProjectResources,
    references::{self, GeometryIntent, Resolution, TopologyKind},
};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Default)]
pub(super) struct LoftProfilePick {
    mode: Option<(FormStamp, u64)>,
    pending: Option<ProfilePickStamp>,
    feedback: Option<String>,
}

pub(super) struct LoftProfilePickScene {
    feature: EntityId,
    source: Arc<Scene>,
    view: Arc<Scene>,
}

impl SketchEditor {
    pub(crate) fn cancel_loft_profile_pick(&mut self) -> bool {
        if !self.model.cancel_loft_profile_pick() {
            return false;
        }
        self.clear_pending_loft_profile_pick();
        self.loft_profile_pick = Default::default();
        true
    }

    fn clear_pending_loft_profile_pick(&mut self) {
        if self.loft_profile_pick.pending.take().is_some() {
            self.sketch_evaluation.cancel_profile_pick();
        }
    }

    pub(super) fn loft_reveals_sketch(&self, sketch: EntityId) -> bool {
        self.model.loft_profile_picking() && self.model.loft_profiles().any(|p| p.sketch == sketch)
    }

    /// The edited Loft's output would hide its own input contours. Keep the
    /// rest of the canonical display and its occlusion intact while picking.
    pub(super) fn loft_pick_source_scene(
        &mut self,
        document: &Document,
        source: &Arc<Scene>,
    ) -> Result<Arc<Scene>, String> {
        let Some(feature) = self.model.loft_edit_feature() else {
            return Ok(source.clone());
        };
        if let Some(cache) = &self.loft_profile_pick_scene
            && cache.feature == feature
            && Arc::ptr_eq(&cache.source, source)
        {
            return Ok(cache.view.clone());
        }
        let (definition, _) = model::read_advanced(document, feature).map_err(|e| e.to_string())?;
        let body = definition.output.body;
        let producer = source.source_producer(body);
        let visible = source
            .instances()
            .iter()
            .filter(|i| i.id != body && Some(i.geometry) != producer && i.geometry != feature)
            .map(|i| i.id)
            .collect::<std::collections::BTreeSet<_>>();
        let view = if visible.len() == source.instances().len() {
            source.clone()
        } else {
            source.visible_subset(&visible)?
        };
        self.loft_profile_pick_scene = Some(LoftProfilePickScene {
            feature,
            source: source.clone(),
            view: view.clone(),
        });
        Ok(view)
    }

    pub(super) fn loft_profile_viewport(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Scene>,
    ) -> Option<(EntityId, [f64; 2])> {
        let mode = self.model.loft_profile_pick_revision();
        if self.loft_profile_pick.mode != mode {
            self.clear_pending_loft_profile_pick();
            self.loft_profile_pick = LoftProfilePick {
                mode,
                ..Default::default()
            };
        }
        mode?;
        if self.measurement.active() || self.editing {
            return None;
        }
        if self.poll_loft_profile_pick(session, resources) {
            // The Inspector was already painted with the previous selection.
            ui.ctx().request_repaint();
        }
        self.model.loft_profile_pick_revision()?;
        let pointer = response
            .interact_pointer_pos()
            .filter(|_| response.clicked())
            .or_else(|| response.hover_pos());
        let target = pointer.and_then(|pointer| {
            self.sketch_area_under_pointer(session, scene, response.rect, pointer)
        });
        if target.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            self.clear_pending_loft_profile_pick();
            self.loft_profile_pick.feedback = None;
            if let Some((sketch, point)) = target
                && let Some(pick) = self.sketch_evaluation.request_profile_pick(sketch, point)
            {
                self.loft_profile_pick.pending = Some(pick);
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(16));
            } else {
                self.loft_profile_pick.feedback =
                    Some("Click inside a visible closed sketch profile.".into());
            }
        }
        target
    }

    fn poll_loft_profile_pick(&mut self, session: &Session, resources: &ProjectResources) -> bool {
        let Some(pick) = self.loft_profile_pick.pending else {
            return false;
        };
        if pick.evaluation.document != session.document().id()
            || pick.evaluation.revision != session.revision()
            || self
                .sketch_evaluation
                .current(pick.sketch)
                .is_none_or(|present| present.stamp != pick.evaluation)
        {
            self.clear_pending_loft_profile_pick();
            return false;
        }
        if let Some(reply) = self
            .sketch_evaluation
            .profile_pick()
            .filter(|reply| reply.stamp == pick)
        {
            let result = reply.result.clone();
            self.clear_pending_loft_profile_pick();
            let result = match result {
                Ok(ProfileHit::Inside(region)) => {
                    let profile = ProfileSource {
                        sketch: pick.sketch,
                        region,
                    };
                    self.model.pick_loft_profile(session, resources, profile)
                }
                Ok(ProfileHit::Boundary) => {
                    Err("Click inside the profile, away from its boundary.".into())
                }
                Ok(ProfileHit::Outside) => {
                    Err("Click inside a visible closed sketch profile.".into())
                }
                Err(error) => Err(error),
            };
            match result {
                Ok(()) => self.message = crate::localization::text("Loft section selected.").into(),
                Err(error) => self.loft_profile_pick.feedback = Some(error),
            }
            return true;
        }
        if !self.sketch_evaluation.pick_pending() {
            self.clear_pending_loft_profile_pick();
        }
        false
    }

    pub(super) fn paint_loft_profile_picks(
        &self,
        ui: &egui::Ui,
        session: &Session,
        overlay: &egui::Painter,
        rect: Rect,
        passive: &[super::viewport_panes::PaneView],
        hover: Option<(EntityId, [f64; 2])>,
    ) {
        if let Some(feedback) = self.loft_profile_pick.feedback.as_deref()
            && self.model.loft_profile_picking()
            && !self.measurement.active()
        {
            overlay.text(
                rect.left_top() + Vec2::new(12., 28.),
                Align2::LEFT_TOP,
                crate::localization::feedback(feedback),
                FontId::proportional(12.),
                Color32::LIGHT_YELLOW,
            );
        }
        let current = |sketch| {
            self.sketch_evaluation.current(sketch).filter(|present| {
                present
                    .evaluated
                    .is_current(session.document(), session.revision())
            })
        };
        if let Some((sketch, point)) = hover
            && let Some(present) = current(sketch)
        {
            let frame = self.display_frame(sketch, present.evaluated.frame);
            let Some(frame) = self.surface(session, sketch, frame) else {
                return;
            };
            for fill in present.fills.iter().filter(|fill| fill.contains(point)) {
                fill.paint_surface(overlay, self.camera, rect, frame, false);
            }
        }
        let stroke = Stroke::new(2.5, Color32::from_rgb(255, 195, 80));
        for profile in self.model.loft_profiles() {
            let Some(present) = current(profile.sketch) else {
                continue;
            };
            let Some(fill) = present
                .fills
                .iter()
                .find(|fill| fill.intent == profile.region)
            else {
                continue;
            };
            let frame = self.display_frame(profile.sketch, present.evaluated.frame);
            let Some(frame) = self.surface(session, profile.sketch, frame) else {
                continue;
            };
            fill.paint_outline(overlay, self.camera, rect, frame, stroke);
            for pane in passive {
                let overlay = crate::viewport::overlay_painter(ui, pane.rect);
                fill.paint_outline(&overlay, pane.camera, pane.rect, frame, stroke);
            }
        }
    }

    pub(super) fn refresh_advanced_sketch_context(
        &mut self,
        session: &Session,
    ) -> Result<(), String> {
        let batch = (
            self.sketch_evaluation.current_stamp(),
            self.sketch_evaluation.current_presentations().len(),
        );
        if self.advanced_context_stamp == Some(batch) {
            return Ok(());
        }
        if batch.1 == 0 {
            self.model
                .set_advanced_sketch_context(session, vec![], vec![])?;
            self.advanced_context_stamp = Some(batch);
            return Ok(());
        }
        let document = session.document();
        let hash = session.source_hash()?;
        let mut profiles = Vec::new();
        let mut paths = Vec::new();
        for presentation in self.sketch_evaluation.current_presentations() {
            let stamp = presentation.stamp;
            if Some(stamp) != batch.0
                || stamp.document != document.id()
                || stamp.revision != session.revision()
                || stamp.source_hash != hash
                || presentation.evaluated.solved().is_none()
            {
                continue;
            }
            let sketch = presentation.evaluated.sketch;
            profiles.extend(
                presentation
                    .regions
                    .regions
                    .iter()
                    .map(|region| ProfileSource {
                        sketch,
                        region: region.intent(),
                    }),
            );
            paths.extend(path_choices(
                sketch,
                &presentation.evaluated.canonical().sketch.curves,
            ));
        }
        self.model
            .set_advanced_sketch_context(session, profiles, paths)?;
        self.advanced_context_stamp = Some(batch);
        Ok(())
    }

    pub fn begin_advanced_model(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        kind: AdvancedKind,
        channel: Channel,
    ) -> Result<(), String> {
        if !self.modeling_available() {
            return Err("Apply or cancel pending edits before starting another tool".into());
        }
        let body = (self.tree_selection.len() == 1)
            .then(|| *self.tree_selection.first().expect("one selected source"))
            .filter(|id| {
                matches!(
                    session.document().get(*id).map(|e| &e.data),
                    Some(EntityData::Part { .. })
                )
            });
        let body = body.or_else(|| {
            (kind == AdvancedKind::Loft && self.tree_selection.len() == 1)
                .then(|| *self.tree_selection.first().unwrap())
                .filter(|id| {
                    multicad_core::model::imports::read_step_surface(session.document(), *id)
                        .is_ok()
                })
        });
        let profile = self
            .selected_profiles(session.document(), session.revision())
            .ok()
            .and_then(|(sketch, regions)| {
                (regions.len() == 1).then(|| ProfileSource {
                    sketch,
                    region: regions[0].clone(),
                })
            });
        let captures = self
            .solid
            .selected_hit()
            .filter(|_| {
                matches!(
                    kind,
                    AdvancedKind::Shell | AdvancedKind::Thickness | AdvancedKind::Draft
                )
            })
            .filter(|hit| Some(hit.instance) == body && hit.key.kind == TopologyKind::Face)
            .and_then(|hit| hit.intent.clone())
            .into_iter()
            .collect();
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()));
        self.finish()?;
        self.refresh_advanced_sketch_context(session)?;
        self.model.begin_advanced(
            session,
            resources,
            scene.map(AsRef::as_ref),
            kind,
            AdvancedSelection {
                body,
                profile,
                captures,
            },
            channel,
        )?;
        self.message = "Choose the explicit source geometry and controls in the Inspector. Apply after the preview is ready".into();
        Ok(())
    }

    pub(super) fn advanced_source_scene(
        &self,
        session: &Session,
        feed: &SceneFeed,
    ) -> Result<Arc<Scene>, String> {
        let input = self
            .model
            .advanced_input()
            .ok_or("Choose a source Part first")?;
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()))
            .ok_or("Wait for current native geometry before selecting faces")?;
        if !scene.is_full_model()
            || scene
                .model_evaluation()
                .is_none_or(|info| session.source_hash().ok() != Some(info.source_hash))
        {
            return Err("Face selection requires the complete source-bound native model".into());
        }
        scene.isolated_source(input.producer)
    }

    pub(super) fn advanced_viewport(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        rect: Rect,
    ) {
        if !self.model.advanced_picking() {
            return;
        }
        let Ok(scene) = self.advanced_source_scene(session, feed) else {
            return;
        };
        let Some(input) = self.model.advanced_input().cloned() else {
            return;
        };
        let snapshot = scene.geometry_snapshot(input.producer);
        let hovered = response.hover_pos().and_then(|pointer| {
            scene.pick_screen_with(
                self.camera,
                rect,
                pointer,
                PickOptions {
                    filter: PickFilter::Faces,
                    include_hidden: false,
                    section: self.solid.section.plane(),
                },
            )
        });
        if response.clicked() {
            if let Some(hit) = &hovered {
                if let Some(capture) = &hit.intent {
                    let current = self.model.advanced_captures().unwrap_or_default();
                    let same = current.iter().position(|intent| {
                        matches!(snapshot.as_ref().map(|s| references::resolve(intent,s,session.revision())), Some(Resolution::Resolved {key,..}) if key==hit.key)
                    });
                    let modifiers = crate::selection_input::click_modifiers(ui, response);
                    let captures = if modifiers.shift || modifiers.command {
                        let mut captures = current.to_vec();
                        if let Some(index) = same {
                            captures.remove(index);
                        } else {
                            captures.push(capture.clone());
                        }
                        captures
                    } else {
                        vec![same.map_or_else(|| capture.clone(), |i| current[i].clone())]
                    };
                    if let Err(error) = self.model.set_advanced_captures(
                        session,
                        resources,
                        feed.visible().expect("current canonical source"),
                        captures,
                    ) {
                        self.message = error;
                    }
                } else {
                    self.message = "This face has no persistent native geometry name".into();
                }
            } else {
                self.message = "Choose a visible face of the upstream Part".into();
            }
        }
        let highlight = hovered.as_ref().map(|hit| hit.key).or_else(|| {
            self.model
                .advanced_captures()?
                .last()
                .and_then(|capture: &GeometryIntent| {
                    match references::resolve(capture, snapshot.as_ref()?, session.revision()) {
                        Resolution::Resolved { key, .. } => Some(key),
                        _ => None,
                    }
                })
        });
        self.solid
            .highlight_reference(highlight.map(|key| Selection::Face {
                instance: input.producer,
                ordinal: key.ordinal,
            }));
    }
}

fn path_choices(sketch: EntityId, curves: &[Curve]) -> Vec<SketchPathSource> {
    #[derive(Default)]
    struct Joint {
        incoming: usize,
        outgoing: usize,
        next: Option<(EntityId, EntityId)>,
    }

    let lines: Vec<_> = curves
        .iter()
        .filter_map(|curve| match curve.kind {
            CurveKind::Line { start, end } if !curve.construction => Some((curve.id, start, end)),
            _ => None,
        })
        .collect();
    let mut joints = BTreeMap::<_, Joint>::new();
    for &(curve, start, end) in &lines {
        let source = joints.entry(start).or_default();
        source.outgoing += 1;
        source.next = Some((curve, end));
        joints.entry(end).or_default().incoming += 1;
    }

    let mut choices: Vec<_> = curves
        .iter()
        .filter(|c| !c.construction && matches!(c.kind, CurveKind::Arc { .. }))
        .map(|c| SketchPathSource {
            sketch,
            curves: vec![c.id],
        })
        .collect();
    for (curve, start, mut end) in lines {
        choices.push(SketchPathSource {
            sketch,
            curves: vec![curve],
        });
        let first = &joints[&start];
        if first.incoming != 0 || first.outgoing != 1 {
            continue;
        }
        let mut chain = vec![curve];
        while chain.len() < SketchPathSource::MAX_SEGMENTS {
            let joint = &joints[&end];
            match (joint.incoming, joint.outgoing, joint.next) {
                (1, 1, Some((curve, next))) => {
                    chain.push(curve);
                    end = next;
                }
                _ => break,
            }
        }
        let last = &joints[&end];
        if chain.len() > 1 && last.incoming == 1 && last.outgoing == 0 {
            choices.push(SketchPathSource {
                sketch,
                curves: chain,
            });
        }
    }
    choices
}

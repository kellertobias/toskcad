//! Route selections to the active editor using the same scope as its native picker.
use super::*;
use crate::viewport::{Scene, SceneFeed};
use multicad_core::{
    project_file::ProjectResources,
    references::{self, GeometryIntent, Resolution, TopologyKey, TopologyKind},
};
use std::sync::Arc;

impl SketchEditor {
    pub(crate) fn command_snap(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        ordinal: Option<usize>,
        channel: Channel,
    ) -> Result<String, String> {
        self.model
            .command_snap(session, resources, scene, ordinal, channel)
    }
    pub(crate) fn advance_command_selection(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
    ) {
        self.advance_model_targets(session, resources, feed, false);
    }
    pub(crate) fn command_pick_context(
        &self,
        session: &Session,
        feed: &SceneFeed,
        owner: EntityId,
    ) -> Result<(Arc<Scene>, EntityId), String> {
        if self.measurement.active() {
            return Ok((
                feed.visible().ok_or("Wait for a current model")?.clone(),
                owner,
            ));
        }
        if self.external.active() {
            if !self.external.ready_for(session) {
                return Err("Wait for the current sketch reference source".into());
            }
            let scene = self
                .external
                .scene()
                .ok_or("Wait for the sketch reference scene")?;
            if !scene.displays_instance(owner) {
                return Err("Choose a visible external source".into());
            }
            return Ok((scene, owner));
        }
        if let Some(input) = self.model.edge_treatment_input() {
            if input.body != owner {
                return Err("Use the Part currently being treated".into());
            }
            return Ok((self.edge_source_scene(session, feed)?, input.producer));
        }
        if self.model.advanced_picking()
            && let Some(input) = self.model.advanced_input()
        {
            if owner != input.body {
                return Err("Use the active feature's source Part".into());
            }
            return Ok((self.advanced_source_scene(session, feed)?, input.producer));
        }
        let scene = feed.visible().ok_or("Wait for a current model")?;
        if !scene.displays_instance(owner) {
            return Err("Choose a visible part or instance".into());
        }
        Ok((scene.clone(), owner))
    }

    pub(crate) fn command_accepts_sources(&self) -> bool {
        self.acquisition.is_some()
    }

    pub(crate) fn command_pick_topology(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        owner: EntityId,
        kind: TopologyKind,
        ordinals: &[u32],
    ) -> Result<(), String> {
        let (source, producer) = self.command_pick_context(session, feed, owner)?;
        let canonical = feed.visible().ok_or("Wait for a current scene")?;
        if self.measurement.active() || self.external.active() {
            let [ordinal] = ordinals else {
                return Err("Choose one reference at a time".into());
            };
            let hit = source.command_hit(producer, kind, *ordinal)?;
            if self.measurement.active() {
                return self.measurement.command_hit(hit);
            }
            return self.external.select(session, hit);
        }
        if self.model.edge_treatment_active() || self.model.advanced_picking() {
            let edge = self.model.edge_treatment_active();
            let expected = if edge {
                self.model.edge_treatment_pick_kind()
            } else {
                Some(TopologyKind::Face)
            };
            if expected != Some(kind) {
                return Err("Choose the geometry type requested by the current tool".into());
            }
            let snapshot = source
                .geometry_snapshot(producer)
                .ok_or("No current native source topology")?;
            let old = self
                .model
                .edge_treatment_pick_captures()
                .unwrap_or_default();
            let captures=ordinals.iter().map(|&ordinal|{
                let key=TopologyKey{kind,ordinal};
                if let Some(intent)=old.iter().find(|intent|matches!(references::resolve(intent,&snapshot,session.revision()),Resolution::Resolved{key:resolved,..} if resolved==key)){
                    return Ok(intent.clone());
                }
                GeometryIntent::capture(&snapshot,key)
            }).collect::<Result<Vec<_>,_>>()?;
            if edge {
                self.model
                    .set_edge_treatment_pick_captures(session, resources, canonical, captures)?;
            } else {
                self.model
                    .set_advanced_captures(session, resources, canonical, captures)?;
            }
            return Ok(());
        }
        if ordinals.len() > 1 && kind != TopologyKind::Face {
            return Err("Open Fillet / Chamfer to select multiple edges".into());
        }
        let hits = ordinals
            .iter()
            .map(|&ordinal| source.command_hit(producer, kind, ordinal))
            .collect::<Result<Vec<_>, _>>()?;
        if self.model.termination_picking() || self.model.surface_structure_picking() {
            if kind != TopologyKind::Face || hits.len() != 1 {
                return Err("Choose one face".into());
            }
            if self.model.termination_picking() {
                return self
                    .model
                    .command_end_face(session, resources, canonical, &hits[0]);
            }
            return self
                .model
                .pick_surface_structure_face(session, resources, canonical, &hits[0], false);
        }
        if self.model.thread_receiver_picking() {
            if kind != TopologyKind::Face || hits.len() != 1 {
                return Err("Select one receiving face".into());
            }
            return self
                .model
                .command_thread_receiver(session, resources, canonical, &hits[0]);
        }
        if self.acquiring_profiles()
            && !self.model.termination_picking()
            && kind == TopologyKind::Face
        {
            let picks = hits
                .iter()
                .map(|hit| {
                    face_profiles::capture_hit(
                        session.document(),
                        session.revision(),
                        canonical,
                        hit,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            face_profiles::ensure_coplanar(&picks)?;
            self.reset_profile_clicks();
            self.selected = None;
            self.whole_sketch = None;
            self.profiles.clear();
            self.profile_faces = picks;
            self.tree_selection.clear();
            self.solid.clear();
            self.advance_model_targets(session, resources, feed, false);
            return Ok(());
        }
        if self.model_interaction_active() || self.has_pending_edits() {
            return Err(
                "The active tool cannot use this selection. Apply or discard it first.".into(),
            );
        }
        self.select_command_hits(hits);
        Ok(())
    }
}

//! Route selections to the active editor using the same scope as its native picker.
use super::*;
use crate::viewport::{Scene, SceneFeed};
use multicad_core::{
    project_file::ProjectResources,
    references::{self, GeometryIntent, Resolution, TopologyKey, TopologyKind},
};
use std::sync::Arc;

impl SketchEditor {
    pub(crate) fn command_flange(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        n: usize,
        flip: bool,
    ) -> Result<(), String> {
        self.model.command_flange(session, resources, n, flip)
    }
    pub(crate) fn command_machining(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        hit: &crate::viewport::Hit,
        at: [f64; 2],
    ) -> Result<(), String> {
        self.model
            .command_locate(session, resources, scene, hit, Some(at))
    }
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
        if let Some(pick) = self.model.screw_connection_picker() {
            if owner != pick.receiver.body {
                return Err("Choose a face on the active receiver".into());
            }
            let canonical = feed.visible().ok_or("Wait for the current model")?;
            return Ok((
                canonical.isolated_source(pick.receiver.producer)?,
                pick.receiver.producer,
            ));
        }
        if let Some(pick) = self.model.profile_connection_picker() {
            let canonical = feed.visible().ok_or("Wait for the current model")?;
            if ![pick.target.occurrence.root, pick.target.member.body].contains(&owner)
                || !canonical.assembly_evaluation().is_some_and(|info| {
                    info.leaves.iter().any(|leaf| {
                        leaf.path == pick.target.occurrence
                            && leaf.component == pick.target.member.body
                    })
                })
            {
                return Err("Choose the active profile member occurrence".into());
            }
            return Ok((
                canonical.isolated_occurrence_source(&pick.target.occurrence)?,
                pick.target.occurrence.root,
            ));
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
        if self.model.alignment_picking() || self.model.machining_pick_active() {
            if hits.len() != 1 {
                return Err("Choose one reference".into());
            }
            return self
                .model
                .command_locate(session, resources, canonical, &hits[0], None);
        }
        if self.model.screw_connection_picker().is_some()
            || self.model.profile_connection_picker().is_some()
            || self.model.panel_or_aid_picking()
        {
            if kind != TopologyKind::Face || hits.len() != 1 {
                return Err("Choose one contact face".into());
            }
            if self.model.screw_connection_picker().is_some() {
                return self.connection_hit(session, resources, canonical, &hits[0]);
            }
            if self.model.profile_connection_picker().is_some() {
                return self
                    .profile_connection_hit(session, resources, canonical, &source, &hits[0]);
            }
            return self
                .model
                .command_contact(session, resources, canonical, &hits[0]);
        }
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

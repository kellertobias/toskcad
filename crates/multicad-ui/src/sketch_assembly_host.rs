//! Assembly tools use the same document, native scene and fixed Inspector lane.
use super::*;
use crate::{
    assembly::{AnchorSide, AssemblyOutcome, AssemblySelection, AssemblyTool, MotionTab},
    viewport::{PickFilter, PickOptions, Scene, SceneFeed, Selection},
};
use std::sync::Arc;

pub(super) struct AnchorView {
    canonical: Arc<Scene>,
    instance: EntityId,
    view: Arc<Scene>,
    camera: Camera,
}
use multicad_core::{
    model::{AlignmentInput, OccurrencePath},
    project_file::{ContentHash, ProjectResources},
    references::{AnchoredFrame, Attachment, GeometryIntent, TopologyKind},
};

pub(super) struct PendingAnchor {
    side: AnchorSide,
    instance: EntityId,
    input: AlignmentInput,
    frames: Vec<AnchoredFrame>,
    document: EntityId,
    revision: u64,
    source: ContentHash,
}
impl SketchEditor {
    pub(super) fn show_saved_motion(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
    ) -> bool {
        use crate::localization::localized_format;
        if !self.assembly.motion_preview() && (self.assembly.active() || self.has_pending_edits()) {
            return false;
        }
        let mut tab = self.assembly.motion_tab;
        let accent = crate::registry::Mode::Motion.color();
        let width = crate::controls::inspector_width(ui);
        ui.spacing_mut().item_spacing.y = 3.;
        ui.horizontal(|ui| {
            let gap = 3.;
            ui.spacing_mut().item_spacing.x = gap;
            ui.spacing_mut().button_padding.x = 2.;
            let size = egui::vec2(((width - 2. * gap) / 3.).floor().max(1.), 28.);
            for (choice, label) in [
                (MotionTab::Joints, localized_format!("Joints", "Gelenke")),
                (MotionTab::Studies, localized_format!("Studies", "Studien")),
                (MotionTab::Poses, localized_format!("Poses", "Posen")),
            ] {
                let active = tab == choice;
                let mut button = egui::Button::new(egui::RichText::new(label).size(12.).strong())
                    .selected(active)
                    .corner_radius(4)
                    .truncate();
                if active {
                    button = button.fill(accent).stroke(egui::Stroke::NONE);
                }
                if ui.add_sized(size, button).clicked() {
                    tab = choice;
                }
            }
        });
        if tab != self.assembly.motion_tab {
            self.close_saved_motion();
            self.assembly.motion_tab = tab;
            ui.ctx().request_repaint();
        }
        ui.add_space(2.);
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()));
        if scene.is_none() {
            ui.small(crate::localization::text(
                "Waiting for the current native model…",
            ));
        }
        let (kind, study, empty) = match tab {
            MotionTab::Joints => {
                if self.assembly.active() {
                    return false;
                }
                if let Err(error) = self
                    .assembly
                    .show_idle_joints(ui, session, resources, scene)
                {
                    self.message = error;
                }
                if !self.assembly.active() {
                    self.assembly_edit_controls(ui, session, resources, feed);
                }
                return true;
            }
            MotionTab::Studies => (
                multicad_core::model::MOTION_STUDY_TYPE,
                true,
                localized_format!(
                    "No saved motion studies.",
                    "Keine gespeicherten Bewegungsstudien."
                ),
            ),
            MotionTab::Poses => (
                multicad_core::model::NAMED_POSE_TYPE,
                false,
                localized_format!("No saved poses.", "Keine gespeicherten Posen."),
            ),
        };
        let mut entries: Vec<_> = session.document().entities()
            .filter(|entity| matches!(&entity.data, EntityData::Extension {definition,..} if definition.type_id == kind))
            .collect();
        entries.sort_by(|a, b| (a.name != "Closed", &a.name).cmp(&(b.name != "Closed", &b.name)));
        let enabled = scene.is_some()
            && self.assembly.has_backend()
            && (!study || self.assembly.has_query_factory());
        if study
            && !self.assembly.active()
            && crate::controls::inspector_action(
                ui,
                localized_format!("New study", "Neue Studie"),
                enabled,
            )
            .clicked()
        {
            if let Err(error) = self.begin_assembly_tool(
                session,
                resources,
                feed,
                AssemblyTool::MotionRange,
                Channel::Ui,
            ) {
                self.message = error;
            }
            ui.ctx().request_repaint();
            return !self.assembly.active();
        }
        if entries.is_empty() {
            ui.small(empty);
            return true;
        }
        let mut selected = None;
        let mut edit = false;
        let active = self.assembly.saved_view();
        let compact = ui.clip_rect().height() < 340.;
        let height = if compact { 24. } else { 28. };
        let rows = if compact { 4. } else { 6. };
        ui.add_enabled_ui(enabled, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.spacing_mut().interact_size.y = height;
            egui::Frame::new()
                .fill(crate::theme::SURFACE)
                .stroke(egui::Stroke::new(1., crate::theme::BORDER))
                .corner_radius(4)
                .inner_margin(2)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("motion-list", study))
                        .max_height(rows * height)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            for entry in entries {
                                let current = active == Some(entry.id);
                                let pen = study && current;
                                ui.push_id(entry.id, |ui| {
                                    ui.horizontal(|ui| {
                                        let width = (ui.available_width()
                                            - if pen { 24. } else { 0. })
                                        .max(1.);
                                        let mut row =
                                            egui::Button::selectable(current, &entry.name)
                                                .right_text(())
                                                .corner_radius(2)
                                                .truncate();
                                        if current {
                                            row = row.fill(accent).stroke(egui::Stroke::NONE);
                                        }
                                        if ui
                                            .add_sized([width, height], row)
                                            .on_hover_text(&entry.name)
                                            .clicked()
                                            && !current
                                        {
                                            selected = Some(entry.id);
                                        }
                                        if pen {
                                            edit = crate::icons::compact_button(
                                                ui,
                                                crate::icons::Icon::Sketch,
                                                &localized_format!(
                                                    "Edit study",
                                                    "Studie bearbeiten"
                                                ),
                                            )
                                            .clicked();
                                        }
                                    });
                                });
                            }
                        });
                });
        });
        if edit && let Err(error) = self.assembly.edit_study(session, resources) {
            self.message = error;
        }
        if let (Some(id), Some(scene)) = (selected, scene) {
            if let Err(error) = self
                .assembly
                .begin_saved_view(session, resources, scene, id, study)
            {
                self.message = error;
            }
            ui.ctx().request_repaint();
        }
        !self.assembly.active()
    }

    pub(crate) fn close_saved_motion(&mut self) {
        if self.assembly.motion_preview() {
            self.assembly.cancel();
        }
    }
    /// Definition members can be reused at several outer placements. Pick their
    /// actual native component mesh in its authored placement, explicitly scoped
    /// as source inspection, so an outer aggregate cannot masquerade as a member.
    pub(super) fn assembly_anchor_scene(
        &mut self,
        session: &Session,
        feed: &SceneFeed,
    ) -> Result<Option<Arc<Scene>>, String> {
        let Some(pick) = self.assembly.anchor_pick() else {
            if let Some(previous) = self.assembly_pick_view.take() {
                self.camera = previous.camera;
                self.fit_requested = false;
            }
            return Ok(None);
        };
        let canonical = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()))
            .ok_or("Wait for current native geometry before picking an anchor")?;
        if !canonical.is_full_model() {
            return Err("Anchor picking requires a current complete native model".into());
        }
        if let Some(cache) = &self.assembly_pick_view
            && cache.instance == pick.instance
            && Arc::ptr_eq(&cache.canonical, canonical)
        {
            return Ok(Some(cache.view.clone()));
        }
        let Some(EntityData::Instance { component, .. }) =
            session.document().get(pick.instance).map(|e| &e.data)
        else {
            return Err("Choose a placed component for this anchor".into());
        };
        let isolated = canonical.isolated_source(*component)?;
        let producer = isolated.instances()[0].geometry;
        let geometry = isolated
            .geometries()
            .get(&producer)
            .ok_or("Current component mesh is unavailable")?
            .clone();
        let pose = multicad_core::model::resolve_instance_pose_with_snapshots(
            session.document(),
            pick.instance,
            session.parameters(),
            session.revision(),
            &canonical.reference_snapshots(),
        )
        .map_err(|e| e.to_string())?;
        let view = Arc::new(
            Scene::new(
                canonical.stamp(),
                vec![geometry],
                vec![crate::viewport::Instance {
                    id: pick.instance,
                    geometry: producer,
                    transform: crate::viewport::Transform::from_rigid_pose(pose)?,
                    color: [145, 173, 195, 255],
                }],
            )?
            .with_source_scope(vec![*component])?,
        );
        self.assembly_pick_view = Some(AnchorView {
            camera: self
                .assembly_pick_view
                .as_ref()
                .map_or(self.camera, |previous| previous.camera),
            canonical: canonical.clone(),
            instance: pick.instance,
            view: view.clone(),
        });
        self.fit_requested = true;
        Ok(Some(view))
    }
    /// Paint the selected clearance result's witnesses, labeled distance and
    /// occurrence outlines; an explicit Fit frames them by moving the camera.
    pub(super) fn assembly_clearance_paint(
        &mut self,
        painter: &egui::Painter,
        rect: Rect,
        session: &Session,
        scene: Option<&Arc<Scene>>,
    ) {
        let marker = scene.and_then(|scene| self.assembly.clearance_marker(session, scene));
        let fit = self.assembly.take_clearance_fit();
        let Some(marker) = marker else {
            return;
        };
        if fit {
            self.camera.fit(&marker.fit_points(), rect);
            painter.ctx().request_repaint();
        }
        marker.paint(
            painter,
            rect,
            self.camera,
            self.assembly.clearance_reveal(),
            self.solid.section.plane(),
        );
    }
    pub fn set_assembly_backend(&mut self, backend: Box<dyn crate::viewport::SceneBackend>) {
        self.assembly.set_backend(backend);
    }
    pub fn has_assembly_backend(&self) -> bool {
        self.assembly.has_backend()
    }
    pub fn set_assembly_query_factory(
        &mut self,
        factory: crate::assembly::AssemblyInspectionBackendFactory,
    ) {
        self.assembly.set_query_factory(factory);
    }
    pub fn has_assembly_query_factory(&self) -> bool {
        self.assembly.has_query_factory()
    }
    pub(super) fn assembly_edit_actions(
        &self,
        document: &Document,
    ) -> Vec<(EntityId, &'static str)> {
        if self.tree_selection.len() != 1 {
            return vec![];
        }
        let id = *self.tree_selection.first().expect("one selected entry");
        let mut actions = Vec::new();
        let component = match document.get(id).map(|e| &e.data) {
            Some(EntityData::Instance { component, .. }) => {
                if let Ok(Some(joint)) = multicad_core::model::joint_driver(document, id) {
                    actions.push((joint, "Edit relationship"));
                }
                *component
            }
            Some(EntityData::Assembly { .. }) => id,
            _ => return actions,
        };
        if matches!(
            document.get(component).map(|e| &e.data),
            Some(EntityData::Assembly { .. })
        ) && multicad_core::symbols::owned_entities(document)
            .is_ok_and(|owned| !owned.contains(&component))
            && document.entities().any(|e| {
                multicad_core::model::read_assembly(document, e.id)
                    .is_ok_and(|source| source.assembly == component)
            })
        {
            actions.push((component, "Edit assembly definition"));
        }
        actions
    }
    fn begin_assembly_edit(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        entity: EntityId,
    ) -> Result<(), String> {
        if !self.modeling_available() {
            return Err("Apply or cancel pending edits before editing the assembly".into());
        }
        self.finish()?;
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()));
        self.assembly
            .begin_existing(session, resources, scene, entity, Channel::Ui)?;
        self.assembly_anchor = None;
        Ok(())
    }
    pub(super) fn assembly_edit_controls(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
    ) {
        for (entity, label) in self.assembly_edit_actions(session.document()) {
            if crate::controls::inspector_action(ui, label, self.modeling_available())
                .on_hover_text(crate::localization::text("Reopen the stored controls; a matching native Preview is required before Apply")).clicked()
                && let Err(error)=self.begin_assembly_edit(session,resources,feed,entity){self.message=error;}
        }
    }
    pub fn begin_assembly_tool(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        tool: AssemblyTool,
        channel: Channel,
    ) -> Result<(), String> {
        if !self.modeling_available() || self.measurement.active() {
            return Err(
                "Apply or cancel the active tool before starting an assembly command".into(),
            );
        }
        if tool == AssemblyTool::Motion {
            self.finish()?;
            self.assembly.motion_tab = MotionTab::Joints;
            return Ok(());
        }
        let document = session.document();
        let selected: std::collections::BTreeSet<_> = self
            .tree_selection
            .iter()
            .copied()
            .chain(self.solid.selected_ids())
            .collect();
        let instances: Vec<_> = selected
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    document.get(*id).map(|e| &e.data),
                    Some(EntityData::Instance { .. })
                )
            })
            .collect();
        let component = selected
            .iter()
            .find_map(|id| match document.get(*id).map(|e| &e.data) {
                Some(EntityData::Part { .. } | EntityData::Assembly { .. }) => Some(*id),
                Some(EntityData::Instance { component, .. }) => Some(*component),
                _ => None,
            });
        let joint = instances.first().and_then(|id| {
            multicad_core::model::joint_driver(document, *id)
                .ok()
                .flatten()
        });
        let pose = selected
            .iter()
            .copied()
            .find(|id| multicad_core::model::read_named_pose(document, *id).is_ok());
        let occurrences = selected
            .iter()
            .filter(|id| {
                matches!(
                    document.get(**id).map(|e| &e.data),
                    Some(EntityData::Part { .. } | EntityData::Instance { .. })
                )
            })
            .map(|id| OccurrencePath {
                root: *id,
                members: vec![],
            })
            .collect();
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(document.id(), session.revision()));
        self.finish()?;
        self.assembly.begin(
            tool,
            session,
            resources,
            scene,
            AssemblySelection {
                component,
                instances,
                joint,
                pose,
                occurrences,
            },
            channel,
        )?;
        self.assembly_anchor = None;
        self.message = crate::localization::localized_format!(
            "{} · choose inputs in the Inspector",
            "{} · Eingaben im Inspektor wählen",
            tool.label()
        );
        Ok(())
    }
    pub(super) fn accept_assembly_outcome(&mut self, outcome: AssemblyOutcome) {
        self.assembly_anchor = None;
        self.tree_scene_stamp = None;
        self.solid.clear();
        match outcome {
            AssemblyOutcome::Applied { selected, label } => {
                self.tree_selection = selected.into_iter().collect();
                self.selected = None;
                self.message = crate::localization::localized_format!(
                    "{label} applied · one undoable source edit",
                    "{label} übernommen · ein rückgängig machbarer Bearbeitungsschritt"
                );
            }
            AssemblyOutcome::Cancelled => {
                self.message = "Assembly tool closed · document unchanged".into()
            }
            AssemblyOutcome::OpenModel => self.prerequisite_model_requested = true,
        }
    }
    pub(super) fn assembly_anchor_controls(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
    ) {
        let valid = self.assembly_anchor.as_ref().is_some_and(|pending| {
            pending.document == session.document().id()
                && pending.revision == session.revision()
                && ContentHash::document(session.document()).ok() == Some(pending.source)
                && self.assembly.anchor_pick().is_some_and(|pick| {
                    pick.instance == pending.instance && pick.side == pending.side
                })
        });
        if !valid {
            self.assembly_anchor = None;
            return;
        }
        let pending = self
            .assembly_anchor
            .as_ref()
            .expect("checked anchor choice");
        ui.strong(crate::localization::text("Choose a face reference frame"));
        ui.small(crate::localization::text("This face has multiple authored origins. Choose one explicitly in component coordinates."));
        let mut chosen = None;
        for (index, frame) in pending.frames.iter().enumerate() {
            let [x, y, z] = frame.frame.origin_mm;
            if ui
                .button(format!("Frame {} · ({x:.2}, {y:.2}, {z:.2}) mm", index + 1))
                .on_hover_text(crate::localization::localized_format!(
                    "Authored frame: {}",
                    "Festgelegtes Koordinatensystem: {}",
                    frame.origin.role
                ))
                .clicked()
            {
                chosen = Some(index);
            }
        }
        if let Some(index) = chosen {
            let pending = self.assembly_anchor.take().expect("shown anchor choice");
            let mut input = pending.input;
            input.intent.attachment = Some(Attachment {
                outward: false,
                anchor: pending.frames[index].origin.clone(),
                offset_mm: [0.; 3],
                angle_rad: 0.,
            });
            if let Some(scene) = feed
                .visible()
                .filter(|_| feed.is_current(session.document().id(), session.revision()))
                && let Err(error) =
                    self.assembly
                        .set_anchor_input(session, resources, scene, pending.side, input)
            {
                self.message = error;
            }
        }
    }
    pub(super) fn assembly_viewport(
        &mut self,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        rect: Rect,
    ) {
        let Some(pick) = self.assembly.anchor_pick() else {
            self.assembly_anchor = None;
            let displayed = self.assembly.display_scene(session, resources).or_else(|| {
                feed.visible()
                    .filter(|_| feed.is_current(session.document().id(), session.revision()))
                    .cloned()
            });
            if let Some(marker) = displayed
                .as_ref()
                .and_then(|scene| self.assembly.clearance_marker(session, scene))
            {
                self.solid.highlight_reference(Some(marker.highlight()));
            }
            return;
        };
        let Some(scene) = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()))
        else {
            return;
        };
        if !scene.is_full_model() {
            return;
        }
        let source_scene = match self.assembly_anchor_scene(session, feed) {
            Ok(Some(scene)) => scene,
            _ => return,
        };
        let hovered = response
            .hover_pos()
            .and_then(|pointer| {
                source_scene.pick_screen_with(
                    self.camera,
                    rect,
                    pointer,
                    PickOptions {
                        filter: PickFilter::Faces,
                        include_hidden: false,
                        section: self.solid.section.plane(),
                    },
                )
            })
            .filter(|hit| hit.instance == pick.instance && hit.key.kind == TopologyKind::Face);
        self.solid
            .highlight_reference(hovered.as_ref().map(|hit| Selection::Face {
                instance: hit.instance,
                ordinal: hit.key.ordinal,
            }));
        if !response.clicked() {
            return;
        }
        let Some(hit) = hovered else {
            self.message =
                "Choose a visible planar face on the selected relationship Instance".into();
            return;
        };
        let Some(EntityData::Instance { component, .. }) =
            session.document().get(pick.instance).map(|e| &e.data)
        else {
            return;
        };
        let local = scene
            .geometry_snapshot(*component)
            .or_else(|| scene.topology_snapshot(*component));
        let result = (|| -> Result<PendingAnchor, String> {
            let local =
                local.ok_or("The current component-local native topology is unavailable")?;
            let element = local
                .elements
                .iter()
                .find(|e| e.key == hit.key)
                .ok_or("The selected source face is unavailable")?;
            if element.frames.is_empty() {
                return Err("Choose a planar face with an authored reference frame".into());
            }
            Ok(PendingAnchor {
                side: pick.side,
                instance: pick.instance,
                input: AlignmentInput {
                    source: *component,
                    intent: GeometryIntent::capture(&local, hit.key)?,
                },
                frames: element.frames.clone(),
                document: session.document().id(),
                revision: session.revision(),
                source: ContentHash::document(session.document())?,
            })
        })();
        match result {
            Ok(mut pending) if pending.frames.len() == 1 => {
                pending.input.intent.attachment = Some(Attachment {
                    outward: false,
                    anchor: pending.frames[0].origin.clone(),
                    offset_mm: [0.; 3],
                    angle_rad: 0.,
                });
                if let Err(error) = self.assembly.set_anchor_input(
                    session,
                    resources,
                    scene,
                    pending.side,
                    pending.input,
                ) {
                    self.message = error;
                }
                self.assembly_anchor = None;
            }
            Ok(pending) => self.assembly_anchor = Some(pending),
            Err(error) => self.message = error,
        }
    }
}

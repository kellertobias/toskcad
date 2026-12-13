use super::clearance_view::ClearanceMarker;
use super::inspection::{AssemblyInspectionBackendFactory, InspectionPanel};
use super::{
    AnchorPick, AnchorSide, AssemblyOutcome, AssemblySelection, AssemblyTool, MotionTab,
    forms::{Form, Operation, RelationshipInputs},
};
use crate::{
    controls, egui,
    inspector_actions::{self, Button, Owner},
    localization::localized_format,
    viewport::{Scene, SceneBackend, SceneStamp, VisibilityFilter},
};
use multicad_core::{
    commands::{Actor, Channel, Prepared, Request, Session, SessionStamp},
    document::{EntityData, EntityId, Mutation},
    model,
    project_file::{ContentHash, ProjectResources},
    references::{self, Resolution},
};
use std::sync::Arc;
struct Scope {
    guard: Prepared,
    source: ContentHash,
    resources: ProjectResources,
    channel: Channel,
}
struct Candidate {
    prepared: Prepared,
    source: ContentHash,
    stamp: SceneStamp,
    version: u64,
    selected: Vec<EntityId>,
    pending: bool,
    scene: Option<Arc<Scene>>,
}
struct Handoff {
    document: EntityId,
    revision: u64,
    resources: ProjectResources,
    scene: Arc<Scene>,
}
#[derive(Default)]
pub struct AssemblyController {
    form: Option<Form>,
    scope: Option<Scope>,
    backend: Option<Box<dyn SceneBackend>>,
    candidate: Option<Candidate>,
    handoff: Option<Handoff>,
    generation: u64,
    error: Option<String>,
    base_scene: Option<Arc<Scene>>,
    query_factory: Option<AssemblyInspectionBackendFactory>,
    inspection: Option<InspectionPanel>,
    motion_inspection: Option<InspectionPanel>,
    show_motion_inspection: bool,
    motion_preview_at: Option<f64>,
    idle_joints: Option<(SessionStamp, Box<Form>)>,
    last_joint_frame: Option<Arc<Scene>>,
    pub(crate) motion_tab: MotionTab,
    saved_view: Option<EntityId>,
}
impl AssemblyController {
    pub fn set_query_factory(&mut self, factory: AssemblyInspectionBackendFactory) {
        if let Some(p) = &mut self.inspection {
            p.invalidate();
        }
        if let Some(p) = &mut self.motion_inspection {
            p.invalidate();
        }
        self.motion_inspection = None;
        self.show_motion_inspection = false;
        self.query_factory = Some(factory);
    }
    pub fn has_query_factory(&self) -> bool {
        self.query_factory.is_some()
    }
    pub fn set_backend(&mut self, backend: Box<dyn SceneBackend>) {
        self.cancel();
        self.backend = Some(backend);
    }
    pub fn has_backend(&self) -> bool {
        self.backend.is_some()
    }
    pub fn active(&self) -> bool {
        self.form.is_some()
    }
    pub fn dirty(&self) -> bool {
        self.editing_study()
            || self.saved_view.is_none() && self.form.as_ref().is_some_and(|f| f.tool.authoring())
    }
    pub fn label(&self) -> &'static str {
        self.form.as_ref().map_or("Assembly", |f| f.tool.label())
    }
    pub(crate) fn inspector_title(&self) -> Option<&'static str> {
        self.form.as_ref().and_then(|form| {
            (self.saved_view.is_none() && form.tool.authoring()).then(|| form.tool.label())
        })
    }
    pub(crate) fn saved_view(&self) -> Option<EntityId> {
        self.saved_view
    }
    pub fn pending(&self) -> bool {
        self.candidate.as_ref().is_some_and(|c| c.pending)
            || self
                .inspection
                .as_ref()
                .is_some_and(|p| p.pending || p.sample_pending())
            || self.motion_preview_at.is_some()
            || self.motion_inspection.as_ref().is_some_and(|p| p.pending)
    }
    pub(crate) fn motion_preview(&self) -> bool {
        self.saved_view.is_some() && !self.editing_study() || self.motion_changes().is_some()
    }

    pub(crate) fn temporary_motion(&self) -> bool {
        self.motion_changes().is_some()
            || (self.saved_view.is_some() && self.inspection.is_some() && !self.editing_study())
    }

    fn editing_study(&self) -> bool {
        self.inspection
            .as_ref()
            .is_some_and(InspectionPanel::editing_study)
    }

    pub(crate) fn edit_study(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Result<(), String> {
        self.current(session, resources)?;
        let entity = self
            .saved_view
            .and_then(|id| session.document().get(id))
            .ok_or("Select a motion study")?;
        self.inspection
            .as_mut()
            .ok_or("Select a motion study")?
            .begin_edit(&entity.name);
        self.error = None;
        Ok(())
    }

    /// Browsing the joint list does not start a tool or block document actions.
    /// Adopt the same controls for native evaluation only on the first edit.
    pub(crate) fn show_idle_joints(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Arc<Scene>>,
    ) -> Result<(), String> {
        if self
            .idle_joints
            .as_ref()
            .is_none_or(|(stamp, _)| *stamp != session.stamp())
        {
            let form = Form::new(AssemblyTool::Motion, session.document(), Default::default())?;
            self.idle_joints = Some((session.stamp(), Box::new(form)));
        }
        controls::inspector_layout(ui);
        let enabled = scene.is_some() && self.has_backend();
        let (_, form) = self.idle_joints.as_mut().expect("current joint controls");
        if !enabled {
            ui.add_enabled_ui(false, |ui| form.show(ui, session));
        } else if form.show(ui, session) {
            let (_, form) = self.idle_joints.take().expect("edited joint controls");
            self.open(session, resources, scene, *form, Channel::Ui)?;
            if self.can_preview(session, resources) {
                self.preview(session, resources, Channel::Ui)?;
            }
            ui.ctx().request_repaint();
        }
        Ok(())
    }

    fn motion_changes(&self) -> Option<bool> {
        match &self.form.as_ref()?.operation {
            Operation::MoveJoints(controls) => Some(controls.has_changes()),
            _ => None,
        }
    }
    pub fn begin(
        &mut self,
        kind: AssemblyTool,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Arc<Scene>>,
        selection: AssemblySelection,
        channel: Channel,
    ) -> Result<(), String> {
        let form = Form::new(kind, session.document(), selection.clone())?;
        self.open(session, resources, scene, form, channel)?;
        if kind == AssemblyTool::Motion {
            self.motion_tab = MotionTab::Joints;
        }
        if matches!(kind, AssemblyTool::Interference | AssemblyTool::MotionRange) {
            let mut panel = InspectionPanel::new(
                kind == AssemblyTool::MotionRange,
                session.document(),
                self.base_scene.as_ref(),
                &selection,
                self.query_factory.as_ref(),
            );
            if kind == AssemblyTool::MotionRange {
                self.motion_tab = MotionTab::Studies;
                panel.begin_new_study(session);
            }
            self.inspection = Some(panel);
        }
        Ok(())
    }
    pub fn begin_existing(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Arc<Scene>>,
        entity: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let form = Form::existing(session.document(), entity)?;
        self.open(session, resources, scene, form, channel)
    }
    pub(crate) fn begin_saved_view(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Arc<Scene>,
        id: EntityId,
        study: bool,
    ) -> Result<(), String> {
        let definition = if study {
            let definition = model::read_saved_motion_study(session.document(), id)?;
            definition.query(session)?;
            Some(definition)
        } else {
            model::read_named_pose(session.document(), id).map_err(|error| error.to_string())?;
            None
        };
        if self.motion_preview() {
            self.cancel();
        }
        self.begin(
            if study {
                AssemblyTool::MotionRange
            } else {
                AssemblyTool::NamedPose
            },
            session,
            resources,
            Some(scene),
            AssemblySelection::default(),
            Channel::Ui,
        )?;
        if let Some(definition) = definition {
            self.inspection
                .as_mut()
                .expect("motion range")
                .seed_study(definition);
        } else {
            let form = self.form.as_mut().expect("named pose");
            form.operation = Operation::ApplyPose(id);
        }
        self.saved_view = Some(id);
        self.motion_tab = if study {
            MotionTab::Studies
        } else {
            MotionTab::Poses
        };
        self.preview(session, resources, Channel::Ui)
    }
    fn open(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Arc<Scene>>,
        form: Form,
        channel: Channel,
    ) -> Result<(), String> {
        if self.active() {
            return Err("Apply or cancel the active assembly tool first".into());
        }
        if (form.tool.authoring() || form.tool == AssemblyTool::Motion) && !self.has_backend() {
            return Err("The native assembly preview provider is unavailable".into());
        }
        let guard = session
            .prepare(Request {
                expected_revision: session.revision(),
                actor: Actor::local(channel),
                label: "Open assembly controls".into(),
                edits: vec![],
            })
            .map_err(|e| e.to_string())?;
        self.scope = Some(Scope {
            guard,
            source: session.source_hash()?,
            resources: resources.clone(),
            channel,
        });
        self.form = Some(form);
        self.candidate = None;
        self.handoff = None;
        self.error = None;
        self.base_scene = scene
            .filter(|s| {
                s.is_full_model()
                    && s.stamp().document == session.document().id()
                    && s.stamp().revision == session.revision()
                    && s.model_evaluation().is_some_and(|i| {
                        Some(i.source_hash) == self.scope.as_ref().map(|s| s.source)
                    })
            })
            .cloned();
        if let Err(error) = self.preserve_placement(session) {
            self.cancel();
            return Err(error);
        }
        Ok(())
    }
    fn current(&self, session: &Session, resources: &ProjectResources) -> Result<(), String> {
        let scope = self.scope.as_ref().ok_or("No assembly tool is active")?;
        session.validate_preview(&scope.guard).map_err(|_| {
            "The source session changed; cancel and reopen this assembly tool".to_string()
        })?;
        if &scope.resources != resources || session.source_hash()? != scope.source {
            return Err(
                "The source or native resources changed; cancel and reopen this assembly tool"
                    .into(),
            );
        }
        Ok(())
    }
    pub fn cancel(&mut self) {
        if let Some(b) = &mut self.backend {
            b.cancel();
        }
        self.form = None;
        self.scope = None;
        self.candidate = None;
        self.handoff = None;
        self.error = None;
        self.base_scene = None;
        if let Some(p) = &mut self.inspection {
            p.invalidate();
        }
        self.inspection = None;
        if let Some(p) = &mut self.motion_inspection {
            p.invalidate();
        }
        self.motion_inspection = None;
        self.show_motion_inspection = false;
        self.motion_preview_at = None;
        self.last_joint_frame = None;
        self.saved_view = None;
    }
    pub fn preview(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.motion_preview_at = None;
        if self.inspection.is_none()
            && self.current(session, resources).is_ok()
            && let Some(form) = &self.form
        {
            if let Some(input) = form.relationship_inputs(session.document()) {
                return Err(input.instruction().into());
            }
            if form.pick.is_some() {
                return Err(
                    "Select a planar face in the viewport or cancel face selection.".into(),
                );
            }
            if let Some(error) = form.local_error(session.document(), false) {
                return Err(error);
            }
        }
        let result = if self.inspection.is_some() {
            self.current(session, resources).and_then(|_| {
                self.inspection
                    .as_mut()
                    .expect("inspection panel")
                    .request(session)
            })
        } else {
            self.request_preview(session, resources, channel)
        };
        if let Err(error) = &result {
            self.error = Some(error.clone());
            self.candidate = None;
        } else {
            self.error = None;
        }
        result
    }

    pub(crate) fn can_preview(&self, session: &Session, resources: &ProjectResources) -> bool {
        !self.pending()
            && self.motion_changes() != Some(false)
            && self.current(session, resources).is_ok()
            && (self.inspection.is_some()
                || self.form.as_ref().is_some_and(|form| {
                    form.pick.is_none()
                        && form.relationship_inputs(session.document()).is_none()
                        && form.local_error(session.document(), false).is_none()
                }))
    }
    fn request_preview(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.current(session, resources)?;
        let form = self.form.as_mut().ok_or("No assembly tool is active")?;
        let prepared = form.prepare(session, Actor::local(channel))?;
        // Select the user's result, rather than also selecting its implementation
        // drivers and every contained member. Single-selection Inspector actions
        // must remain available immediately after Apply.
        let selected = if let Some(pose) = prepared.pose {
            vec![pose]
        } else if !prepared.assemblies.is_empty() {
            prepared.assemblies.clone()
        } else if !prepared.instances.is_empty() {
            prepared.instances.clone()
        } else {
            prepared.joints.clone()
        };
        let source = ContentHash::document(prepared.prepared.document())?;
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("Assembly preview generation limit reached")?;
        let stamp = SceneStamp {
            document: session.document().id(),
            revision: session.revision(),
            generation: self.generation,
        };
        self.backend
            .as_mut()
            .ok_or("The native assembly preview provider is unavailable")?
            .request_evaluation(
                prepared.prepared.document(),
                resources,
                stamp,
                &Default::default(),
            )?;
        self.candidate = Some(Candidate {
            prepared: prepared.prepared,
            source,
            stamp,
            version: form.version,
            selected,
            pending: true,
            scene: None,
        });
        self.error = None;
        Ok(())
    }
    pub fn poll(&mut self, session: &Session, resources: &ProjectResources) {
        if self.active()
            && let Err(error) = self.current(session, resources)
        {
            self.candidate = None;
            self.base_scene = None;
            self.error = Some(error);
            if let Some(p) = &mut self.inspection {
                p.invalidate();
            }
            if let Some(p) = &mut self.motion_inspection {
                p.invalidate();
            }
            self.motion_preview_at = None;
        }
        if self.current(session, resources).is_ok()
            && let Some(p) = &mut self.inspection
        {
            p.poll(session);
            if let Some(backend) = &mut self.backend
                && let Err(error) =
                    p.sync_sample(session, resources, backend.as_mut(), &mut self.generation)
            {
                p.error = Some(error);
            }
        }
        for _ in 0..16 {
            let Some(reply) = self.backend.as_mut().and_then(|b| b.poll()) else {
                break;
            };
            if let Some(p) = &mut self.inspection {
                p.accept_scene(session, reply);
                continue;
            }
            let Some(candidate) = &self.candidate else {
                continue;
            };
            if !candidate.pending || candidate.stamp != reply.stamp {
                continue;
            }
            let result = (|| {
                self.current(session, resources)?;
                let candidate = self.candidate.as_ref().expect("matching candidate");
                session
                    .validate_preview(&candidate.prepared)
                    .map_err(|e| e.to_string())?;
                if self.form.as_ref().map(|f| f.version) != Some(candidate.version) {
                    return Err("Assembly inputs changed; preview them again".into());
                }
                let scene = reply.result?;
                if !scene.is_full_model()
                    || scene.stamp() != candidate.stamp
                    || !scene
                        .model_evaluation()
                        .is_some_and(|i| i.source_hash == candidate.source)
                {
                    return Err("Assembly Apply requires a complete native evaluation of these exact candidate inputs".into());
                }
                super::proof::validate(
                    candidate.prepared.document(),
                    candidate.stamp.revision,
                    &scene,
                )?;
                VisibilityFilter::default().apply(
                    &scene,
                    candidate.prepared.document(),
                    candidate.stamp.revision,
                )
            })();
            let candidate = self.candidate.as_mut().expect("matching candidate");
            candidate.pending = false;
            match result {
                Ok(scene) => {
                    candidate.scene = Some(scene);
                    self.error = None;
                }
                Err(error) => {
                    candidate.scene = None;
                    self.error = Some(error);
                }
            }
        }
        let current_ready = self.current(session, resources).is_ok();
        let candidate_ready = self.candidate_ready(session, resources);
        let original_pose = self.motion_changes() == Some(false);
        if current_ready && let Some(panel) = &mut self.motion_inspection {
            if candidate_ready && let Some(candidate) = &self.candidate {
                panel.poll_for(session, candidate.prepared.document());
            } else if original_pose {
                panel.poll(session);
            }
        }
    }
    pub fn can_apply(&self, session: &Session, resources: &ProjectResources) -> bool {
        if self.editing_study() {
            return !self.pending()
                && self.current(session, resources).is_ok()
                && self
                    .inspection
                    .as_ref()
                    .is_some_and(|p| p.study_inputs_ready(session.document()));
        }
        let restoring_pose = self
            .form
            .as_ref()
            .is_some_and(|f| matches!(f.operation, Operation::ApplyPose(_)));
        (self.dirty() || restoring_pose) && self.candidate_ready(session, resources)
    }
    fn candidate_ready(&self, session: &Session, resources: &ProjectResources) -> bool {
        self.form.as_ref().is_some_and(|f| f.pick.is_none())
            && self.current(session, resources).is_ok()
            && self.error.is_none()
            && self.candidate.as_ref().is_some_and(|c| {
                !c.pending
                    && c.scene.is_some()
                    && self.form.as_ref().is_some_and(|f| f.version == c.version)
                    && session.validate_preview(&c.prepared).is_ok()
            })
    }
    pub fn apply(
        &mut self,
        session: &mut Session,
        resources: &ProjectResources,
    ) -> Result<AssemblyOutcome, String> {
        self.current(session, resources)?;
        if !self.can_apply(session, resources) {
            return Err(
                "Wait for a successful native preview of the current assembly inputs".into(),
            );
        }
        if self.editing_study() {
            let entity = self
                .inspection
                .as_ref()
                .expect("study editor")
                .study_entity(session, self.saved_view)?;
            let id = entity.id;
            let (label, edit) = if self.saved_view.is_some() {
                ("Edit motion study", Mutation::Replace(entity))
            } else {
                ("Create motion study", Mutation::Insert(entity))
            };
            session
                .apply(Request {
                    expected_revision: session.revision(),
                    actor: Actor::local(self.scope.as_ref().expect("active study").channel),
                    label: label.into(),
                    edits: vec![edit],
                })
                .map_err(|error| error.to_string())?;
            self.cancel();
            return Ok(AssemblyOutcome::Applied {
                selected: vec![id],
                label: "Motion study",
            });
        }
        let candidate = self.candidate.take().expect("checked candidate");
        if ContentHash::document(candidate.prepared.document())? != candidate.source {
            return Err("Assembly candidate content changed; preview again".into());
        }
        let label = self.label();
        let scene = candidate.scene.expect("checked native scene");
        session
            .commit(candidate.prepared)
            .map_err(|e| e.to_string())?;
        self.cancel();
        self.handoff = Some(Handoff {
            document: session.document().id(),
            revision: session.revision(),
            resources: resources.clone(),
            scene,
        });
        Ok(AssemblyOutcome::Applied {
            selected: candidate.selected,
            label,
        })
    }
    pub fn display_scene(
        &self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<Arc<Scene>> {
        if self.current(session, resources).is_ok()
            && let Some(scene) = self
                .inspection
                .as_ref()
                .and_then(|p| p.display_scene(session))
        {
            return Some(scene);
        }
        if self.candidate_ready(session, resources) {
            return self.candidate.as_ref().and_then(|c| c.scene.clone());
        }
        if self.last_joint_frame.is_some()
            && self.pending()
            && self.current(session, resources).is_ok()
        {
            return self.last_joint_frame.clone();
        }
        self.handoff
            .as_ref()
            .filter(|h| {
                h.document == session.document().id()
                    && h.revision == session.revision()
                    && &h.resources == resources
            })
            .map(|h| h.scene.clone())
    }
    pub fn take_handoff(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<Arc<Scene>> {
        let scene = self.display_scene(session, resources);
        self.handoff = None;
        scene
    }
    pub fn canonical_ready(&mut self, session: &Session) {
        if self.handoff.as_ref().is_some_and(|h| {
            h.document == session.document().id() && h.revision <= session.revision()
        }) {
            self.handoff = None;
        }
    }
    pub fn anchor_pick(&self) -> Option<AnchorPick> {
        self.form.as_ref()?.anchor_pick()
    }
    pub fn set_anchor_input(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        side: AnchorSide,
        input: model::AlignmentInput,
    ) -> Result<(), String> {
        self.current(session, resources)?;
        let pick = self
            .anchor_pick()
            .filter(|p| p.side == side)
            .ok_or("Select an anchor lane before picking a native frame")?;
        let Some(EntityData::Instance { component, .. }) =
            session.document().get(pick.instance).map(|e| &e.data)
        else {
            return Err("The chosen occurrence is missing".into());
        };
        if *component != input.source
            || !scene.is_full_model()
            || scene.stamp().document != session.document().id()
            || scene.stamp().revision != session.revision()
            || scene
                .model_evaluation()
                .is_none_or(|i| Some(i.source_hash) != self.scope.as_ref().map(|s| s.source))
        {
            return Err(
                "Choose a current component-local native frame on the indicated occurrence".into(),
            );
        }
        let snapshots = scene.reference_snapshots();
        let snapshot = snapshots
            .get(&input.source)
            .ok_or("The component's local native topology is unavailable")?;
        if input.intent.attachment.is_none()
            || !matches!(
                references::resolve(&input.intent, snapshot, session.revision()),
                Resolution::Resolved { frame: Some(_), .. }
            )
        {
            return Err("Choose an explicitly named, resolvable native frame".into());
        }
        let form = self.form.as_mut().expect("active form");
        let Operation::Joint(request) = &mut form.operation else {
            return Err("No relationship is being edited".into());
        };
        let anchor = match side {
            AnchorSide::Moving => &mut request.parameters.moving,
            AnchorSide::Target => &mut request.parameters.target,
        };
        if let model::JointAnchor::Geometry { reference } = anchor {
            request.references.retain(|r| r.intent.id != *reference);
        }
        *anchor = model::JointAnchor::Geometry {
            reference: input.intent.id,
        };
        request.references.push(input);
        form.pick = None;
        form.changed();
        self.candidate = None;
        self.error = None;
        Ok(())
    }
    fn preserve_placement(&mut self, session: &Session) -> Result<(), String> {
        let Some(form) = &mut self.form else {
            return Ok(());
        };
        if !form.preserve_placement {
            return Ok(());
        }
        form.preserve_placement = false;
        let Operation::Joint(request) = &mut form.operation else {
            return Ok(());
        };
        if request.owner.is_nil() {
            return Ok(());
        }
        let snapshots = self
            .base_scene
            .as_ref()
            .map(|s| s.reference_snapshots())
            .unwrap_or_default();
        let moving = model::resolve_instance_pose_with_snapshots(
            session.document(),
            request.owner,
            session.parameters(),
            session.revision(),
            &snapshots,
        )
        .map_err(|e| e.to_string())?;
        let parent = request
            .parameters
            .parent
            .map(|id| {
                model::resolve_instance_pose_with_snapshots(
                    session.document(),
                    id,
                    session.parameters(),
                    session.revision(),
                    &snapshots,
                )
            })
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let local = moving
            .then(parent.inverse().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        request.parameters.moving = Default::default();
        request.parameters.target = model::JointAnchor::Frame {
            frame: Box::new(model::PrimitiveFrame {
                origin: local.translation_mm.map(model::length),
                u: local.vector([1., 0., 0.]),
                v: local.vector([0., 1., 0.]),
            }),
        };
        request.references.clear();
        form.fields.reset();
        Ok(())
    }
    /// Viewport evidence of the selected Interference/Clearance result, only
    /// when `scene` is the complete model the result was evaluated against.
    pub fn clearance_marker(&self, session: &Session, scene: &Scene) -> Option<ClearanceMarker> {
        if let Some(panel) = &self.inspection {
            return panel.marker(session, scene)?.ok();
        }
        let panel = self.motion_inspection.as_ref()?;
        if let Some(candidate) = self.candidate.as_ref().filter(|c| c.stamp == scene.stamp()) {
            return panel
                .marker_for(session, candidate.prepared.document(), scene)?
                .ok();
        }
        panel.marker(session, scene)?.ok()
    }
    /// Consume an explicit Fit result request (camera framing only).
    pub fn take_clearance_fit(&mut self) -> bool {
        self.inspection.as_mut().is_some_and(|p| p.take_fit())
            || self
                .motion_inspection
                .as_mut()
                .is_some_and(|p| p.take_fit())
    }
    pub fn clearance_reveal(&self) -> bool {
        self.inspection.as_ref().is_some_and(|p| p.reveal())
            || self.motion_inspection.as_ref().is_some_and(|p| p.reveal())
    }

    fn show_motion_check(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
    ) {
        let candidate_ready = self.candidate_ready(session, resources);
        let current_pose =
            self.motion_changes() == Some(false) && self.current(session, resources).is_ok();
        let Some(panel) = &mut self.motion_inspection else {
            return;
        };
        let staged = self.candidate.as_ref().filter(|_| candidate_ready);
        let (document, scene) = if let Some(candidate) = staged {
            (candidate.prepared.document(), candidate.scene.as_ref())
        } else {
            (
                session.document(),
                self.base_scene.as_ref().filter(|_| current_pose),
            )
        };
        panel.show_for(ui, session, document, scene);
        if scene.is_none() {
            controls::form_instruction(
                ui,
                &localized_format!(
                    "Wait for the native pose preview before checking interference.",
                    "Warte auf die native Vorschau der Pose, bevor du auf Kollisionen prüfst."
                ),
            );
        }
        if ui
            .add_enabled(
                scene.is_some() && panel.has_pairs() && !panel.pending,
                egui::Button::new(if staged.is_some() {
                    localized_format!("Check staged pose", "Vorgemerkte Pose prüfen")
                } else {
                    localized_format!("Check current pose", "Aktuelle Pose prüfen")
                }),
            )
            .clicked()
        {
            panel.error = panel.request_for(session, document).err();
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        resources: &ProjectResources,
    ) -> Result<Option<AssemblyOutcome>, String> {
        let empty_relationship = self.form.as_ref().is_some_and(|form| {
            form.relationship_inputs(session.document())
                == Some(RelationshipInputs::NoPlacedOccurrence)
        });
        let can_open_model = empty_relationship
            && self
                .form
                .as_ref()
                .is_some_and(|form| !form.editing && form.version == 0)
            && self.current(session, resources).is_ok();
        let motion = self.motion_changes().is_some();
        let Some(form) = &mut self.form else {
            return Ok(None);
        };
        crate::controls::inspector_layout(ui);
        if self.saved_view.is_some()
            && self
                .inspection
                .as_ref()
                .is_some_and(InspectionPanel::editing_study)
        {
            ui.strong(localized_format!("Edit study", "Studie bearbeiten"));
        } else if self.saved_view.is_none() && !motion {
            crate::controls::inspector_tool_label(ui, form.tool.label());
        }
        let changed = if empty_relationship {
            crate::controls::form_instruction(
                ui,
                RelationshipInputs::NoPlacedOccurrence.instruction(),
            );
            if can_open_model
                && ui
                    .button(crate::localization::text("Go to Model"))
                    .clicked()
            {
                self.cancel();
                return Ok(Some(AssemblyOutcome::OpenModel));
            }
            false
        } else if self.saved_view.is_some() && self.inspection.is_none() {
            ui.small(crate::localization::text(
                "Preview of the saved joint coordinates.",
            ));
            false
        } else if self.show_motion_inspection {
            false
        } else {
            form.show(ui, session)
        };
        if changed {
            if motion
                && let Some(candidate) = &self.candidate
                && candidate.scene.is_some()
            {
                self.last_joint_frame = candidate.scene.clone();
            }
            self.candidate = None;
            self.error = None;
            if let Some(panel) = &mut self.motion_inspection {
                panel.invalidate();
            }
            if motion {
                if self.motion_changes() == Some(true) {
                    self.motion_preview_at
                        .get_or_insert_with(|| ui.input(|input| input.time + 0.12));
                } else {
                    self.motion_preview_at = None;
                    self.last_joint_frame = None;
                }
            }
        }
        self.preserve_placement(session)?;
        if motion {
            let label = if self.show_motion_inspection {
                localized_format!("Back to joint sliders", "Zurück zu den Gelenkreglern")
            } else {
                crate::localization::text("Interference / Clearance").into()
            };
            if crate::controls::inspector_action(ui, label, self.has_query_factory()).clicked() {
                self.show_motion_inspection = !self.show_motion_inspection;
                if self.show_motion_inspection && self.motion_inspection.is_none() {
                    self.motion_inspection = Some(InspectionPanel::new(
                        false,
                        session.document(),
                        self.candidate
                            .as_ref()
                            .and_then(|candidate| candidate.scene.as_ref())
                            .or(self.base_scene.as_ref()),
                        &AssemblySelection::default(),
                        self.query_factory.as_ref(),
                    ));
                }
            }
        }
        if self.show_motion_inspection {
            self.show_motion_check(ui, session, resources);
        }
        if let Some(at) = self.motion_preview_at {
            let remaining = at - ui.input(|input| input.time);
            if remaining > 0. {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
            } else {
                self.motion_preview_at = None;
                if self.can_preview(session, resources) {
                    let channel = self
                        .scope
                        .as_ref()
                        .map_or(Channel::Ui, |scope| scope.channel);
                    let _ = self.preview(session, resources, channel);
                }
            }
        }
        if let Some(p) = &mut self.inspection {
            ui.push_id(self.saved_view, |ui| {
                p.show(ui, session, self.base_scene.as_ref())
            });
        }
        if let Some(error) = &self.error {
            let error = crate::localization::feedback(error);
            let error = if self
                .candidate
                .as_ref()
                .is_some_and(|candidate| !candidate.pending && candidate.scene.is_none())
            {
                crate::localization::localized_format!(
                    "Native preview failed · {error}",
                    "Native Vorschau fehlgeschlagen · {error}"
                )
            } else {
                error
            };
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        } else if let Some(error) = self
            .form
            .as_ref()
            .and_then(|form| form.local_error(session.document(), true))
        {
            ui.colored_label(egui::Color32::LIGHT_RED, error);
        } else if !motion && self.candidate_ready(session, resources) {
            ui.label(crate::localization::text("Native preview ready"));
        }
        if self.temporary_motion() {
            if inspector_actions::close_preview(
                ui,
                Owner::Assembly,
                self.pending().then_some("Checking native assembly…"),
            ) {
                self.cancel();
                return Ok(Some(AssemblyOutcome::Cancelled));
            }
            return Ok(None);
        }
        let authoring = self.dirty();
        let actions = inspector_actions::row_with_progress(
            ui,
            Owner::Assembly,
            ((authoring && self.saved_view.is_none()) || self.inspection.is_some()).then(|| {
                Button::new(
                    "Preview",
                    self.can_preview(session, resources),
                    "Check the current candidate using the native geometry engine",
                )
            }),
            Button::new(
                crate::localization::text("Apply"),
                self.can_apply(session, resources),
                "Commit this checked assembly transaction",
            ),
            Button::new(
                crate::localization::text("Cancel"),
                true,
                "Close these controls and discard uncommitted edits",
            ),
            self.pending().then_some("Checking native assembly…"),
        );
        if actions.cancel {
            self.cancel();
            return Ok(Some(AssemblyOutcome::Cancelled));
        }
        if actions.preview {
            let channel = self.scope.as_ref().map_or(Channel::Ui, |s| s.channel);
            self.preview(session, resources, channel)?;
        }
        if actions.apply {
            return self.apply(session, resources).map(Some);
        }
        Ok(None)
    }
}
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(test)]
#[path = "native_tests.rs"]
mod native_tests;

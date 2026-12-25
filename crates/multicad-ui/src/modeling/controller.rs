//! A candidate evaluation lane, separate from canonical display publication.
use super::{
    ExtrudeCapabilities, ExtrudePanel, FormStamp, ModelRequest, ModelingTool, PreviewState,
    advanced::AdvancedPanel,
    alignment_panel::AlignmentPanel,
    boolean::BooleanPanel,
    boolean_edit::BooleanEditPanel,
    edge_treatment::EdgeTreatmentPanel,
    extrude_operation::{BooleanIdentities, CutDiscovery, OperationControls},
    form::{ModelEvent, ModelForm, ToolProof},
    gear::GearPanel,
    group_edit::GroupEditPanel,
    mechanical_part::MechanicalPartPanel,
    names::GeneratedNames,
    placement::PlacementPanel,
    primitive::PrimitivePanel,
    revolve::RevolvePanel,
    scaling::ScalePanel,
    split::SplitPanel,
    thread::ThreadPanel,
};
use crate::{
    egui,
    viewport::{Scene, SceneBackend, SceneStamp, SectionPlane, VisibilityFilter},
};
#[cfg(test)]
use multicad_core::commands::Request;
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session, SessionStamp},
    document::{Document, EntityData, EntityId},
    model::{
        self, CreatedBody, ExtrudeRequest, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest,
        RevolveRequest, length,
    },
    project_file::{ContentHash, ProjectResources},
    sketch_regions::RegionIntent,
};
use proof::SceneProof;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) struct MemberPlacementReferences {
    pub geometry_snap: bool,
    pub section: Option<SectionPlane>,
    pub sketch_snap: Option<super::SnapPoint>,
    pub excluded_part: Option<EntityId>,
}

struct Scope {
    /// Read-only source context remains bound to its originating session.
    session: SessionStamp,
    source: ContentHash,
    resources: ProjectResources,
    channel: Channel,
    execution: Execution,
    adoption: Option<multicad_core::model::ExtrudeGroupDraft>,
}
#[derive(Clone, Copy)]
enum Execution {
    Create,
    Edit { feature: EntityId },
    EditGroup { group: EntityId },
    LegacyExtrusion { feature: EntityId, group: EntityId },
}
struct Candidate {
    prepared: Prepared,
    architecture_levels: std::sync::OnceLock<crate::architecture_view::Levels>,
    connection_entry_stations: std::sync::OnceLock<BTreeMap<EntityId, f64>>,
    profile_hardware_view: std::sync::OnceLock<Option<Arc<Scene>>>,
    content: ContentHash,
    form: FormStamp,
    stamp: SceneStamp,
    outputs: Vec<CreatedBody>,
    instances: Vec<EntityId>,
    placement: bool,
    tools: Vec<ToolProof>,
    proof: SceneProof,
    pending: bool,
    scene: Option<Arc<Scene>>,
    evaluated_scene: Option<Arc<Scene>>,
    requires_info: bool,
    /// An FDM aid feature whose native placement review gates Apply.
    aid: Option<EntityId>,
    /// Why a ready preview still cannot be applied.
    blocked: Option<String>,
}
impl Candidate {
    fn profile_hardware_view(&self) -> Option<&Arc<Scene>> {
        self.profile_hardware_view
            .get_or_init(|| {
                let scene = self.scene.as_ref()?;
                let bodies = self.outputs.iter().map(|output| output.body).collect();
                self.outputs
                    .iter()
                    .all(|output| {
                        scene.instances().iter().any(|instance| {
                            instance.id == output.body && instance.geometry == output.feature
                        })
                    })
                    .then(|| scene.presentation_subset(&bodies).ok())
                    .flatten()
            })
            .as_ref()
    }
}
struct Discovery {
    cut: CutDiscovery,
    form: FormStamp,
    stamp: SceneStamp,
    channel: Channel,
}
struct CutFallback {
    form: FormStamp,
    channel: Channel,
    extrusion: ExtrudeRequest,
}
struct Handoff {
    document: EntityId,
    revision: u64,
    resources: ProjectResources,
    scene: Arc<Scene>,
    evaluated_scene: Arc<Scene>,
    architecture_levels: std::sync::OnceLock<crate::architecture_view::Levels>,
}
/// A world face plane: a point on it and its unit normal.
type FacePlane = ([f64; 3], [f64; 3]);
#[derive(Default)]
pub struct ModelToolController {
    pub(crate) submodel: Option<EntityId>,
    architecture_level: Option<Option<EntityId>>,
    form: Option<ModelForm>,
    stock_editor: Option<(
        crate::materials::ToolStock,
        Box<crate::materials::LibraryEditor>,
    )>,
    advanced_context: Option<advanced::AdvancedContext>,
    backend: Option<Box<dyn SceneBackend>>,
    scope: Option<Scope>,
    candidate: Option<Candidate>,
    auto_preview: Option<(FormStamp, f64)>,
    observed_preview_form: Option<FormStamp>,
    keyboard_confirm: Option<FormStamp>,
    preparation: preparation::Lane,
    discovery: Option<Discovery>,
    /// The automatic Cut preview that may fall back to New body (CAD-404).
    cut_fallback: Option<CutFallback>,
    surface_inspection: Option<surface_structure::SurfaceInspection>,
    operations: Option<OperationControls>,
    identities: BooleanIdentities,
    handoff: Option<Handoff>,
    generation: u64,
    error: Option<String>,
    /// Floor-grid spacing the viewport displays at the current zoom; the
    /// shared drag-snap step for dimension handles (CAD-402, CAD-403).
    drag_grid_mm: Option<f64>,
    /// World face planes (point, unit normal) of the current canonical
    /// scene, cached by its stamp, for geometry drag targets (CAD-403).
    drag_planes: Option<(SceneStamp, Arc<Vec<FacePlane>>)>,
    context_valid: bool,
    context_attempt: Option<SceneStamp>,
    context_notice: Option<String>,
    placement_interaction: super::gizmo::Interaction,
    sheet_bend_interaction: super::sheet_bend::BendInteraction,
    gear_placement: gear_placement::GearPlacement,
    scale_interaction: super::scale_gizmo::Interaction,
    scale_host_basis: Option<super::GizmoBasis>,
    operation: operation_interaction::OperationState,
    boolean_preset: Option<multicad_core::model::Operation>,
    fence_type: Option<EntityId>,
    connection_entries: Arc<Vec<crate::library::LibraryEntry>>,
}
pub enum ModelToolOutcome {
    Applied(Vec<CreatedBody>),
    Placed {
        parts: Vec<CreatedBody>,
        instances: Vec<EntityId>,
    },
    Cancelled,
    StartFlangeSketch {
        target: EntityId,
        body: EntityId,
    },
}
/// Settings a repeated Model tool starts with (CAD-413). Tools without an
/// entry restart from their defaults with the current selection.
#[derive(Clone, Debug)]
pub(crate) enum ToolSettings {
    EdgeTreatment(super::edge_treatment::EdgeTreatmentSettings),
}
impl ModelToolController {
    /// The active Fillet / Chamfer form's size field text.
    #[cfg(test)]
    pub(crate) fn edge_treatment_size_text(&self) -> Option<String> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(panel)) => Some(panel.size_text().to_owned()),
            _ => None,
        }
    }
    /// A handle drag or viewport pick is in progress (CAD-413).
    pub(crate) fn gesture_active(&self) -> bool {
        self.transform_dragging()
            || self.placement_point_picking()
            || self.panel_point_picking()
            || self.thread_receiver_picking()
            || self.loft_profile_picking()
            || self.sheet_sketch_reference_picking()
    }
    /// The active form's repeatable settings, if it has any.
    pub(crate) fn tool_settings(&self) -> Option<ToolSettings> {
        match &self.form {
            Some(ModelForm::EdgeTreatment(panel)) if !self.editing() => {
                Some(ToolSettings::EdgeTreatment(panel.settings()))
            }
            _ => None,
        }
    }
    /// Apply a previous run's settings to the matching active form.
    pub(crate) fn restore_tool_settings(&mut self, settings: &ToolSettings) -> bool {
        match (&mut self.form, settings) {
            (Some(ModelForm::EdgeTreatment(panel)), ToolSettings::EdgeTreatment(settings)) => {
                panel.restore(settings);
                true
            }
            _ => false,
        }
    }
    pub fn set_architecture_level(&mut self, level: Option<EntityId>) {
        self.architecture_level = Some(level);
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
    pub(crate) fn frame_active(&self) -> bool {
        matches!(self.form, Some(ModelForm::Frame(_)))
    }
    pub(crate) fn primitive_form_active(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Primitive(_)))
    }
    pub(crate) fn inspector_title(&self) -> Option<&'static str> {
        if let Some((kind, _)) = &self.stock_editor {
            Some(kind.label().trim_end_matches('…'))
        } else {
            self.form.as_ref().map(ModelForm::inspector_title)
        }
    }
    pub fn label(&self) -> &'static str {
        if let Some(form @ ModelForm::Sheet(_)) = &self.form {
            return form.label();
        }
        match self.scope.as_ref().map(|scope| scope.execution) {
            Some(Execution::EditGroup { .. }) => "Extrusion operation edit",
            Some(Execution::Edit { .. }) => "Feature edit",
            Some(Execution::LegacyExtrusion { .. }) => "Extrusion edit",
            _ => self.form.as_ref().map_or("Modeling", ModelForm::label),
        }
    }
    pub fn editing(&self) -> bool {
        self.scope.as_ref().is_some_and(|scope| {
            matches!(
                scope.execution,
                Execution::Edit { .. }
                    | Execution::EditGroup { .. }
                    | Execution::LegacyExtrusion { .. }
            )
        })
    }
    /// Find the generator owning a selected assembly, member, recipe or occurrence.
    pub fn gear_pair_for(
        document: &multicad_core::document::Document,
        id: EntityId,
    ) -> Option<EntityId> {
        let component = match document.get(id).map(|e| &e.data) {
            Some(EntityData::Instance { component, .. }) => Some(*component),
            _ => None,
        };
        let mut matches = document.entities().filter_map(|entity| {
            let pair = multicad_core::model::read_gear_pair(document, entity.id).ok()?;
            let owned = entity.id == id
                || pair.outputs.assembly == id
                || component == Some(pair.outputs.assembly)
                || pair.outputs.instances.contains(&id)
                || pair.outputs.joints.contains(&id)
                || pair.parameters.gears.contains(&id)
                || pair.parameters.gears.iter().any(|feature| {
                    multicad_core::model::read_gear(document, *feature).is_ok_and(|gear| {
                        gear.output.body == id || Some(gear.output.body) == component
                    })
                });
            owned.then_some(entity.id)
        });
        let first = matches.next()?;
        matches.next().is_none().then_some(first)
    }
    pub(crate) fn joint_action_label(document: &Document, joint: EntityId) -> Option<String> {
        let saved = model::read_panel_joint(document, joint).ok()?;
        if saved.generated_by.is_some() {
            return None;
        }
        use crate::localization::localized_format;
        Some(
            if saved
                .pairs
                .iter()
                .any(|&pair| model::panel_batten_pair(document, pair).is_some())
            {
                localized_format!("Inspect Joint", "Verbindung prüfen")
            } else {
                localized_format!("Edit Joint", "Verbindung bearbeiten")
            },
        )
    }

    pub fn editable(document: &multicad_core::document::Document, feature: EntityId) -> bool {
        if multicad_core::model::profile_connection_for(document, feature).is_some()
            || Self::screw_connection_for(document, feature).is_some()
        {
            return true;
        }
        if multicad_core::model::wood_box_owner(document, feature).is_some() {
            return true;
        }
        if model::read_panel_joint(document, feature)
            .is_ok_and(|joint| joint.generated_by.is_none())
        {
            return true;
        }
        if multicad_core::model::compound_cutout_source(document, feature).is_some() {
            return true;
        }
        if !matches!(
            document.get(feature).map(|e| &e.data),
            Some(EntityData::Feature {
                suppressed: true,
                ..
            })
        ) && super::fence::fence_target(document, feature).is_some()
        {
            return true;
        }
        if !matches!(
            document.get(feature).map(|entity| &entity.data),
            Some(
                EntityData::Feature {
                    suppressed: false,
                    ..
                } | EntityData::Extension { .. }
            )
        ) {
            return false;
        }

        if super::AdvancedCommand::editable(document, feature)
            || super::EdgeTreatmentCommand::editable(document, feature)
            || super::ScaleCommand::editable(document, feature)
            || super::PlacementCommand::editable(document, feature)
            || model::read_surface_extrude(document, feature).is_ok()
            || multicad_core::model::read_surface_structure(document, feature).is_ok()
            || multicad_core::model::read_alignment(document, feature).is_ok()
            || multicad_core::model::read_instance_alignment(document, feature).is_ok()
            || multicad_core::model::read_thread(document, feature).is_ok()
            || multicad_core::model::read_gear(document, feature).is_ok()
            || multicad_core::model::read_mechanical_part(document, feature).is_ok()
            || multicad_core::model::read_gear_pair(document, feature).is_ok()
        {
            return true;
        }
        if let Ok(aid) = multicad_core::model::read_aid(document, feature) {
            return aid.shape.kind() != multicad_core::model::AidKind::Tab;
        }
        matches!(document.get(feature).map(|entity|&entity.data),Some(EntityData::Feature{definition,suppressed:false,..}) if matches!(definition.type_id.as_str(),multicad_core::model::EXTRUDE_TYPE|multicad_core::model::PRIMITIVE_TYPE|multicad_core::model::REVOLVE_TYPE|multicad_core::model::BOOLEAN_TYPE|multicad_core::model::WALL_TYPE|multicad_core::model::SLAB_TYPE|multicad_core::model::STAIR_TYPE|multicad_core::model::STRUCTURAL_TYPE|multicad_core::model::CURTAIN_TYPE|multicad_core::model::PAVING_TYPE|multicad_core::model::CEILING_TYPE|multicad_core::model::ROOF_TYPE|multicad_core::model::PANEL_TYPE|multicad_core::model::PANEL_JOINT_CUT_TYPE|multicad_core::model::MACHINING_CUT_TYPE|multicad_core::model::LOOSE_TENON_TYPE|multicad_core::model::MEMBER_TYPE|multicad_core::model::SHEET_TYPE))
    }
    pub(crate) fn limit_panel_edit_to_placement(&mut self) {
        if let Some(ModelForm::Cabinet(form)) = &mut self.form {
            form.limit_to_placement();
        }
    }

    pub fn begin_existing(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feature: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        use multicad_core::model;
        let document = session.document();
        if let Some(connection) = multicad_core::model::profile_connection_for(document, feature) {
            let request = model::read_profile_connection_request(document, connection)
                .map_err(|error| error.to_string())?;
            let panel =
                super::profile_connection::ProfileConnectionPanel::existing(document, request)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::ProfileConnection(Box::new(panel)),
            );
        }
        if let Some(connection) = Self::screw_connection_for(document, feature) {
            let mut panel =
                super::screw_connection::ScrewConnectionPanel::existing(document, connection)?;
            panel.set_entries(self.connection_entries.clone());
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::ScrewConnection(Box::new(panel)),
            );
        }
        if !Self::editable(document, feature) {
            return Err(
                "Choose a supported, unsuppressed applied feature or owned placement driver".into(),
            );
        }
        if let Ok(request) = model::read_surface_extrude(document, feature) {
            let panel = ExtrudePanel::existing_surface(request)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Extrude(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if let Ok(request) = model::read_surface_structure(document, feature) {
            let panel = super::surface_structure::SurfaceStructurePanel::existing(request)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::SurfaceStructure(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if let Some(source) = model::wood_box_owner(document, feature) {
            let panel = super::wood_box::WoodBoxPanel::existing(document, source)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::WoodBox(Box::new(panel)),
            );
        }
        if let Some(source) = model::compound_cutout_source(document, feature) {
            let panel = super::compound_cutout::CompoundCutoutPanel::existing(document, source)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::CompoundCutout(Box::new(panel)),
            );
        }
        if let Some(run) = model::modeled_fence_for_assembly(document, feature).or_else(|| {
            model::read_modeled_fence(document, feature)
                .ok()
                .map(|_| feature)
        }) {
            let panel = super::fence::FencePanel::existing_modeled(session, run)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Fence(Box::new(panel)),
            );
        }
        if let Some(run) = super::fence::FencePanel::target(document, feature) {
            let panel = super::fence::FencePanel::existing(session, run)?;
            self.fence_type = Some(panel.preferred_type());
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Fence(Box::new(panel)),
            );
        }
        let cabinet_owner = model::read_panel_joint_cut(document, feature)
            .ok()
            .and_then(|c| model::read_panel_joint(document, c.joint).ok())
            .and_then(|j| j.generated_by)
            .or_else(|| {
                model::read_loose_tenon(document, feature)
                    .ok()
                    .and_then(|t| model::read_panel_joint(document, t.joint).ok())
                    .and_then(|j| j.generated_by)
            })
            .or_else(|| {
                model::read_machining_cut(document, feature)
                    .ok()
                    .and_then(|c| model::read_machining(document, c.operation).ok())
                    .and_then(|m| m.generated_by)
            });
        let feature = match cabinet_owner {
            Some(owner) => model::carcass_panels(document, owner)
                .map_err(|e| e.to_string())?
                .first()
                .map(|(_, feature, _)| *feature)
                .ok_or("Cabinet has no editable panel")?,
            None => feature,
        };
        if multicad_core::model::read_alignment(document, feature).is_ok()
            || multicad_core::model::read_instance_alignment(document, feature).is_ok()
        {
            let panel = AlignmentPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Alignment(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if super::AdvancedCommand::editable(document, feature) {
            let panel = AdvancedPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Advanced(Box::new(panel)),
            )?;
            self.seed_advanced_context(session);
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if super::EdgeTreatmentCommand::editable(document, feature) {
            let panel = EdgeTreatmentPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::EdgeTreatment(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if super::ScaleCommand::editable(document, feature) {
            let panel = ScalePanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Scale(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if super::PlacementCommand::editable(document, feature) {
            let panel = PlacementPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Placement(Box::new(panel)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if !Self::editable(document, feature) {
            return Err("Choose a supported, unsuppressed applied model feature".into());
        }
        if model::read_gear_pair(document, feature).is_ok() {
            let form = GearPanel::existing_pair(document, feature, session.parameters().clone())?;
            return self.begin_form(session, resources, channel, ModelForm::Gear(Box::new(form)));
        }
        if model::read_sheet(document, feature).is_ok() {
            let form = super::sheet::SheetPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Sheet(Box::new(form)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if let Ok(model::MemberDefinition {
            path: model::MemberPath::FrameMember { .. },
            ..
        }) = model::read_member(document, feature)
        {
            let form = super::frame::FramePanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Frame(Box::new(form)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if model::read_member(document, feature).is_ok() {
            let form = super::weldment::WeldmentPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Weldment(Box::new(form)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if model::read_machining_cut(document, feature).is_ok() {
            let form = super::machining::MachiningPanel::existing(document, feature)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Machining(Box::new(form)),
            );
        }
        if model::read_panel_joint(document, feature).is_ok()
            || model::read_panel_joint_cut(document, feature).is_ok()
            || model::read_loose_tenon(document, feature).is_ok()
        {
            // A joint edit rebuilds every pair's cuts, so it runs as a
            // source change like a carcass edit.
            let form = super::joint::JointPanel::existing(document, feature)?;
            return self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Joint(Box::new(form)),
            );
        }
        if model::read_aid(document, feature).is_ok() {
            let form = super::fdm_aid::FdmAidPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::FdmAid(Box::new(form)),
            )?;
            self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            return Ok(());
        }
        if let Ok(panel) = model::read_panel(document, feature) {
            let form = super::cabinet::CabinetPanel::existing(document, feature)?;
            self.begin_form(
                session,
                resources,
                channel,
                ModelForm::Cabinet(Box::new(form)),
            )?;
            // A carcass edit adds and removes panels, so it runs as a source
            // change; a rectangle panel edit keeps its feature.
            if !matches!(panel.source, model::PanelSource::Carcass { .. }) {
                self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
            }
            return Ok(());
        }
        if let Some(group) =
            model::extrude_group_owner(document, feature).map_err(|error| error.to_string())?
        {
            return self.begin_group(session, resources, group, channel);
        }
        let entity = document.get(feature).expect("checked feature");
        let EntityData::Feature { definition, .. } = &entity.data else {
            unreachable!()
        };
        let body_name = |body| {
            document
                .get(body)
                .map(|entity| entity.name.clone())
                .ok_or_else(|| {
                    "The feature's source body is missing; repair it before editing".to_string()
                })
        };
        let form = match definition.type_id.as_str() {
            model::EXTRUDE_TYPE => {
                return self.begin_legacy_extrusion(session, resources, feature, channel);
            }
            model::PRIMITIVE_TYPE => {
                let source =
                    model::read_primitive(document, feature).map_err(|error| error.to_string())?;
                ModelForm::Primitive(Box::new(PrimitivePanel::existing(PrimitiveRequest {
                    feature,
                    body: source.output.body,
                    name: body_name(source.output.body)?,
                    parameters: source.parameters,
                })?))
            }
            model::MECHANICAL_PART_TYPE => {
                let source =
                    model::read_mechanical_part(document, feature).map_err(|e| e.to_string())?;
                ModelForm::MechanicalPart(Box::new(MechanicalPartPanel::new(
                    model::MechanicalPartRequest {
                        feature,
                        body: source.output.body,
                        name: body_name(source.output.body)?,
                        parameters: source.parameters,
                        provenance: source.provenance,
                    },
                    session.parameters().clone(),
                    true,
                )?))
            }
            model::GEAR_TYPE => {
                let source = model::read_gear(document, feature).map_err(|e| e.to_string())?;
                ModelForm::Gear(Box::new(GearPanel::new(
                    model::GearRequest {
                        feature,
                        body: source.output.body,
                        name: entity.name.clone(),
                        parameters: source.parameters,
                    },
                    session.parameters().clone(),
                    true,
                )?))
            }
            model::THREAD_TYPE => {
                let source = model::read_thread(document, feature).map_err(|e| e.to_string())?;
                ModelForm::Thread(Box::new(ThreadPanel::new(
                    model::ThreadRequest {
                        feature,
                        body: source.output.body,
                        name: entity.name.clone(),
                        target: source.target,
                        mode: source.mode,
                        parameters: source.parameters,
                    },
                    session.parameters().clone(),
                    vec![],
                    &Default::default(),
                    true,
                )?))
            }
            model::SLAB_TYPE
            | model::STAIR_TYPE
            | model::STRUCTURAL_TYPE
            | model::CURTAIN_TYPE
            | model::PAVING_TYPE
            | model::CEILING_TYPE
            | model::ROOF_TYPE => {
                let body = model::read_slab(document, feature)
                    .map(|s| s.output.body)
                    .or_else(|_| model::read_curtain_wall(document, feature).map(|w| w.output.body))
                    .or_else(|_| model::read_paving(document, feature).map(|s| s.output.body))
                    .or_else(|_| model::read_ceiling(document, feature).map(|s| s.output.body))
                    .or_else(|_| model::read_roof(document, feature).map(|s| s.output.body))
                    .or_else(|_| model::read_structural(document, feature).map(|s| s.output.body))
                    .or_else(|_| model::read_stair(document, feature).map(|s| s.output.body))
                    .map_err(|error| error.to_string())?;
                ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::existing(
                    document,
                    feature,
                    body_name(body)?,
                )?))
            }
            model::WALL_TYPE => ModelForm::Wall(Box::new(super::wall::WallPanel::existing(
                document,
                feature,
                body_name(
                    model::read_wall(document, feature)
                        .map_err(|error| error.to_string())?
                        .output
                        .body,
                )?,
            )?)),
            model::REVOLVE_TYPE => {
                let source =
                    model::read_revolve(document, feature).map_err(|error| error.to_string())?;
                ModelForm::Revolve(Box::new(RevolvePanel::new(RevolveRequest {
                    sketch: source.profile.sketch_id().unwrap_or(EntityId::nil()),
                    outputs: vec![model::RevolveOutput {
                        feature,
                        body: source.output.body,
                        name: body_name(source.output.body)?,
                        region: source
                            .profile
                            .sketch()
                            .map(|profile| profile.region.clone())
                            .unwrap_or_else(model::empty_region),
                        face: model::stored_profile_face(document, feature),
                    }],
                    parameters: source.parameters,
                })?))
            }
            model::BOOLEAN_TYPE => {
                ModelForm::BooleanEdit(Box::new(BooleanEditPanel::new(document, feature)?))
            }
            _ => unreachable!(),
        };
        self.begin_form(session, resources, channel, form)?;
        self.scope.as_mut().expect("opened scope").execution = Execution::Edit { feature };
        Ok(())
    }
    pub fn pending(&self) -> bool {
        self.auto_preview.is_some()
            || self.preparation.pending()
            || self
                .surface_inspection
                .as_ref()
                .is_some_and(surface_structure::SurfaceInspection::pending)
            || self.discovery.is_some()
            || self
                .candidate
                .as_ref()
                .is_some_and(|candidate| candidate.pending)
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn stamp(&self) -> Option<FormStamp> {
        self.form.as_ref().map(ModelForm::stamp)
    }
    pub fn capabilities(&self) -> ExtrudeCapabilities {
        if self.has_backend() {
            ExtrudeCapabilities::distance_bodies()
        } else {
            ExtrudeCapabilities::default()
        }
    }
    pub fn begin(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        sketch: EntityId,
        profiles: Vec<RegionIntent>,
        channel: Channel,
    ) -> Result<(), String> {
        let mut request = ExtrudeRequest::new(sketch, profiles, Default::default());
        let mut names = GeneratedNames::new(session.document());
        for output in &mut request.outputs {
            output.name = names.numbered("Extruded part", " extrusion");
        }
        let mut panel = ExtrudePanel::default();
        panel.begin_request(request)?;
        let operations = OperationControls::new(session.document(), Some(sketch));
        panel.set_sheet_operation(operations.sheet_operation());
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Extrude(Box::new(panel)),
        )?;
        self.operations = Some(operations);
        self.identities = BooleanIdentities::new(session.document());
        Ok(())
    }
    pub fn begin_primitive(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        kind: ModelingTool,
        channel: Channel,
    ) -> Result<(), String> {
        let parameters = match kind {
            ModelingTool::Box => PrimitiveParameters::Box {
                size: [length(100.), length(60.), length(20.)],
                frame: PrimitiveFrame::default(),
            },
            ModelingTool::Cylinder => PrimitiveParameters::Cylinder {
                radius: length(20.),
                height: length(50.),
                frame: PrimitiveFrame::default(),
            },
            ModelingTool::Sphere => PrimitiveParameters::Sphere {
                radius: length(20.),
                frame: PrimitiveFrame::default(),
            },
            _ => return Err("Choose a primitive shape".into()),
        };
        self.begin_primitive_draft(session, resources, kind, parameters, channel)
    }
    pub(crate) fn begin_primitive_draft(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        kind: ModelingTool,
        parameters: PrimitiveParameters,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered(kind.label(), " feature");
        let request = PrimitiveRequest::new(name, parameters);
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Primitive(Box::new(PrimitivePanel::new(request)?)),
        )?;
        if channel != Channel::CommandLine
            && let Some(ModelForm::Primitive(panel)) = &mut self.form
        {
            panel.open_dimension_inputs();
        }
        // The form remains open if the preview provider reports an error.
        let _ = self.preview(session, resources, channel);
        Ok(())
    }
    pub fn begin_thread(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: Option<&Scene>,
        selected: &std::collections::BTreeSet<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let choices = scene
            .and_then(|scene| {
                super::body_choices::choices(session.document(), session.revision(), scene).ok()
            })
            .unwrap_or_default();
        let name = GeneratedNames::new(session.document()).numbered("Thread", " feature");
        let request = multicad_core::model::ThreadRequest::new(name, Default::default());
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Thread(Box::new(ThreadPanel::new(
                request,
                session.parameters().clone(),
                choices,
                selected,
                false,
            )?)),
        )?;
        if self.supports_fast_hardware_preview() {
            let _ = self.preview(session, resources, channel);
        }
        Ok(())
    }
    pub(crate) fn thread_receiver_picking(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Thread(panel)) if panel.picking_receiver())
    }

    pub(crate) fn cancel_thread_receiver_pick(&mut self) -> bool {
        match &mut self.form {
            Some(ModelForm::Thread(panel)) => panel.cancel_receiver_pick(),
            _ => false,
        }
    }

    pub(crate) fn command_thread_receiver(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        hit: &crate::viewport::Hit,
    ) -> Result<(), String> {
        self.verify_context(session, resources, scene)?;
        let choices = super::body_choices::choices(session.document(), session.revision(), scene)?;
        let Some(ModelForm::Thread(panel)) = &mut self.form else {
            return Err("Open Thread first".into());
        };
        if !panel.pick_receiving_part(hit, choices) {
            return Err("Select a compatible receiving surface".into());
        }
        self.invalidate();
        Ok(())
    }

    pub(crate) fn pick_thread_receiver(
        &mut self,
        ui: &egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        view: super::TerminationViewport<'_>,
    ) -> bool {
        if !view.clicked || self.current(session, resources, false).is_err() {
            return false;
        }
        let Some(scene) = view.scene.filter(|scene| scene.is_full_model()) else {
            return false;
        };
        let Some(hit) = view
            .pointer
            .and_then(|pointer| view.camera.ray(pointer, view.rect))
            .and_then(|ray| scene.pick_face_section(ray, view.section))
        else {
            return false;
        };
        let Ok(choices) =
            super::body_choices::choices(session.document(), session.revision(), scene)
        else {
            return false;
        };
        let Some(ModelForm::Thread(panel)) = &mut self.form else {
            return false;
        };
        let before = panel.stamp();
        if !panel.pick_receiving_part(&hit, choices) {
            return false;
        }
        let after = panel.stamp();
        if before != after {
            self.schedule_auto_preview(ui, after);
        }
        ui.ctx().request_repaint();
        true
    }

    pub fn begin_mechanical_part(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Hardware", " feature");
        let request = model::MechanicalPartRequest::new(
            name,
            model::MechanicalPartParameters::Washer {
                bore_diameter: length(3.2),
                outside_diameter: length(7.),
                thickness: length(0.5),
                frame: Default::default(),
            },
        );
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::MechanicalPart(Box::new(MechanicalPartPanel::new(
                request,
                session.parameters().clone(),
                false,
            )?)),
        )?;
        // Keep the form open if its default washer preview reports an error.
        let _ = self.preview(session, resources, channel);
        Ok(())
    }
    pub fn begin_gear(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Gear", " feature");
        let request = multicad_core::model::GearRequest::new(name, Default::default());
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Gear(Box::new(GearPanel::new(
                request,
                session.parameters().clone(),
                false,
            )?)),
        )
    }
    pub fn begin_fence(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Fence", "");
        let panel = super::fence::FencePanel::new(session, name, self.fence_type)?;
        self.fence_type = Some(panel.preferred_type());
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Fence(Box::new(panel)),
        )
    }
    pub fn select_architectural_definition(
        &mut self,
        session: &Session,
        definition: EntityId,
    ) -> Result<(), String> {
        match self.form.as_mut() {
            Some(ModelForm::Wall(panel)) => panel.select_definition(session.document(), definition),
            Some(ModelForm::Fence(panel)) => {
                panel.select_definition(session.document(), definition)
            }
            _ => Err("Open Draw Wall or Draw Fence before choosing its definition".into()),
        }
    }
    pub fn begin_wall(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Wall", " feature");
        // Wall is a drawing tool: nothing exists until segments are clicked
        // or typed, and the whole chain is one wall feature (CAD-427).
        let mut panel = super::wall::WallPanel::new(session.document(), name)?;
        panel.start_new_path();
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Wall(Box::new(panel)),
        )
    }
    /// Room door, window or vertical-cutout tool on `wall` (or the first
    /// wall); a known `opening` of that wall is reopened for editing.
    pub fn begin_opening(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        tool: ModelingTool,
        wall: Option<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let kind = match tool {
            ModelingTool::Door => super::opening::RoomOpening::Door,
            ModelingTool::Window => super::opening::RoomOpening::Window,
            ModelingTool::Cutout => super::opening::RoomOpening::Cutout,
            _ => return Err("Choose a door, window or vertical cutout tool".into()),
        };
        let panel = super::opening::OpeningPanel::new(session.document(), kind, wall)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Opening(Box::new(panel)),
        )
    }
    /// Reopen one existing door, window or vertical cutout of `wall` in its
    /// Room tool, for editing, moving to another wall or removal.
    pub fn begin_opening_existing(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        wall: EntityId,
        opening: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = super::opening::OpeningPanel::existing(session.document(), wall, opening)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Opening(Box::new(panel)),
        )
    }
    /// Choose the wall the open door or window form moves it to.
    #[cfg(test)]
    pub(crate) fn rehost_opening_for_tests(
        &mut self,
        document: &multicad_core::document::Document,
        to: Option<EntityId>,
    ) -> Result<(), String> {
        match &mut self.form {
            Some(ModelForm::Opening(panel)) => panel.set_rehost(document, to),
            _ => Err("No opening form is open".into()),
        }
    }
    /// The wall feature producing a selected Part, for the Room tools.
    pub fn wall_of(document: &multicad_core::document::Document, id: EntityId) -> Option<EntityId> {
        super::opening::wall_of_part(document, id)
    }
    /// The targets the open machining, joint or print-aid form would act on
    /// (machining targets, joint pair panels, or the aid's finished Part).
    pub fn form_targets(&self) -> Option<Vec<EntityId>> {
        match &self.form {
            Some(ModelForm::Machining(panel)) => Some(panel.target_parts().to_vec()),
            Some(ModelForm::Joint(panel)) => Some(panel.pair_parts()),
            Some(ModelForm::FdmAid(panel)) => Some(panel.target().into_iter().collect()),
            _ => None,
        }
    }
    pub fn wood_preset(&self) -> Option<crate::wood_navigation::Preset> {
        use crate::wood_navigation::Preset;
        match &self.form {
            Some(ModelForm::Machining(panel)) => panel.wood_preset(),
            Some(ModelForm::ScrewConnection(panel)) if panel.is_direct_wood() => {
                Some(Preset::Screw)
            }
            Some(ModelForm::Weldment(panel)) if panel.is_batten() => Some(Preset::Batten),
            _ => None,
        }
    }
    pub(crate) fn member_joint_preview_caption(
        &self,
        document: &multicad_core::document::Document,
    ) -> Option<String> {
        match &self.form {
            Some(ModelForm::WeldConnection(panel)) => panel.preview_caption(document),
            _ => None,
        }
    }

    pub(crate) fn member_joint_interfaces(&self, session: &Session) -> Vec<([f64; 3], String)> {
        match &self.form {
            Some(ModelForm::WeldConnection(panel)) => panel.interfaces(session),
            _ => Vec::new(),
        }
    }
    /// A joint form can identify its parts in the viewport, with optional picking.
    pub fn joint_overlay_visible(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Joint(panel)) if panel.overlay_visible())
    }
    pub fn joint_viewport(
        &mut self,
        session: &Session,
        view: super::TerminationViewport<'_>,
    ) -> bool {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Joint(panel)) => {
                panel.viewport(session.document(), session.revision(), view)
            }
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }
    /// A machining form can show its cuts separately from active picking.
    pub(crate) fn machining_overlay_visible(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Machining(panel)) if panel.overlay_visible())
    }
    pub(crate) fn machining_coordinates_active(&self) -> bool {
        self.stock_editor.is_none()
            && matches!(&self.form, Some(ModelForm::Machining(panel)) if panel.coordinate_tool_active() && panel.picking())
    }

    pub(crate) fn machining_coordinate_key(&mut self, switch_face: bool) -> bool {
        let changed = match &mut self.form {
            Some(ModelForm::Machining(panel)) => panel.coordinate_key(switch_face),
            _ => false,
        };
        if changed && switch_face {
            self.invalidate();
        }
        changed
    }

    pub(crate) fn machining_viewport(
        &mut self,
        session: &Session,
        view: super::TerminationViewport<'_>,
        sketch_snap: Option<super::placement::points::SnapPoint>,
    ) -> bool {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Machining(panel)) => {
                let view = if panel.coordinate_tool_active() {
                    let source = session.source_hash().ok();
                    super::TerminationViewport {
                        scene: view.scene.filter(|scene| {
                            scene.is_full_model()
                                && scene.model_evaluation().is_some_and(|evaluation| {
                                    source == Some(evaluation.source_hash)
                                })
                        }),
                        ..view
                    }
                } else {
                    view
                };
                panel.viewport_with_snap(session.document(), session.revision(), view, sketch_snap)
            }
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }
    pub fn opening_picking(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Opening(panel)) if panel.picking())
    }
    pub fn opening_viewport(
        &mut self,
        session: &Session,
        view: super::TerminationViewport<'_>,
        planar: bool,
    ) -> bool {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Opening(panel)) => {
                panel.viewport(session.document(), session.revision(), view, planar)
            }
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }
    pub(crate) fn sync_fence_scene(&mut self, session: &Session, scene: Option<&Arc<Scene>>) {
        if let Some(ModelForm::Fence(panel)) = self.form.as_mut()
            && panel.sync_scene(session, scene)
        {
            self.invalidate();
        }
    }

    /// A wall or slab outline is shown and edited on the plan.
    pub fn outline_active(&self) -> bool {
        match &self.form {
            Some(
                ModelForm::Wall(_)
                | ModelForm::Frame(_)
                | ModelForm::Fence(_)
                | ModelForm::CompoundCutout(_)
                | ModelForm::WoodBox(_),
            ) => true,
            Some(ModelForm::Architecture(panel)) => panel.outlines(),
            _ => false,
        }
    }
    pub(crate) fn level_elevation_picking(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Architecture(panel)) if panel.picking_level_elevation())
    }
    pub(crate) fn command_locate(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        hit: &crate::viewport::Hit,
        at: Option<[f64; 2]>,
    ) -> Result<(), String> {
        self.verify_context(session, resources, scene)?;
        match &mut self.form {
            Some(ModelForm::Machining(panel)) if panel.picking() => {
                panel.command_machining(session.document(), session.parameters(), scene, hit, at)?
            }
            Some(ModelForm::Alignment(panel)) if at.is_none() => {
                panel.command_alignment(session.document(), scene, hit)?
            }
            _ => return Err("Choose a workpiece face for machining".into()),
        }
        self.invalidate();
        Ok(())
    }
    pub(crate) fn machining_pick_active(&self) -> bool {
        matches!(&self.form,Some(ModelForm::Machining(panel)) if panel.picking())
    }
    pub(crate) fn panel_or_aid_picking(&self) -> bool {
        self.fdm_aid_picking()
            || matches!(&self.form,Some(ModelForm::Joint(panel)) if panel.picking_panel())
    }
    pub(crate) fn command_contact(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        hit: &crate::viewport::Hit,
    ) -> Result<(), String> {
        self.verify_context(session, resources, scene)?;
        match &mut self.form {
            Some(ModelForm::Joint(panel)) if panel.picking_panel() => {
                panel.choose_panel(session.document(), hit.instance)?
            }
            Some(ModelForm::FdmAid(panel)) if panel.picking() => {
                let surface = scene
                    .surface_at(hit)
                    .ok_or("Choose a contact on a finished part")?;
                panel.pick_surface(session.document(), hit.instance, surface)?;
            }
            _ => return Err("Choose a contact to pick first".into()),
        }
        self.invalidate();
        Ok(())
    }

    pub(crate) fn viewport_pick_label(&self, planar: bool) -> Option<&'static str> {
        use crate::viewport::PickFilter;
        use multicad_core::references::TopologyKind;

        if self.stock_editor.is_some() {
            return None;
        }
        let form = self.form.as_ref()?;
        if let Some(label) = form
            .extrusion()
            .and_then(ExtrudePanel::termination_pick_label)
        {
            return Some(label);
        }
        let label = match form {
            ModelForm::EdgeTreatment(panel) => match panel.pick_kind()? {
                TopologyKind::Edge => PickFilter::Edges.selection_label(),
                TopologyKind::Face => PickFilter::Faces.selection_label(),
                TopologyKind::Vertex => PickFilter::Vertices.selection_label(),
            },
            ModelForm::Alignment(panel) if panel.picking() => {
                panel.viewport_filter().selection_label()
            }
            ModelForm::Wall(panel) if panel.route_sketch_selection().is_some() => {
                "Sketch route curves"
            }
            ModelForm::Fence(panel) if panel.route_sketch_selection().is_some() => {
                "Sketch route curves"
            }
            ModelForm::CompoundCutout(panel) if panel.route_sketch_selection().is_some() => {
                "Closed sketch outline"
            }
            ModelForm::Architecture(panel) if panel.route_sketch_selection().is_some() => {
                "Closed sketch outline"
            }
            ModelForm::Opening(panel) if panel.picking() => panel.pick_target(planar),
            ModelForm::Machining(panel) if panel.picking() => "Position on a surface",
            ModelForm::Joint(panel) if panel.picking_panel() => "Panel surface",
            ModelForm::Sheet(_) if self.sheet_sketch_reference_picking() => "Straight sketch line",
            ModelForm::Sheet(_) if self.sheet_edge_picking() => "Straight sheet edge",
            ModelForm::Thread(_) if self.thread_receiver_picking() => "Receiving surface",
            ModelForm::ScrewConnection(panel) if panel.picker().is_some() => "Receiving surface",
            ModelForm::ProfileConnection(panel) => {
                if panel.picker()?.end {
                    "Profile end"
                } else {
                    "Profile groove"
                }
            }
            ModelForm::SurfaceStructure(_) if self.surface_structure_picking() => "Surface",
            ModelForm::Advanced(panel) if panel.loft_profile_picking() => "Closed sketch profile",
            ModelForm::Advanced(panel) if panel.picking() => "Surface",
            ModelForm::FdmAid(_) if self.fdm_aid_picking() => "Contact surface",
            ModelForm::Architecture(_) if self.level_elevation_picking() => "Wall",
            ModelForm::Scale(_) if self.scale_origin_picking() => "Snap point",
            ModelForm::Placement(_) if self.placement_point_picking() => "Snap point",
            ModelForm::Cabinet(_) if self.panel_point_picking() => "Snap point",
            _ => return None,
        };
        Some(label)
    }
    pub(crate) fn stair_keeps_world_context(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Architecture(panel)) if panel.stair_keeps_world_context())
    }
    pub(crate) fn route_sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        match &self.form {
            Some(ModelForm::Wall(panel)) => panel.route_sketch_selection(),
            Some(ModelForm::Fence(panel)) => panel.route_sketch_selection(),
            Some(ModelForm::CompoundCutout(panel)) => panel.route_sketch_selection(),
            Some(ModelForm::Architecture(panel)) => panel.route_sketch_selection(),
            _ => None,
        }
    }

    pub(crate) fn select_route_curve(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Wall(panel)) => panel.select_route_curve(sketch, curve),
            Some(ModelForm::Fence(panel)) => panel.select_route_curve(sketch, curve),
            Some(ModelForm::CompoundCutout(panel)) => panel.select_route_curve(sketch, curve),
            Some(ModelForm::Architecture(panel)) => panel.select_route_curve(sketch, curve),
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }

    pub(crate) fn closed_outline_picking(&self) -> bool {
        match &self.form {
            Some(ModelForm::CompoundCutout(panel)) => panel.route_sketch_selection().is_some(),
            Some(ModelForm::Architecture(panel)) => panel.route_sketch_selection().is_some(),
            _ => false,
        }
    }

    pub(crate) fn select_closed_outline(
        &mut self,
        sketch: EntityId,
        curves: Vec<EntityId>,
    ) -> bool {
        let changed = match &mut self.form {
            Some(ModelForm::CompoundCutout(panel)) => panel.select_outline(sketch, curves),
            Some(ModelForm::Architecture(panel)) => panel.select_outline(sketch, curves),
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }

    /// Whether the active path ends as a chain that keeps its corners.
    pub(crate) fn outline_chains(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Wall(panel)) if !panel.uses_curved_route())
    }
    /// Whether the wall path's inline Length/Angle fields are shown (CAD-427).
    pub(crate) fn outline_inline_visible(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Wall(panel)) if !panel.uses_curved_route() && panel.outline().inline_fields_visible())
    }
    /// Tab from the canvas enters Length (Shift+Tab: Angle).
    pub(crate) fn focus_outline_inline(&mut self, forward: bool) {
        if let Some(ModelForm::Wall(panel)) = self.form.as_mut()
            && !panel.uses_curved_route()
        {
            panel.outline_mut().focus_inline_field(forward);
        }
    }
    /// Give Enter, Escape or Backspace to a wall, fence or slab path while it
    /// is being drawn or a corner is moved. Returns `None` when the key is not
    /// the path's, so the form keeps its usual Apply and Cancel meaning.
    pub(crate) fn outline_key(&mut self, key: super::OutlineKey) -> Option<bool> {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Wall(panel)) => panel.outline_key(key),
            Some(ModelForm::Frame(panel)) => panel.outline_key(key),
            Some(ModelForm::Fence(panel)) => panel.outline_key(key),
            Some(ModelForm::CompoundCutout(panel)) => panel.outline_key(key),
            Some(ModelForm::Architecture(panel)) => panel.outline_key(key),
            _ => None,
        }?;
        if changed {
            self.invalidate();
        }
        Some(changed)
    }
    pub(crate) fn command_position(
        &mut self,
        session: &Session,
        point: [f64; 2],
        wall: bool,
    ) -> Result<(), String> {
        let Some(ModelForm::Architecture(panel)) = &mut self.form else {
            return Err("Start an equipment or plant preset first".into());
        };
        panel.command_position(session, point, wall)?;
        self.invalidate();
        Ok(())
    }
    pub(crate) fn command_path(
        &mut self,
        session: &Session,
        points: &[[f64; 2]],
        closed: bool,
    ) -> Result<(), String> {
        if self.stock_editor.is_some() {
            return Err("Save or cancel the stock definition first".into());
        }
        match self.form.as_mut() {
            Some(ModelForm::Wall(panel)) => {
                panel.sync_source(session);
                panel.command_path(points, closed)?;
            }
            Some(ModelForm::Fence(panel)) => {
                panel.sync_source(session);
                panel.command_path(points, closed)?;
            }
            Some(ModelForm::Architecture(panel)) => panel.command_path(points, closed)?,
            Some(ModelForm::Frame(panel)) => {
                panel.command_path(session.parameters(), points, closed)?
            }
            _ => {
                return Err(
                    "Start a wall, fence, floor slab, polygonal pedestal or frame first".into(),
                );
            }
        }
        self.invalidate();
        Ok(())
    }
    pub fn outline_viewport(
        &mut self,
        session: &Session,
        view: super::TerminationViewport<'_>,
    ) -> bool {
        let (document, revision) = (session.document(), session.revision());
        let changed = match self.form.as_mut() {
            Some(ModelForm::Wall(panel)) => {
                panel.sync_source(session);
                panel.viewport(document, revision, view)
            }
            Some(ModelForm::Fence(panel)) => panel.viewport(session, view),
            Some(ModelForm::Frame(panel)) => panel.viewport(session, view),
            Some(ModelForm::WoodBox(panel)) => panel.viewport(session, view),
            Some(ModelForm::CompoundCutout(panel)) => {
                panel.viewport(document, session.parameters(), view)
            }
            Some(ModelForm::Architecture(panel)) => {
                panel.viewport(document, revision, session.parameters(), view)
            }
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }
    pub(crate) fn paint_passive_frame_overlay(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: crate::camera::Camera,
    ) {
        if let Some(ModelForm::Frame(panel)) = &self.form {
            panel.paint_passive_viewport(painter, rect, camera);
        }
    }
    pub(crate) fn member_placement_fit(
        &mut self,
        session: &Session,
        camera: crate::camera::Camera,
        rect: egui::Rect,
    ) -> Option<[[f64; 3]; 2]> {
        match self.form.as_mut()? {
            ModelForm::Weldment(panel) => panel.placement_fit(session, camera, rect),
            ModelForm::Frame(panel) => panel.placement_fit(session, camera, rect),
            _ => None,
        }
    }
    pub(crate) fn member_placement_active(&self) -> bool {
        match &self.form {
            Some(ModelForm::Weldment(panel)) => panel.placement_active(),
            Some(ModelForm::Frame(panel)) => panel.placement_active(),
            _ => false,
        }
    }
    pub(crate) fn member_placement_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        input: super::PlacementViewport<'_>,
        references: MemberPlacementReferences,
    ) -> bool {
        let (changed, owned) = match &mut self.form {
            Some(ModelForm::Weldment(panel)) => {
                panel.placement_viewport(ui, session, &input, references)
            }
            Some(ModelForm::Frame(panel)) => {
                panel.placement_viewport(ui, session, &input, references)
            }
            _ => (false, false),
        };
        if changed {
            self.invalidate();
            ui.ctx().request_repaint();
        }
        owned
    }
    fn member_placement_dragging(&self) -> bool {
        match &self.form {
            Some(ModelForm::Weldment(panel)) => panel.placement_dragging(),
            Some(ModelForm::Frame(panel)) => panel.placement_dragging(),
            _ => false,
        }
    }
    pub fn begin_sheet(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.begin_flat_panel(
            session,
            resources,
            super::FlatPanelTool::MetalSheet,
            None,
            channel,
        )
    }
    pub(crate) fn begin_flat_panel(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        tool: super::FlatPanelTool,
        profile: Option<super::FlatPanelProfile>,
        channel: Channel,
    ) -> Result<(), String> {
        let document = session.document();
        let show_dimensions = matches!(tool, super::FlatPanelTool::WoodPanel) && profile.is_none();
        let form = match tool {
            super::FlatPanelTool::WoodPanel => {
                let mut panel = super::cabinet::CabinetPanel::generated_panel(document);
                if let Some(profile) = profile {
                    panel.set_profile(profile);
                }
                ModelForm::Cabinet(Box::new(panel))
            }
            super::FlatPanelTool::MetalSheet => {
                let name = GeneratedNames::new(document).numbered("Sheet part", "");
                let mut panel = super::sheet::SheetPanel::new(document, name);
                if let Some(profile) = profile {
                    panel.set_profile(profile);
                }
                ModelForm::Sheet(Box::new(panel))
            }
        };
        self.begin_form(session, resources, channel, form)?;
        if channel != Channel::CommandLine
            && show_dimensions
            && let Some(ModelForm::Cabinet(form)) = &mut self.form
        {
            form.open_dimension_inputs();
        }
        Ok(())
    }
    pub(crate) fn begin_sheet_fasteners(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        target: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = super::sheet_fasteners::FastenerPanel::new(session.document(), target)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::SheetFasteners(Box::new(panel)),
        )
    }
    pub fn begin_wood_preset(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        targets: Vec<EntityId>,
        channel: Channel,
        preset: crate::wood_navigation::Preset,
    ) -> Result<(), String> {
        use crate::wood_navigation::Preset;
        let mut names = GeneratedNames::new(session.document());
        let form = match preset {
            Preset::Screw => {
                let mut panel = super::screw_connection::ScrewConnectionPanel::wood(
                    session.document(),
                    names.numbered("Wood screw connection", ""),
                    &targets,
                )?;
                panel.set_entries(self.connection_entries.clone());
                ModelForm::ScrewConnection(Box::new(panel))
            }
            Preset::Hardware => ModelForm::MechanicalPart(Box::new(MechanicalPartPanel::new(
                model::MechanicalPartRequest::new(
                    names.numbered("Hardware", " feature"),
                    model::default_machine_screw(),
                ),
                session.parameters().clone(),
                false,
            )?)),
            Preset::Batten => {
                ModelForm::Weldment(Box::new(super::weldment::WeldmentPanel::batten(
                    session.document(),
                    names.numbered(crate::localization::text("Batten"), ""),
                )))
            }
            Preset::Drill | Preset::Groove | Preset::Pocket => ModelForm::Machining(Box::new(
                super::machining::MachiningPanel::preset(
                    names.numbered(preset.label(), ""),
                    preset,
                )
                .with_targets(targets),
            )),
        };
        self.begin_form(session, resources, channel, form)
    }
    /// Drill / pocket, with its targets seeded (for example from the
    /// selected panels).
    pub fn begin_machining(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        targets: Vec<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Machining", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Machining(Box::new(
                super::machining::MachiningPanel::new(name).with_targets(targets),
            )),
        )
    }
    /// The System 32 shelf-pin tool: a machining form preset to shelf-pin
    /// rows on the inside faces of `targets`.
    pub fn begin_shelf_pins(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        targets: Vec<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Shelf pins", "");
        let mut panel = super::machining::MachiningPanel::system32(name).with_targets(targets);
        panel.add_pin_partners(session.document());
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Machining(Box::new(panel)),
        )
    }
    /// Panel joint, with its first pair seeded from up to two panels.
    pub fn begin_joint(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        pair: [Option<EntityId>; 2],
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Joint", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Joint(Box::new(
                super::joint::JointPanel::new(name).with_pair(pair[0], pair[1]),
            )),
        )
    }
    pub fn begin_panel_batten_joint(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        pair: model::PanelJointPair,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Joint", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Joint(Box::new(super::joint::JointPanel::panel_batten(name, pair))),
        )
    }
    pub fn begin_batten_joint(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        battens: Vec<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document())
            .numbered(crate::localization::text("Batten joint"), "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::WeldConnection(Box::new(super::weld_connection::ConnectionPanel::selected(
                session.document(),
                name,
                battens,
                true,
            ))),
        )
    }
    /// The loose-tenon (Domino) tool: the joint form preset to loose tenons,
    /// with its first pair seeded from up to two selected panels.
    pub fn begin_loose_tenon(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        pair: [Option<EntityId>; 2],
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Domino joint", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Joint(Box::new(
                super::joint::JointPanel::loose_tenon(name).with_pair(pair[0], pair[1]),
            )),
        )
    }
    pub fn begin_cabinet(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Cabinet", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Cabinet(Box::new(super::cabinet::CabinetPanel::cabinet(
                session.document(),
                name,
            ))),
        )
    }
    pub fn begin_wood_box(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Wood Box", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::WoodBox(Box::new(super::wood_box::WoodBoxPanel::new(
                session.document(),
                name,
            )?)),
        )
    }
    pub fn begin_panel(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.begin_flat_panel(
            session,
            resources,
            super::FlatPanelTool::WoodPanel,
            None,
            channel,
        )
    }

    pub(crate) fn begin_paneling(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        selection: Option<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let document = session.document();
        let saved = selection
            .map(|id| model::paneling_layout_for(document, id))
            .transpose()
            .map_err(|error| error.to_string())?
            .flatten();
        let form = match saved {
            Some(saved) => super::paneling::PanelingPanel::saved(saved),
            None => {
                let name = GeneratedNames::new(document).numbered("Wall paneling", "");
                super::paneling::PanelingPanel::new(document, name)
            }
        };
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Paneling(Box::new(form)),
        )
    }

    pub(crate) fn begin_paneling_on(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        source: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let form = super::paneling::PanelingPanel::for_source(session.document(), source)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Paneling(Box::new(form)),
        )
    }

    pub(crate) fn showing_paneling_2d(&self) -> bool {
        self.stock_editor.is_none()
            && matches!(&self.form, Some(ModelForm::Paneling(panel)) if panel.showing_2d())
    }
    pub(crate) fn attached_paneling_source(&self) -> Option<EntityId> {
        match self.form.as_ref() {
            Some(ModelForm::Paneling(panel)) => panel.attached_source(),
            _ => None,
        }
    }
    pub(crate) fn paneling_uses_explicit_apply(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Paneling(panel)) if panel.explicitly_applied())
    }

    pub(crate) fn show_paneling_canvas(&mut self, ui: &mut egui::Ui, session: &Session) {
        let Some(ModelForm::Paneling(panel)) = &mut self.form else {
            return;
        };
        if panel.canvas(ui, session.document()) {
            let stamp = panel.stamp();
            if panel.has_valid_plan() {
                self.schedule_auto_preview(ui, stamp);
            } else {
                self.invalidate();
            }
        }
    }
    pub(crate) fn cabinet_active(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Cabinet(form)) if form.panel_body().is_none())
    }

    pub(crate) fn drag_cabinet_shelf(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        camera: crate::camera::Camera,
        session: &Session,
    ) {
        if let Some(ModelForm::Cabinet(form)) = &mut self.form
            && form.drag_shelf(response, camera, session)
        {
            let stamp = form.stamp();
            // Keep the first deadline during a continuous drag, so moving the
            // pointer cannot postpone every native preview until release.
            let pending = self.auto_preview;
            self.schedule_auto_preview(ui, stamp);
            if let Some((_, deadline)) = pending {
                self.auto_preview = Some((stamp, deadline));
            }
        }
    }

    /// Envelope dimensions of the open Panel / carcass form, for the viewport.
    pub fn cabinet_guide(
        &mut self,
        session: &Session,
    ) -> Option<super::cabinet_edit::CabinetGuide> {
        match self.form.as_mut() {
            Some(ModelForm::Cabinet(form)) => {
                form.guide(session.document(), session.revision()).cloned()
            }
            _ => None,
        }
    }
    pub fn begin_frame(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Frame", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Frame(Box::new(super::frame::FramePanel::new(
                session.document(),
                name,
            )?)),
        )
    }
    pub fn begin_weldment(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Member", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Weldment(Box::new(super::weldment::WeldmentPanel::new(
                session.document(),
                name,
            ))),
        )
    }
    pub fn begin_weld(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Weld(Box::new(super::weld_form::WeldPanel::new(
                session.document(),
            ))),
        )
    }

    pub(crate) fn edit_weld(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        weld: EntityId,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = super::weld_form::WeldPanel::existing(session.document(), weld)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Weld(Box::new(panel)),
        )
    }

    pub(crate) fn begin_weld_schedule(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        rows: &[model::WeldScheduleRow],
        channel: Channel,
    ) -> Result<(), String> {
        let panel = super::weld_form::WeldPanel::for_schedule(session.document(), rows);
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Weld(Box::new(panel)),
        )
    }
    pub fn begin_weld_connection(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        members: Vec<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Joint", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::WeldConnection(Box::new(super::weld_connection::ConnectionPanel::selected(
                session.document(),
                name,
                members,
                false,
            ))),
        )
    }
    /// Bridge or support, with its finished Part taken from `selection`
    /// (see [`super::fdm_aid::seed_target`]).
    pub fn begin_fdm_aid(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        selection: &[EntityId],
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Print aid", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::FdmAid(Box::new(super::fdm_aid::FdmAidPanel::with_selection(
                session.document(),
                name,
                selection,
            ))),
        )
    }
    /// The finished Part a new print aid would take from `selection`, and
    /// why none was taken.
    pub fn fdm_seed(
        document: &multicad_core::document::Document,
        selection: &[EntityId],
    ) -> (Option<EntityId>, Option<String>) {
        super::fdm_aid::seed_target(document, selection)
    }
    pub(crate) fn planting_active(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Architecture(panel)) if panel.planting_active())
    }
    pub fn begin_planting(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        kind: multicad_core::plants::PlantKind,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::planting(
                session.document(),
                kind,
            )?)),
        )
    }
    pub fn begin_planting_existing(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        record: EntityId,
        channel: Channel,
        move_in_view: bool,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(
                super::architecture::ArchitecturePanel::planting_existing(
                    session.document(),
                    record,
                    move_in_view,
                )?,
            )),
        )
    }
    pub fn begin_stairs(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        let name = GeneratedNames::new(session.document()).numbered("Stair", "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::stairs(
                session.document(),
                name,
            )?)),
        )
    }
    pub fn begin_level(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        existing: Option<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let name = if multicad_core::model::levels(session.document())
            .next()
            .is_none()
        {
            multicad_core::model::GROUND_FLOOR_NAME.to_owned()
        } else {
            GeneratedNames::new(session.document()).numbered("Level", "")
        };
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::level(
                session.document(),
                name,
                existing,
            )?)),
        )
    }
    pub fn begin_equipment_existing(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        record: EntityId,
        move_in_view: bool,
        channel: Channel,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(
                super::architecture::ArchitecturePanel::equipment_existing(
                    session.document(),
                    record,
                    move_in_view,
                )?,
            )),
        )
    }
    pub(crate) fn equipment_kind(&self) -> Option<multicad_core::equipment::Kind> {
        match self.form.as_ref()? {
            ModelForm::Architecture(panel) => panel.equipment_kind(),
            _ => None,
        }
    }
    pub(crate) fn equipment_floor(&self) -> Option<EntityId> {
        match self.form.as_ref()? {
            ModelForm::Architecture(panel) => panel.equipment_floor(),
            _ => None,
        }
    }
    pub fn begin_equipment_preset(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        kind: multicad_core::equipment::Kind,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(
                super::architecture::ArchitecturePanel::equipment_preset(session.document(), kind)?,
            )),
        )
    }
    pub fn begin_equipment(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::equipment(
                session.document(),
            )?)),
        )
    }
    pub(crate) fn begin_architecture(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        kind: super::ArchitectureKind,
        channel: Channel,
    ) -> Result<(), String> {
        if kind == super::ArchitectureKind::Level {
            return self.begin_level(session, resources, None, channel);
        }
        let name = GeneratedNames::new(session.document()).numbered(kind.label(), "");
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Architecture(Box::new(super::architecture::ArchitecturePanel::new(
                session.document(),
                name,
                kind,
            )?)),
        )
    }
    pub fn begin_revolve(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        sketch: EntityId,
        profiles: Vec<RegionIntent>,
        channel: Channel,
    ) -> Result<(), String> {
        let mut request = RevolveRequest::new(sketch, profiles, Default::default());
        let mut names = GeneratedNames::new(session.document());
        for output in &mut request.outputs {
            output.name = names.numbered("Revolved part", " feature");
        }
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Revolve(Box::new(RevolvePanel::new(request)?.acquire_axis())),
        )
    }
    fn begin_form(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        form: ModelForm,
    ) -> Result<(), String> {
        self.begin_form_with_level_seed(session, resources, channel, form, true)
    }
    fn begin_form_with_level_seed(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        mut form: ModelForm,
        seed_level: bool,
    ) -> Result<(), String> {
        if !self.has_backend() {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.active() {
            return Err("Apply or cancel the active modeling tool first".into());
        }
        if seed_level && let Some(level) = self.architecture_level {
            match &mut form {
                ModelForm::Wall(panel) => panel.seed_new_level(level),
                ModelForm::Opening(panel) => panel.seed_new_level(session.document(), level),
                ModelForm::Fence(panel) => panel.seed_new_level(level),
                ModelForm::Architecture(panel) => panel.seed_new_level(session.document(), level),
                _ => {}
            }
        }
        let scope = session.stamp();
        let source = session.source_hash()?;
        self.form = Some(form);
        if let Some(panel) = self.form.as_mut().and_then(ModelForm::extrusion_mut) {
            panel.set_picking_available(false);
        }
        self.surface_inspection = None;
        self.scope = Some(Scope {
            session: scope,
            source,
            resources: resources.clone(),
            channel,
            execution: Execution::Create,
            adoption: None,
        });
        self.candidate = None;
        self.auto_preview = None;
        self.observed_preview_form = None;
        self.discovery = None;
        self.cut_fallback = None;
        self.operations = None;
        self.identities = BooleanIdentities::default();
        self.handoff = None;
        self.error = None;
        self.context_valid = false;
        self.context_attempt = None;
        self.context_notice = None;
        Ok(())
    }
    pub fn placement_available(
        document: &multicad_core::document::Document,
        revision: u64,
        scene: &Scene,
        selected: &std::collections::BTreeSet<EntityId>,
    ) -> bool {
        super::placement::available(document, revision, scene, selected)
    }
    pub fn begin_placement(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        selected: &std::collections::BTreeSet<EntityId>,
        mode: super::PlacementMode,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = PlacementPanel::new(
            session.document(),
            session.revision(),
            scene,
            selected,
            mode,
        )?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Placement(Box::new(panel)),
        )
    }
    pub(crate) fn begin_paste_parts(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        source: multicad_core::document::Document,
        parts: Arc<[model::PastedModelPart]>,
    ) -> Result<(), String> {
        let panel = PlacementPanel::paste(source, parts)?;
        self.begin_form(
            session,
            resources,
            Channel::Ui,
            ModelForm::Placement(Box::new(panel)),
        )?;
        if let Err(why) = self.preview(session, resources, Channel::Ui) {
            self.cancel();
            return Err(why);
        }
        if !self.arm_confirmation(session, resources) {
            self.cancel();
            return Err("The paste could not start a native geometry check".into());
        }
        Ok(())
    }
    pub(crate) fn begin_reshape(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        request: model::ReshapeRequest,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = PlacementPanel::reshape(session.document(), request, false)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Placement(Box::new(panel)),
        )
    }

    pub fn begin_mesh_placement(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        name: String,
        reference: multicad_core::model::imports::MeshReference,
    ) -> Result<(), String> {
        let panel = PlacementPanel::from_mesh(name, reference)?;
        self.begin_form(
            session,
            resources,
            Channel::Ui,
            ModelForm::Placement(Box::new(panel)),
        )?;
        self.preview(session, resources, Channel::Ui).map(|_| ())
    }
    pub fn begin_alignment(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        selected: &std::collections::BTreeSet<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = AlignmentPanel::new(session.document(), session.revision(), scene, selected)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Alignment(Box::new(panel)),
        )
    }
    pub fn alignment_picking(&self) -> bool {
        matches!(&self.form,Some(ModelForm::Alignment(panel)) if panel.picking())
    }
    pub fn alignment_highlight(&self) -> Option<crate::viewport::Selection> {
        match &self.form {
            Some(ModelForm::Alignment(panel)) => panel.highlight(),
            _ => None,
        }
    }
    pub fn alignment_viewport(
        &mut self,
        session: &Session,
        view: super::TerminationViewport<'_>,
    ) -> bool {
        let Some(scope) = &self.scope else {
            return false;
        };
        if session.validate_stamp(&scope.session).is_err() {
            return false;
        }
        let changed = match self.form.as_mut() {
            Some(ModelForm::Alignment(panel)) => {
                panel.viewport(session.document(), session.revision(), scope.source, view)
            }
            _ => false,
        };
        if changed {
            self.invalidate();
        }
        changed
    }
    pub fn boolean_available(
        document: &multicad_core::document::Document,
        revision: u64,
        scene: &Scene,
    ) -> bool {
        BooleanPanel::available(document, revision, scene).is_ok_and(|count| count >= 2)
    }
    pub fn split_available(
        document: &multicad_core::document::Document,
        revision: u64,
        scene: &Scene,
    ) -> bool {
        SplitPanel::available(document, revision, scene).is_ok_and(|count| count >= 1)
    }
    pub fn begin_split(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        selected: &std::collections::BTreeSet<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = SplitPanel::new(session.document(), session.revision(), scene, selected)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Split(Box::new(panel)),
        )
    }
    pub fn begin_split_source(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        selected: &std::collections::BTreeSet<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = SplitPanel::from_source(session.document(), selected)?;
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Split(Box::new(panel)),
        )
    }
    pub(crate) fn split_selection(
        &self,
    ) -> Option<(
        u64,
        super::SplitInputField,
        std::collections::BTreeSet<EntityId>,
    )> {
        match self.form.as_ref() {
            Some(ModelForm::Split(panel)) => Some(panel.selection()),
            _ => None,
        }
    }
    pub(crate) fn retarget_split(
        &mut self,
        document: &Document,
        selected: &std::collections::BTreeSet<EntityId>,
    ) -> Result<(), String> {
        let changed = match self.form.as_mut() {
            Some(ModelForm::Split(panel)) => panel.select(document, selected)?,
            _ => return Err("Split is not open".into()),
        };
        if changed {
            self.invalidate();
        }
        Ok(())
    }
    pub(crate) fn confirm_split(&mut self, document: &Document) -> Result<(), String> {
        match self.form.as_mut() {
            Some(ModelForm::Split(panel)) => panel.confirm(document),
            _ => Err("Split is not open".into()),
        }
    }
    /// Operation the next Boolean form starts with; `None` restores Subtract.
    pub fn set_boolean_preset(&mut self, operation: Option<multicad_core::model::Operation>) {
        self.boolean_preset = operation;
    }
    pub fn boolean_preset(&self) -> Option<multicad_core::model::Operation> {
        self.boolean_preset
    }
    /// Operation of the open Boolean form, if one is open.
    pub fn boolean_operation(&self) -> Option<multicad_core::model::Operation> {
        match &self.form {
            Some(ModelForm::Boolean(panel)) => Some(panel.operation()),
            _ => None,
        }
    }
    /// The Boolean form's chosen bodies and the generation of its last
    /// list edit, so the viewer selection can follow the Inspector.
    pub(crate) fn boolean_selection(&self) -> Option<(u64, std::collections::BTreeSet<EntityId>)> {
        match &self.form {
            Some(ModelForm::Boolean(panel)) => Some((panel.generation(), panel.selected_bodies())),
            _ => None,
        }
    }
    /// Feed the viewer / browser selection into the open Boolean (CAD-408).
    pub(crate) fn sync_boolean_selection(
        &mut self,
        selection: &std::collections::BTreeSet<EntityId>,
    ) {
        if let Some(ModelForm::Boolean(panel)) = &mut self.form
            && panel.sync_selection(selection)
        {
            self.invalidate();
        }
    }
    /// Bodies picked before the Boolean opened keep their pick order.
    pub(crate) fn prefer_boolean_order(&mut self, picked: &[EntityId]) {
        if let Some(ModelForm::Boolean(panel)) = &mut self.form {
            panel.prefer_order(picked);
            self.invalidate();
        }
    }
    pub fn begin_boolean(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        scene: &Scene,
        selected: &std::collections::BTreeSet<EntityId>,
        channel: Channel,
    ) -> Result<(), String> {
        let panel = BooleanPanel::new(session.document(), session.revision(), scene, selected)?
            .with_operation(
                self.boolean_preset
                    .unwrap_or(multicad_core::model::Operation::Cut),
            );
        self.begin_form(
            session,
            resources,
            channel,
            ModelForm::Boolean(Box::new(panel)),
        )
    }
    pub fn cancel(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.cancel();
        }
        self.preparation.cancel();
        self.placement_interaction = Default::default();
        self.sheet_bend_interaction = Default::default();
        self.gear_placement = Default::default();
        self.scale_interaction = Default::default();
        self.scale_host_basis = None;
        self.keyboard_confirm = None;
        self.operation = Default::default();
        self.form = None;
        self.stock_editor = None;
        self.scope = None;
        self.surface_inspection = None;
        self.candidate = None;
        self.auto_preview = None;
        self.observed_preview_form = None;
        self.discovery = None;
        self.cut_fallback = None;
        self.operations = None;
        self.identities = BooleanIdentities::default();
        self.handoff = None;
        self.error = None;
        self.context_valid = false;
        self.context_attempt = None;
        self.context_notice = None;
        // Generation does not reset: a delayed reply from a cancelled tool can
        // never match a subsequent request using this same worker.
    }
    fn current(
        &self,
        session: &Session,
        resources: &ProjectResources,
        full: bool,
    ) -> Result<(), String> {
        let scope = self.scope.as_ref().ok_or("Start a modeling tool first")?;
        session.validate_stamp(&scope.session).map_err(|_| {
            "The source session changed; cancel the modeling tool and start again".to_string()
        })?;
        if &scope.resources != resources {
            return Err(
                "Project resources changed; cancel the modeling tool and start again".into(),
            );
        }
        if full && session.source_hash()? != scope.source {
            return Err(
                "The source content changed; cancel the modeling tool and start again".into(),
            );
        }
        Ok(())
    }
    fn invalidate(&mut self) {
        if let Some(backend) = &mut self.backend {
            backend.cancel();
        }
        self.preparation.cancel();
        if self
            .surface_inspection
            .as_ref()
            .is_some_and(surface_structure::SurfaceInspection::pending)
        {
            self.surface_inspection = None;
        }
        self.keyboard_confirm = None;
        self.candidate = None;
        self.auto_preview = None;
        self.discovery = None;
        self.cut_fallback = None;
        if let Some(operations) = &mut self.operations {
            operations.invalidate();
        }
        self.error = None;
    }
    pub fn preview(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
    ) -> Result<(), String> {
        if self.stock_editor.is_some() {
            return Err("Save or cancel the stock definition first".into());
        }
        if self.sheet_sketch_reference_picking() {
            return Err("Click a straight sketch line to position the flange.".into());
        }
        if self.thread_receiver_picking() {
            return Err("Click the receiving Part in the model.".into());
        }
        self.stop_edge_treatment_picking();
        self.invalidate();
        self.observed_preview_form = self.stamp();
        if let Some(error) = self.primitive_dimension_error(session) {
            return Err(error);
        }
        let result: Result<(), String> = (|| {
            self.current(session, resources, true)?;
            let stamp = self.stamp().ok_or("Start a modeling tool first")?;
            let capabilities = self.capabilities();
            let form = self.form.as_mut().ok_or("Start a modeling tool first")?;
            let request = form.request(session.document(), capabilities)?;
            if let ModelForm::WeldConnection(panel) = form {
                panel.validate_interfaces(session)?;
            }
            form.remember_preview(&request);
            self.submit(session, resources, channel, stamp, &request)
        })();
        if let Err(error) = &result {
            self.error = Some(error.clone());
        }
        result
    }
    fn submit(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        form: FormStamp,
        request: &ModelRequest,
    ) -> Result<(), String> {
        self.observed_preview_form = Some(form);
        self.stop_edge_treatment_picking();
        if matches!(
            self.scope.as_ref().map(|scope| scope.execution),
            Some(Execution::Create)
        ) && let (Some(_), ModelRequest::Extrude(extrusion)) = (&self.operations, request)
        {
            return self.submit_extrusion(session, resources, channel, form, extrusion);
        }
        self.submit_final(session, resources, channel, form, request)
    }
    fn submit_final(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        channel: Channel,
        form: FormStamp,
        request: &ModelRequest,
    ) -> Result<(), String> {
        self.current(session, resources, true)?;
        if self.stamp() != Some(form) {
            return Err("Modeling inputs changed; preview the current values".into());
        }
        // A Room opening edits the wall (or slab) the form currently names.
        let execution = match request {
            ModelRequest::Opening(command) => Execution::Edit {
                feature: command.anchor,
            },
            _ => self.scope.as_ref().expect("current scope").execution,
        };
        if matches!(execution, Execution::Create)
            && (matches!(
                request,
                ModelRequest::Thread(_)
                    | ModelRequest::Gear(_)
                    | ModelRequest::ScrewConnection(_)
                    | ModelRequest::ProfileConnection(_)
                    | ModelRequest::SheetFasteners(_)
                    | ModelRequest::Paneling(_)
                    | ModelRequest::PanelingAttachment(_)
                    | ModelRequest::ModeledFence(_)
            ) || matches!(
                request,
                ModelRequest::Placement(command) if matches!(command.as_ref(),
                    super::placement::PlacementCommand::Mesh { .. } | super::placement::PlacementCommand::Paste { .. })
            ))
        {
            self.generation = self
                .generation
                .checked_add(1)
                .ok_or("Model preview generation limit reached")?;
            return self.preparation.submit(preparation::Job {
                source: session.preparation_snapshot(),
                request: request.clone(),
                channel,
                form,
                generation: self.generation,
            });
        }
        let (prepared, proof) = match execution {
            Execution::Create => {
                let prepared = request.prepare(session, Actor::local(channel))?;
                let proof = match request {
                    ModelRequest::WoodBox(_) => {
                        let removed = session
                            .document()
                            .entities()
                            .filter_map(|entity| {
                                (matches!(entity.data, EntityData::Part { .. })
                                    && prepared.prepared.document().get(entity.id).is_none())
                                .then_some(entity.id)
                            })
                            .collect();
                        SceneProof::edited(prepared.outputs.clone(), &[], removed)
                    }
                    // Even a new Joint edits existing parts. Multiple pairs can
                    // append a chain of cuts to the same part in one preview.
                    ModelRequest::Joint(_)
                    | ModelRequest::CompoundCutout(_)
                    | ModelRequest::ProfileConnection(_)
                    | ModelRequest::SurfaceStructure(_)
                    | ModelRequest::SurfaceExtrude(_)
                    | ModelRequest::SheetProfileJoin { .. }
                    | ModelRequest::SheetProfileCut { .. } => {
                        SceneProof::edited(prepared.outputs.clone(), &[], vec![])
                    }
                    ModelRequest::Weldment(command) if command.edits_members() => {
                        SceneProof::edited(prepared.outputs.clone(), &[], vec![])
                    }
                    ModelRequest::ScrewConnection(command) => SceneProof::ScrewConnection {
                        connection: command.connection(),
                        owned: command.removed_outputs(session.document())?,
                        removed: matches!(
                            command.as_ref(),
                            super::ScrewConnectionCommand::Remove { .. }
                        ),
                    },
                    ModelRequest::GearPair(command) => SceneProof::GearPair {
                        pair: command.pair(),
                        occurrence: command.occurrence(),
                    },
                    ModelRequest::Advanced(command) => SceneProof::advanced(command),
                    _ => SceneProof::Create,
                };
                (prepared, proof)
            }
            Execution::Edit { feature } => {
                let mut prepared = request.prepare_edit(session, Actor::local(channel), feature)?;
                // A frame edit keeps its members' features and may add
                // members (new features and Parts) or remove them (CAD-441).
                let frame = matches!(request, ModelRequest::Frame(_));
                let opening = matches!(request, ModelRequest::Opening(_));
                let wall_edit = opening || matches!(request, ModelRequest::Wall(_));
                let document = prepared.prepared.document();
                let new_stair_level = match request {
                    ModelRequest::Architecture(command)
                        if matches!(
                            command.as_ref(),
                            super::architecture::ArchitectureCommand::Stair {
                                copy_exterior: true,
                                ..
                            }
                        ) =>
                    {
                        model::read_stair(document, feature)
                            .ok()
                            .and_then(|stair| stair.to_level)
                            .filter(|&level| session.document().get(level).is_none())
                    }
                    _ => None,
                };
                // Editing a room wall can also rebuild its automatic floor.
                // Prove both native outputs while keeping the requested host fixed.
                let anchor_missing = wall_edit
                    && !prepared
                        .outputs
                        .iter()
                        .any(|output| output.feature == feature);
                let unexpected_producer = !frame
                    && prepared.outputs.iter().any(|output| {
                        output.feature != feature
                            && !(wall_edit
                                && model::read_slab(document, output.feature).is_ok_and(|slab| {
                                    slab.room_walls.contains(&feature)
                                        && slab.output.body == output.body
                                }))
                            && !new_stair_level.is_some_and(|level| {
                                session.document().get(output.feature).is_none()
                                    && session.document().get(output.body).is_none()
                                    && model::read_wall(document, output.feature).is_ok_and(
                                        |wall| {
                                            wall.level == Some(level)
                                                && wall.output.body == output.body
                                        },
                                    )
                            })
                    });
                if anchor_missing || unexpected_producer {
                    return Err("Feature edit changed its producer identity".into());
                }
                let removed = if frame {
                    session
                        .document()
                        .entities()
                        .filter_map(|entity| {
                            (matches!(entity.data, EntityData::Part { .. })
                                && prepared.prepared.document().get(entity.id).is_none())
                            .then_some(entity.id)
                        })
                        .collect()
                } else {
                    vec![]
                };
                let proof = SceneProof::edited(prepared.outputs.clone(), &[], removed);
                if opening {
                    prepared.outputs.retain(|output| output.feature == feature);
                }
                (prepared, proof)
            }
            Execution::EditGroup { group } => {
                self.prepare_group(session, channel, group, request)?
            }
            Execution::LegacyExtrusion { feature, group } => {
                self.prepare_legacy_extrusion(session, channel, feature, group, request)?
            }
        };
        let content = ContentHash::document(prepared.prepared.document())?;
        self.publish_prepared(
            session, resources, form, request, execution, prepared, proof, content,
        )
    }
    #[allow(clippy::too_many_arguments)]
    fn publish_prepared(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        form: FormStamp,
        request: &ModelRequest,
        execution: Execution,
        prepared: model::ModelPrepared,
        proof: SceneProof,
        content: ContentHash,
    ) -> Result<(), String> {
        self.current(session, resources, true)?;
        if self.stamp() != Some(form) {
            return Err("Modeling inputs changed; preview the current values".into());
        }
        session
            .validate_preview(&prepared.prepared)
            .map_err(|error| error.to_string())?;
        let tools = match execution {
            Execution::Create => request.tool_proof(prepared.prepared.document())?,
            Execution::Edit { .. }
            | Execution::EditGroup { .. }
            | Execution::LegacyExtrusion { .. } => vec![],
        };
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or("Model preview generation limit reached")?;
        let stamp = SceneStamp {
            document: session.document().id(),
            revision: session.revision(),
            generation: self.generation,
        };
        let options = model::EvaluationOptions {
            sheet_development: match request {
                ModelRequest::Sheet(command) if command.editing => Some(command.sheet.output.body),
                ModelRequest::SheetProfileCut { definition, .. } => Some(definition.output.body),
                ModelRequest::SheetProfileJoin { definition, .. } => Some(definition.output.body),
                _ => None,
            },
            ..Default::default()
        };
        let backend = self
            .backend
            .as_mut()
            .ok_or("The native modeling preview provider is unavailable")?;
        if let Some(focus) = self.submodel {
            backend.request_submodel(
                prepared.prepared.document(),
                resources,
                stamp,
                focus,
                &options,
            )?;
        } else {
            backend.request_evaluation(prepared.prepared.document(), resources, stamp, &options)?;
        }
        multicad_core::response_trace::mark("model-preview-request", |record| {
            record.insert("revision".into(), stamp.revision.into());
            record.insert("generation".into(), stamp.generation.into());
        });
        let instances = match request {
            ModelRequest::Placement(command) => command.instances(prepared.prepared.document()),
            ModelRequest::Scale(command) => command.instances(),
            ModelRequest::Alignment(command) => command.instances(),
            ModelRequest::GearPair(command) => command.instances(prepared.prepared.document())?,
            ModelRequest::ScrewConnection(command) => command.instances(),
            ModelRequest::ModeledFence(request) => vec![request.assembly],
            _ => vec![],
        };
        self.candidate = Some(Candidate {
            prepared: prepared.prepared,
            architecture_levels: Default::default(),
            connection_entry_stations: Default::default(),
            profile_hardware_view: Default::default(),
            content,
            form,
            stamp,
            outputs: prepared.outputs,
            instances,
            placement: matches!(
                request,
                ModelRequest::Placement(_)
                    | ModelRequest::Scale(_)
                    | ModelRequest::Alignment(_)
                    | ModelRequest::GearPair(_)
                    | ModelRequest::ScrewConnection(_)
            ),
            tools,
            proof,
            pending: true,
            scene: None,
            evaluated_scene: None,
            requires_info: matches!(
                request,
                ModelRequest::ExtrudeBoolean(_)
                    | ModelRequest::Split(_)
                    | ModelRequest::SplitOperation(_)
                    | ModelRequest::SurfaceSplit(_)
                    | ModelRequest::Placement(_)
                    | ModelRequest::Scale(_)
                    | ModelRequest::EdgeTreatment(_)
                    | ModelRequest::Advanced(_)
                    | ModelRequest::SurfaceStructure(_)
                    | ModelRequest::SurfaceExtrude(_)
                    | ModelRequest::Alignment(_)
                    | ModelRequest::GearPair(_)
                    | ModelRequest::ScrewConnection(_)
                    | ModelRequest::MechanicalPart(_)
                    | ModelRequest::ProfileConnection(_)
                    | ModelRequest::CompoundCutout(_)
                    | ModelRequest::Joint(_)
                    | ModelRequest::WoodBox(_)
                    | ModelRequest::SheetFasteners(_)
                    | ModelRequest::ModeledFence(_)
                    | ModelRequest::SheetProfileCut { .. }
                    | ModelRequest::SheetProfileJoin { .. }
            ) || !matches!(execution, Execution::Create)
                || matches!(request, ModelRequest::Weldment(command) if command.edits_members()),
            aid: match request {
                ModelRequest::FdmAid(command) => Some(command.request.feature),
                _ => None,
            },
            blocked: None,
        });
        self.error = None;
        Ok(())
    }
    /// Polling is bounded and never waits. Only a matching reply can become a
    /// candidate preview; source validation is independent of SceneFeed.
    pub fn poll(&mut self, session: &Session, resources: &ProjectResources) {
        if self.active()
            && let Err(error) = self.current(session, resources, false)
        {
            self.invalidate();
            self.error = Some(error);
        }
        if let Some(reply) = self.preparation.poll() {
            let result = (|| {
                self.current(session, resources, true)?;
                let (prepared, content) = reply.result?;
                let proof = match &reply.request {
                    ModelRequest::ModeledFence(request) => SceneProof::ModeledFence {
                        run: request.id,
                        assembly: request.assembly,
                    },
                    ModelRequest::ScrewConnection(command) => SceneProof::ScrewConnection {
                        connection: command.connection(),
                        owned: command.removed_outputs(session.document())?,
                        removed: matches!(
                            command.as_ref(),
                            super::ScrewConnectionCommand::Remove { .. }
                        ),
                    },
                    ModelRequest::ProfileConnection(_) => {
                        SceneProof::edited(prepared.outputs.clone(), &[], vec![])
                    }
                    ModelRequest::Weldment(command) if command.edits_members() => {
                        SceneProof::edited(prepared.outputs.clone(), &[], vec![])
                    }
                    ModelRequest::SheetFasteners(command) => {
                        SceneProof::SheetFasteners { part: command.part }
                    }
                    ModelRequest::PanelingAttachment(command) => {
                        let source = match command.as_ref() {
                            model::PanelingAttachmentRequest::Save { source, .. }
                            | model::PanelingAttachmentRequest::Remove { source, .. } => *source,
                        };
                        SceneProof::PanelingAttachment { source }
                    }
                    ModelRequest::Advanced(command) => SceneProof::advanced(command),
                    _ => SceneProof::Create,
                };
                self.publish_prepared(
                    session,
                    resources,
                    reply.form,
                    &reply.request,
                    Execution::Create,
                    prepared,
                    proof,
                    content,
                )
            })();
            if let Err(error) = result {
                self.error = Some(error);
            }
        }
        for _ in 0..16 {
            let Some(reply) = self.backend.as_mut().and_then(|backend| backend.poll()) else {
                break;
            };
            if self
                .surface_inspection
                .as_ref()
                .is_some_and(|inspection| inspection.expects(reply.stamp))
            {
                self.accept_surface_inspection(session, resources, reply);
                continue;
            }
            if self
                .discovery
                .as_ref()
                .is_some_and(|discovery| discovery.stamp == reply.stamp)
            {
                if let Err(error) = self.receive_discovery(session, resources, reply) {
                    self.error = Some(error);
                }
                continue;
            }
            let Some(candidate) = &self.candidate else {
                continue;
            };
            if !candidate.pending || reply.stamp != candidate.stamp {
                continue;
            }
            let mut accept = multicad_core::response_trace::span(
                multicad_core::response_trace::Stage::Publication,
                "model-preview-accept",
            );
            multicad_core::response_trace::set(&mut accept, "generation", reply.stamp.generation);
            let result = (|| {
                self.current(session, resources, true)?;
                let candidate = self.candidate.as_ref().expect("matching candidate");
                session
                    .validate_preview(&candidate.prepared)
                    .map_err(|error| error.to_string())?;
                if self.stamp() != Some(candidate.form)
                    || ContentHash::document(candidate.prepared.document())? != candidate.content
                {
                    return Err("Modeling candidate changed; preview it again".into());
                }
                let scene = reply.result?;
                if !scene.matches_focus(self.submodel) {
                    return Err(
                        "A source-only inspection scene cannot authorize modeling Apply".into(),
                    );
                }
                if scene.stamp() != candidate.stamp {
                    return Err("Native preview returned the wrong scene scope".into());
                }
                if let Some(info) = scene.model_evaluation() {
                    if info.source_hash != candidate.content {
                        return Err("Native preview returned evaluation metadata for different source content".into());
                    }
                } else if candidate.requires_info {
                    return Err("This modeling operation requires a native provider with source-bound evaluation metadata".into());
                }
                candidate.proof.validate(
                    candidate.prepared.document(),
                    &scene,
                    &candidate.outputs,
                )?;
                if candidate.placement {
                    proof::placements(
                        candidate.prepared.document(),
                        candidate.stamp.revision,
                        &scene,
                    )?;
                }
                for proof in &candidate.tools {
                    let tool = &proof.input;
                    let present = scene.reference_instances().iter().any(|instance| {
                        instance.id == tool.body && instance.geometry == tool.producer
                    });
                    if (proof.consumed
                        && scene
                            .reference_instances()
                            .iter()
                            .any(|instance| instance.id == tool.body))
                        || (!proof.consumed && !present)
                    {
                        return Err("Native preview tool membership disagrees with the requested producer-version consumption".into());
                    }
                }
                let visible = VisibilityFilter::default().apply(
                    &scene,
                    candidate.prepared.document(),
                    candidate.stamp.revision,
                )?;
                Ok((scene, visible))
            })();
            multicad_core::response_trace::set(&mut accept, "ok", result.is_ok());
            drop(accept);
            let candidate = self.candidate.as_mut().expect("matching candidate");
            candidate.pending = false;
            match result {
                Ok((evaluated, scene)) => {
                    candidate.blocked = candidate
                        .aid
                        .and_then(|aid| super::fdm_aid::placement_block(&scene, aid));
                    candidate.scene = Some(scene);
                    candidate.evaluated_scene = Some(evaluated);
                    self.gear_placement.clear_preview();
                    self.error = None;
                }
                Err(error) => {
                    candidate.scene = None;
                    candidate.evaluated_scene = None;
                    let form = candidate.form;
                    self.error = Some(error);
                    self.automatic_cut_fallback(session, resources, form);
                }
            }
        }
    }
    /// Signed distance of the open Extrude form, for tests.
    #[cfg(test)]
    pub(crate) fn extrude_distance_for_tests(&self, document: &Document) -> Option<f64> {
        match &self.form {
            Some(ModelForm::Extrude(panel)) => panel.gizmo_distance(document)?.ok(),
            _ => None,
        }
    }
    pub fn can_apply(&self, session: &Session, resources: &ProjectResources) -> bool {
        !self.loft_profile_picking()
            && !self.preview_waits_for_input()
            && !self.transform_dragging()
            && self.preview_visible(session, resources)
            && self
                .candidate
                .as_ref()
                .is_some_and(|candidate| candidate.blocked.is_none())
    }
    /// The current preview may be shown, though a placement review can
    /// still refuse to Apply it.
    fn preview_visible(&self, session: &Session, resources: &ProjectResources) -> bool {
        self.current(session, resources, false).is_ok()
            && self.error.is_none()
            && self.candidate.as_ref().is_some_and(|candidate| {
                !candidate.pending
                    && candidate.scene.is_some()
                    && self.stamp() == Some(candidate.form)
                    && session.validate_preview(&candidate.prepared).is_ok()
            })
    }
    /// The native placement review of the previewed FDM aid.
    pub(crate) fn fdm_review(&self) -> Option<super::fdm_aid::Review> {
        let candidate = self.candidate.as_ref()?;
        let scene = candidate.scene.as_ref()?;
        let aid = candidate.aid?;
        Some(super::fdm_aid::Review {
            stamp: candidate.form,
            result: match scene.fdm_review(aid) {
                Some(Ok(review)) => Ok(review.clone()),
                Some(Err(error)) => Err(error.to_owned()),
                None => Err("The native preview carried no inspection of this aid".into()),
            },
            blocked: candidate.blocked.clone(),
        })
    }
    pub fn candidate_instances(&self) -> Vec<EntityId> {
        self.candidate
            .as_ref()
            .map(|candidate| candidate.instances.clone())
            .unwrap_or_default()
    }
    pub(crate) fn panel_preview_body(&self) -> Option<EntityId> {
        match self.form.as_ref() {
            Some(ModelForm::Cabinet(panel)) => panel.panel_body(),
            _ => None,
        }
    }
    pub(crate) fn architecture_preview_levels(
        &self,
        session: &Session,
        scene: &Arc<Scene>,
    ) -> Option<&crate::architecture_view::Levels> {
        if let Some(candidate) = self.candidate.as_ref()
            && candidate
                .scene
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, scene))
        {
            return Some(candidate.architecture_levels.get_or_init(|| {
                crate::architecture_view::Levels::new(
                    candidate.prepared.document(),
                    candidate.stamp.revision,
                )
            }));
        }
        let handoff = self.handoff.as_ref()?;
        if handoff.document != session.document().id()
            || handoff.revision != session.revision()
            || !Arc::ptr_eq(&handoff.scene, scene)
        {
            return None;
        }
        Some(handoff.architecture_levels.get_or_init(|| {
            crate::architecture_view::Levels::new(session.document(), scene.stamp().revision)
        }))
    }
    pub fn apply(
        &mut self,
        session: &mut Session,
        resources: &ProjectResources,
    ) -> Result<Vec<CreatedBody>, String> {
        let result: Result<Vec<CreatedBody>, String> = (|| {
            if self.member_placement_dragging() {
                return Err("Release the member handle before applying".into());
            }
            if self.transform_dragging() {
                return Err(
                    "Release the viewport handle before applying its native preview".into(),
                );
            }
            if self.scale_origin_picking() {
                return Err("Place the scale origin or cancel the pick before applying".into());
            }
            if self.placement_point_picking() {
                return Err(
                    "Choose the Move target point or cancel point-to-point before applying".into(),
                );
            }
            if self.panel_point_picking() {
                return Err(
                    "Choose the panel target point or cancel Place by point before applying".into(),
                );
            }
            self.current(session, resources, true)?;
            if let Some(blocked) = self.candidate.as_ref().and_then(|c| c.blocked.clone()) {
                return Err(blocked);
            }
            if !self.can_apply(session, resources) {
                return Err(
                    "Wait for a successful native preview of the current modeling inputs".into(),
                );
            }
            let candidate = self.candidate.as_ref().expect("checked preview");
            if ContentHash::document(candidate.prepared.document())? != candidate.content {
                return Err("Modeling candidate content changed; preview it again".into());
            }
            session
                .validate_preview(&candidate.prepared)
                .map_err(|error| error.to_string())?;
            let candidate = self.candidate.take().expect("checked preview");
            let scene = candidate.scene.expect("checked preview");
            let channel = candidate.prepared.actor().channel;
            session
                .commit(candidate.prepared)
                .map_err(|error| error.to_string())?;
            let mut repeat = self.form.take();
            let keep = match &mut repeat {
                Some(ModelForm::Architecture(panel)) => {
                    panel.continue_after_apply(session.document())
                }
                _ => false,
            };
            if !keep {
                repeat = None;
            }
            self.cancel();
            if let Some(form) = repeat {
                // Keep the retained form's resolved level and placement choices.
                self.begin_form_with_level_seed(session, resources, channel, form, false)?;
            }
            // Keep the checked geometry visible until the canonical lane accepts it.
            self.handoff = Some(Handoff {
                document: session.document().id(),
                revision: session.revision(),
                resources: resources.clone(),
                scene,
                evaluated_scene: candidate
                    .evaluated_scene
                    .expect("checked preview evaluation"),
                architecture_levels: candidate.architecture_levels,
            });
            Ok(candidate.outputs)
        })();
        if let Err(error) = &result {
            self.error = Some(error.clone());
        }
        result
    }
    pub(crate) fn committed_preview(
        &self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<&Arc<Scene>> {
        let handoff = self.handoff.as_ref()?;
        (handoff.document == session.document().id()
            && handoff.revision == session.revision()
            && &handoff.resources == resources)
            .then_some(&handoff.evaluated_scene)
    }
    pub fn display_scene(
        &self,
        session: &Session,
        resources: &ProjectResources,
    ) -> Option<Arc<Scene>> {
        if self.preview_visible(session, resources) {
            let candidate = self.candidate.as_ref()?;
            let scene = candidate.scene.as_ref()?;
            if matches!(&self.form, Some(ModelForm::ProfileConnection(panel)) if panel.hardware_only())
                && let Some(view) = candidate.profile_hardware_view()
            {
                return Some(view.clone());
            }
            return Some(scene.clone());
        }
        if self.error.is_none()
            && self.current(session, resources, false).is_ok()
            && let Some(view) = self.gear_placement.display(self.stamp())
        {
            return Some(view.clone());
        }
        self.handoff
            .as_ref()
            .filter(|handoff| {
                handoff.document == session.document().id()
                    && handoff.revision == session.revision()
                    && &handoff.resources == resources
            })
            .map(|handoff| handoff.scene.clone())
    }
    /// The viewport may show checked geometry before canonical publication.
    /// Both views use solid bounds for camera Fit.
    pub(crate) fn owns_display_scene(&self, scene: &Arc<Scene>) -> bool {
        self.gear_placement
            .display(self.stamp())
            .is_some_and(|view| Arc::ptr_eq(view, scene))
            || self.candidate.as_ref().is_some_and(|candidate| {
                candidate
                    .scene
                    .as_ref()
                    .is_some_and(|preview| Arc::ptr_eq(preview, scene))
                    || candidate
                        .profile_hardware_view
                        .get()
                        .and_then(Option::as_ref)
                        .is_some_and(|preview| Arc::ptr_eq(preview, scene))
            })
            || self
                .handoff
                .as_ref()
                .is_some_and(|handoff| Arc::ptr_eq(&handoff.scene, scene))
    }
    pub fn canonical_ready(&mut self, session: &Session) {
        if self.handoff.as_ref().is_some_and(|handoff| {
            handoff.document == session.document().id() && handoff.revision <= session.revision()
        }) {
            self.handoff = None;
        }
    }
    fn transform_dragging(&self) -> bool {
        self.placement_interaction.active()
            || self.sheet_bend_interaction.active()
            || self.gear_placement.active()
            || self.scale_interaction.active()
            || matches!(&self.form, Some(ModelForm::Primitive(panel)) if panel.dragging())
            || matches!(&self.form, Some(ModelForm::Cabinet(form)) if form.dragging())
            || matches!(&self.form, Some(ModelForm::Sheet(panel)) if panel.placement_active())
    }

    pub(crate) fn uses_stair_enter(&self) -> bool {
        matches!(&self.form, Some(ModelForm::Architecture(panel)) if panel.uses_stair_enter())
    }

    pub(crate) fn queue_stair_enter(&mut self, free: bool) {
        if let Some(ModelForm::Architecture(panel)) = self.form.as_mut()
            && panel.uses_stair_enter()
        {
            panel.queue_stair_enter(free);
        }
    }

    pub(crate) fn confirm_requested_stair(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        enabled: bool,
    ) {
        let requested = match self.form.as_mut() {
            Some(ModelForm::Architecture(panel)) => panel.take_stair_apply(enabled),
            _ => false,
        };
        if requested
            && !self.arm_confirmation(session, resources)
            && self.preview(session, resources, Channel::Ui).is_ok()
        {
            self.arm_confirmation(session, resources);
        }
    }

    pub(crate) fn arm_confirmation(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
    ) -> bool {
        let Some(stamp) = self.stamp() else {
            return false;
        };
        if self.preview_waits_for_input()
            || self.transform_dragging()
            || self.placement_point_picking()
            || self.panel_point_picking()
            || !(self.can_apply(session, resources)
                || self.current(session, resources, false).is_ok()
                    && (self
                        .auto_preview
                        .is_some_and(|(scheduled, _)| scheduled == stamp)
                        || self.observed_preview_form == Some(stamp) && self.preparation.pending()
                        || self.discovery.as_ref().is_some_and(|job| job.form == stamp)
                        || self
                            .candidate
                            .as_ref()
                            .is_some_and(|candidate| candidate.form == stamp && candidate.pending)))
        {
            return false;
        }
        self.keyboard_confirm = Some(stamp);
        true
    }

    pub(crate) fn confirmation_ready(
        &self,
        session: &Session,
        resources: &ProjectResources,
    ) -> bool {
        self.keyboard_confirm.is_some()
            && self.keyboard_confirm == self.stamp()
            && self.can_apply(session, resources)
    }

    pub(crate) fn tool_highlight(&self, scene: &Scene) -> Option<crate::viewport::Selection> {
        if let Some(ModelForm::Thread(panel)) = &self.form {
            return panel
                .receiving_part()
                .map(|part| crate::viewport::Selection::Parts(Arc::new([part].into())));
        }
        if let Some(ModelForm::WeldConnection(panel)) = &self.form {
            let parts = panel.affected_parts();
            return (!parts.is_empty()).then(|| crate::viewport::Selection::Parts(Arc::new(parts)));
        }
        if let Some(ModelForm::Placement(panel)) = &self.form
            && let Some(request) = panel.reshape_request()
        {
            use multicad_core::references::{Resolution, TopologyKind, resolve};
            let instance = request.input.body;
            let topology = scene.topology_snapshot(instance)?;
            let Resolution::Resolved { key, .. } =
                resolve(&request.selection, &topology, scene.stamp().revision)
            else {
                return None;
            };
            let ordinal = key.ordinal;
            return match key.kind {
                TopologyKind::Edge => Some(crate::viewport::Selection::Edge { instance, ordinal }),
                TopologyKind::Vertex => {
                    Some(crate::viewport::Selection::Vertex { instance, ordinal })
                }
                TopologyKind::Face => Some(crate::viewport::Selection::Face { instance, ordinal }),
            };
        }
        let targets = self.placement_targets().or_else(|| self.scale_targets())?;
        let ids = if let Some(candidate) = &self.candidate
            && candidate
                .scene
                .as_ref()
                .is_some_and(|preview| std::ptr::eq(preview.as_ref(), scene))
        {
            candidate
                .outputs
                .iter()
                .map(|output| output.body)
                .chain(candidate.instances.iter().copied())
                .collect::<std::collections::BTreeSet<_>>()
        } else {
            targets.clone()
        };
        (!ids.is_empty()).then(|| crate::viewport::Selection::Parts(Arc::new(ids)))
    }

    fn preview_waits_for_input(&self) -> bool {
        self.profiles_missing()
            || self.stock_editor.is_some()
            || matches!(&self.form, Some(ModelForm::Joint(panel)) if panel.inspecting_applied_miter())
            || matches!(&self.form, Some(ModelForm::Paneling(panel)) if !panel.has_valid_plan())
            || matches!(&self.form, Some(ModelForm::Fence(panel)) if panel.modeled_waits_for_input())
            || self.sheet_sketch_reference_picking()
            || matches!(&self.form, Some(ModelForm::Sheet(panel)) if panel.waiting_for_edge())
            || matches!(&self.form, Some(ModelForm::Architecture(panel)) if panel.awaiting_plant_placement())
            || self.scale_origin_picking()
            || matches!(&self.form, Some(ModelForm::EdgeTreatment(panel)) if panel.awaiting_pick())
            || matches!(&self.form, Some(ModelForm::Advanced(panel)) if panel.loft_sections_missing() || panel.picking() && panel.captures().is_empty())
            || matches!(&self.form, Some(ModelForm::SurfaceStructure(panel)) if panel.picking() && panel.faces().is_empty())
            || self.termination_picking()
            || self.alignment_picking()
            || self.fdm_aid_picking()
            || self.thread_receiver_picking()
    }

    fn primitive_dimension_error(&self, session: &Session) -> Option<String> {
        match &self.form {
            Some(ModelForm::Primitive(panel)) => panel.dimension_error(session),
            _ => None,
        }
    }

    fn schedule_auto_preview(&mut self, ui: &egui::Ui, stamp: FormStamp) {
        self.invalidate();
        self.observed_preview_form = Some(stamp);
        let delay = match self.form {
            Some(ModelForm::Cabinet(_)) if self.cabinet_active() => 0.075,
            Some(
                ModelForm::Primitive(_)
                | ModelForm::Placement(_)
                | ModelForm::Scale(_)
                | ModelForm::Sheet(_)
                | ModelForm::Gear(_)
                | ModelForm::Revolve(_),
            ) => 0.075,
            Some(ModelForm::MechanicalPart(_) | ModelForm::Thread(_))
                if self.supports_fast_hardware_preview() =>
            {
                0.075
            }
            Some(ModelForm::Extrude(_))
                if self.operations.as_ref().is_none_or(|controls| {
                    !controls.needs_discovery() && controls.operation == model::Operation::NewBody
                }) =>
            {
                0.075
            }
            _ => 0.30,
        };
        self.auto_preview = Some((stamp, ui.input(|input| input.time) + delay));
        ui.ctx().request_repaint();
    }

    fn supports_fast_hardware_preview(&self) -> bool {
        self.backend
            .as_ref()
            .is_some_and(|backend| backend.supports_fast_hardware_preview())
    }

    pub(crate) fn tick_auto_preview(
        &mut self,
        ui: &egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        flush: bool,
    ) {
        if self.gear_placement.active() || self.thread_receiver_picking() {
            return;
        }
        if self.placement_interaction.active()
            && matches!(&self.form, Some(ModelForm::Placement(panel)) if panel.imported_mesh_bounds().is_some())
        {
            return;
        }
        // CAD-408: an incomplete Boolean shows its one hint; a preview of it
        // could only repeat that message as a failure.
        let incomplete_boolean =
            matches!(&self.form, Some(ModelForm::Boolean(panel)) if panel.hint().is_some());
        if !self.active()
            || self.preview_waits_for_input()
            || incomplete_boolean
            || self.primitive_dimension_error(session).is_some()
            || self.current(session, resources, false).is_err()
        {
            if self.auto_preview.take().is_some() {
                self.observed_preview_form = None;
                self.keyboard_confirm = None;
            }
            return;
        }
        let Some(stamp) = self.stamp() else { return };
        if self.observed_preview_form.is_none()
            && matches!(
                self.form,
                Some(ModelForm::Placement(_) | ModelForm::Scale(_))
            )
            && self
                .scope
                .as_ref()
                .is_some_and(|scope| matches!(scope.execution, Execution::Create))
        {
            // An untouched transform is a selection and its handles, not
            // an operation the user has chosen to apply.
            self.observed_preview_form = Some(stamp);
            return;
        }
        if self.observed_preview_form != Some(stamp) {
            self.schedule_auto_preview(ui, stamp);
        }
        let Some((scheduled, deadline)) = self.auto_preview else {
            return;
        };
        if scheduled != stamp {
            return;
        }
        let remaining = deadline - ui.input(|input| input.time);
        if flush || remaining <= 0. {
            let confirmation = self.keyboard_confirm;
            let channel = self
                .scope
                .as_ref()
                .map_or(Channel::Ui, |scope| scope.channel);
            if self.preview(session, resources, channel).is_ok() {
                self.keyboard_confirm = confirmation.filter(|&expected| expected == stamp);
            }
        } else {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(remaining));
        }
    }

    /// The live draft envelope of a primitive or rectangular panel form.
    pub(crate) fn primitive_envelope(&self, session: &Session) -> Option<[[f64; 3]; 8]> {
        match self.form.as_ref()? {
            ModelForm::Primitive(panel) => panel.envelope(session),
            ModelForm::Cabinet(form) => form.envelope(session),
            _ => None,
        }
    }

    /// Whether a viewport dimension input owned keyboard focus last frame.
    pub(crate) fn viewport_dimension_input_focused(&self) -> bool {
        match &self.form {
            Some(ModelForm::Primitive(panel)) => panel.corner_input_focused(),
            Some(ModelForm::Cabinet(form)) => form.corner_input_focused(),
            Some(ModelForm::Sheet(panel)) => panel.viewport_dimension_input_focused(),
            _ => false,
        }
    }

    #[cfg(test)]
    pub(crate) fn primitive_corner_input_active(&self) -> bool {
        match &self.form {
            Some(ModelForm::Primitive(panel)) => panel.corner_input_active(),
            Some(ModelForm::Cabinet(form)) => form.corner_input_active(),
            _ => false,
        }
    }

    /// The host reports the grid spacing it displays before each viewport
    /// frame; `None` leaves dimension drags at the free resolution.
    pub fn set_drag_grid(&mut self, spacing_mm: Option<f64>) {
        self.drag_grid_mm = spacing_mm;
    }
    /// The host reports the canonical scene it displays; its planar faces
    /// become drag targets. `None` (no current scene) clears them.
    pub fn set_drag_scene(&mut self, scene: Option<&Scene>) {
        let Some(scene) = scene else {
            self.drag_planes = None;
            return;
        };
        if self
            .drag_planes
            .as_ref()
            .is_some_and(|(stamp, _)| *stamp == scene.stamp())
        {
            return;
        }
        let mut planes = vec![];
        for instance in scene.instances() {
            let Some(snapshot) = scene.topology_snapshot(instance.id) else {
                continue;
            };
            for element in snapshot.elements {
                if let Some(multicad_core::references::AnalyticGeometry::Plane { frame }) =
                    element.geometry
                {
                    let normal = frame.normal();
                    let length = normal.iter().map(|v| v * v).sum::<f64>().sqrt();
                    if length.is_finite() && length > 0. {
                        planes.push((frame.origin_mm, normal.map(|v| v / length)));
                    }
                }
            }
        }
        self.drag_planes = Some((scene.stamp(), Arc::new(planes)));
    }
    /// Signed distances along `direction` from `start` to the face planes
    /// perpendicular to it.
    pub(crate) fn drag_plane_offsets(&self, start: [f64; 3], direction: [f64; 3]) -> Vec<f64> {
        let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut offsets: Vec<f64> = self
            .drag_planes
            .iter()
            .flat_map(|(_, planes)| planes.iter())
            .filter(|(_, normal)| dot(*normal, direction).abs() >= 1. - 1e-9)
            .map(|(point, _)| dot([0, 1, 2].map(|i| point[i] - start[i]), direction))
            .filter(|offset| offset.is_finite())
            .collect();
        offsets.sort_by(f64::total_cmp);
        offsets.dedup();
        offsets
    }
    /// Snap state of the shared dimension-drag policy for this frame.
    pub(crate) fn drag_snap(&self, ui: &egui::Ui) -> super::drag_snap::DragSnap {
        super::drag_snap::DragSnap::new(
            self.drag_grid_mm,
            ui.input(|input| super::drag_snap::DragSnap::free_modifier(input.modifiers)),
        )
    }
    /// Feedback shown with the primitive corner handles.
    #[cfg(test)]
    pub(crate) fn primitive_drag_feedback(&self) -> Option<&str> {
        match &self.form {
            Some(ModelForm::Primitive(panel)) => panel.drag_feedback(),
            _ => None,
        }
    }

    pub fn primitive_viewport(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        views: (
            crate::camera::Camera,
            egui::Rect,
            &[crate::sketch_editor::PaneView],
        ),
        start_allowed: bool,
    ) -> bool {
        if !matches!(
            self.form,
            Some(ModelForm::Primitive(_) | ModelForm::Cabinet(_))
        ) || self.current(session, resources, false).is_err()
        {
            return false;
        }
        let guide = !self.preview_visible(session, resources);
        let start_allowed = start_allowed && ui.is_enabled() && !self.panel_point_picking();
        // The grid comes from the host; Shift is read live by each gizmo.
        let snap = super::drag_snap::DragSnap::new(self.drag_grid_mm, false);
        let result = match &mut self.form {
            Some(ModelForm::Primitive(panel)) => {
                panel.set_drag_snap(snap);
                panel.viewport(ui, session, views, start_allowed, guide)
            }
            Some(ModelForm::Cabinet(form)) => {
                form.set_drag_snap(snap);
                form.viewport(ui, session, views, start_allowed, guide)
            }
            _ => unreachable!(),
        };
        if result.changed {
            self.schedule_auto_preview(ui, self.stamp().expect("active primitive form"));
        }
        if result.confirm {
            self.arm_confirmation(session, resources);
        }
        self.tick_auto_preview(ui, session, resources, result.released || result.confirm);
        result.input_owned
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        resources: &ProjectResources,
    ) -> Result<Option<ModelToolOutcome>, String> {
        if self.stock_editor.is_some() {
            self.show_stock_editor(ui, session, resources);
            return Ok(None);
        }
        if let Some(notice) = &self.context_notice {
            ui.small(notice);
            ui.separator();
        }
        let surface = if let Some(ModelForm::Extrude(panel)) = &mut self.form {
            panel.allow_surface = self.operations.is_some();
            panel.surface_active()
        } else {
            false
        };
        if !surface && let Some(operations) = &mut self.operations {
            if operations.show(ui) {
                self.operation_changed();
            }
            ui.separator();
        }
        if matches!(self.form, Some(ModelForm::ProfileConnection(_))) {
            let available = self.preview_visible(session, resources)
                && self
                    .candidate
                    .as_ref()
                    .and_then(Candidate::profile_hardware_view)
                    .is_some();
            if let Some(ModelForm::ProfileConnection(panel)) = &mut self.form {
                panel.set_hardware_view_available(available);
            }
        }
        let stamp = self.stamp();
        let preview = match (&self.error, &self.candidate, stamp) {
            _ if self.preview_waits_for_input() => PreviewState::Idle,
            (_, _, Some(stamp)) if self.auto_preview.is_some() || self.transform_dragging() => {
                PreviewState::Pending { stamp }
            }
            (Some(error), _, Some(stamp)) => PreviewState::Failed {
                stamp,
                message: error,
            },
            (_, Some(candidate), _) if candidate.pending => PreviewState::Pending {
                stamp: candidate.form,
            },
            (_, Some(candidate), _) if candidate.scene.is_some() => PreviewState::Ready {
                stamp: candidate.form,
            },
            (_, _, Some(stamp)) if self.discovery.is_some() || self.preparation.pending() => {
                PreviewState::Pending { stamp }
            }
            _ => PreviewState::Idle,
        };
        let capabilities = if self.backend.is_some() {
            ExtrudeCapabilities::distance_bodies()
        } else {
            ExtrudeCapabilities::default()
        };
        if !self.frame_active()
            && let Some(Scope {
                execution: Execution::Edit { feature },
                ..
            }) = &self.scope
        {
            ui.strong(crate::localization::text("Edit applied feature"));
            ui.label(
                session
                    .document()
                    .get(*feature)
                    .map_or("Missing feature", |entity| entity.name.as_str()),
            );
            ui.small(crate::localization::text("Preview rebuilds this producer and its downstream model. Apply retains all body, feature and profile identities."));
            ui.separator();
        }
        let connection_review = self
            .candidate
            .as_ref()
            .filter(|candidate| !candidate.pending)
            .and_then(|candidate| candidate.scene.as_ref())
            .and_then(|scene| scene.model_evaluation())
            .and_then(|info| match &self.form {
                Some(ModelForm::ScrewConnection(panel)) => info
                    .screw_connection_checks
                    .iter()
                    .find(|check| check.connection == panel.connection())
                    .cloned(),
                _ => None,
            });
        let connection_entries = self
            .candidate
            .as_ref()
            .filter(|candidate| !candidate.pending)
            .and_then(|candidate| {
                let scene = candidate.scene.as_ref()?;
                let Some(ModelForm::ScrewConnection(panel)) = &self.form else {
                    return None;
                };
                Some(
                    candidate
                        .connection_entry_stations
                        .get_or_init(|| {
                            let Ok(source) = model::read_screw_connection_request(
                                candidate.prepared.document(),
                                panel.connection(),
                            ) else {
                                return BTreeMap::new();
                            };
                            let snapshots = scene.reference_snapshots();
                            source
                                .receivers
                                .iter()
                                .filter_map(|receiver| {
                                    receiver
                                        .source
                                        .resolve_current(
                                            candidate.prepared.document(),
                                            session.parameters(),
                                            scene.stamp().revision,
                                            &snapshots,
                                        )
                                        .ok()
                                        .map(|resolved| (receiver.feature, resolved.station_mm))
                                })
                                .collect()
                        })
                        .clone(),
                )
            })
            .unwrap_or_default();
        if let Some(ModelForm::ScrewConnection(panel)) = self.form.as_mut() {
            panel.set_review(connection_review, connection_entries);
        }
        let review = self.fdm_review();
        if let Some(ModelForm::FdmAid(panel)) = self.form.as_mut() {
            panel.set_review(review);
        }
        if let Some(ModelForm::Wall(panel)) = self.form.as_mut() {
            panel.sync_source(session);
        }
        if let Some(ModelForm::WoodBox(panel)) = self.form.as_mut() {
            panel.sync_source(session);
        }
        if let Some(ModelForm::Paneling(panel)) = self.form.as_mut() {
            panel.sync_source(session);
        }
        if let Some(ModelForm::CompoundCutout(panel)) = self.form.as_mut() {
            panel.sync_source(session);
        }
        if let Some(ModelForm::Fence(panel)) = self.form.as_mut() {
            panel.sync_source(session);
            if !panel.uses_modeled_section() {
                self.fence_type = Some(panel.preferred_type());
            }
        }
        let edge_cutaway_scene = self
            .candidate
            .as_ref()
            .filter(|candidate| {
                matches!(&self.form, Some(ModelForm::EdgeTreatment(_)))
                    && preview.ready(candidate.form)
                    && self.preview_visible(session, resources)
            })
            .and_then(|candidate| candidate.evaluated_scene.as_deref());
        if let Some(ModelForm::EdgeTreatment(panel)) = self.form.as_mut() {
            panel.set_cutaway_scene(edge_cutaway_scene);
        }
        let event = self
            .form
            .as_mut()
            .ok_or("Start a modeling tool first")?
            .show(ui, session, capabilities, preview);
        if self.scale_origin_picking()
            || self.placement_point_picking()
            || self.panel_point_picking()
            || self.thread_receiver_picking()
            || self.loft_profile_picking()
        {
            self.keyboard_confirm = None;
        }
        let result = match event {
            Some(ModelEvent::StartFlangeSketch { target, body }) => {
                Ok(Some(ModelToolOutcome::StartFlangeSketch { target, body }))
            }
            Some(ModelEvent::CreateStock(kind)) => self
                .begin_stock_editor(session, resources, kind)
                .map(|()| None),
            Some(ModelEvent::SaveWindowType { name, value }) => self
                .save_window_type(session, resources, &name, &value)
                .map(|()| None),
            Some(ModelEvent::CompoundCutout(mode)) => {
                self.invalidate();
                self.form = Some(ModelForm::CompoundCutout(Box::new(
                    super::compound_cutout::CompoundCutoutPanel::with_outline_source(
                        session.document(),
                        mode,
                    )?,
                )));
                Ok(None)
            }
            Some(ModelEvent::JoiningBlock(members)) => {
                let panel = super::profile_connection::ProfileConnectionPanel::joining_block(
                    session.document(),
                    members,
                )?;
                self.invalidate();
                self.form = Some(ModelForm::ProfileConnection(Box::new(panel)));
                Ok(None)
            }
            Some(ModelEvent::AddJointWeld(joint)) => {
                let panel = super::weld_form::WeldPanel::for_connection(session.document(), joint)?;
                self.invalidate();
                self.form = Some(ModelForm::Weld(Box::new(panel)));
                Ok(None)
            }
            Some(ModelEvent::Changed) => {
                if (!self.preview_waits_for_input() || self.thread_receiver_picking())
                    && let Some(stamp) = self.stamp()
                {
                    self.schedule_auto_preview(ui, stamp);
                } else {
                    self.invalidate();
                }
                Ok(None)
            }
            Some(ModelEvent::Preview { stamp, request }) => {
                self.invalidate();
                self.submit(session, resources, Channel::Ui, stamp, &request)
                    .map(|()| None)
            }
            Some(ModelEvent::Apply) => {
                let instances = self
                    .candidate
                    .as_ref()
                    .map(|candidate| candidate.instances.clone())
                    .unwrap_or_default();
                self.apply(session, resources).map(|parts| {
                    Some(if instances.is_empty() {
                        ModelToolOutcome::Applied(parts)
                    } else {
                        ModelToolOutcome::Placed { parts, instances }
                    })
                })
            }
            Some(ModelEvent::Cancel) => {
                self.cancel();
                Ok(Some(ModelToolOutcome::Cancelled))
            }
            None => Ok(None),
        };
        if let Err(error) = &result {
            self.error = Some(error.clone());
        }
        if matches!(result, Ok(None)) && super::dimension::take_field_enter(ui.ctx()) {
            self.confirm_from_field(session, resources);
        }
        result
    }

    fn save_window_type(
        &mut self,
        session: &mut Session,
        resources: &ProjectResources,
        name: &str,
        value: &model::OpeningTypeDefinition,
    ) -> Result<(), String> {
        self.current(session, resources, true)?;
        let Some(ModelForm::Opening(panel)) = &mut self.form else {
            return Err("Open the Window tool before saving its type".into());
        };
        let (id, prepared) = model::prepare_opening_type(
            session,
            session.revision(),
            Actor::local(Channel::Ui),
            name,
            value,
        )
        .map_err(|error| error.to_string())?;
        let source = ContentHash::document(prepared.document())?;
        session
            .commit(prepared)
            .map_err(|error| error.to_string())?;
        panel.select_saved_window_type(id);

        let scope = self.scope.as_mut().expect("validated modeling scope");
        scope.session = session.stamp();
        scope.source = source;
        self.invalidate();
        Ok(())
    }

    /// CAD-410: Enter in a numeric field applies the tool exactly like Apply
    /// once the field's value previews. An invalid value shows its error and
    /// nothing is applied.
    fn confirm_from_field(&mut self, session: &Session, resources: &ProjectResources) {
        if self.paneling_uses_explicit_apply() {
            return;
        }
        if self.primitive_dimension_error(session).is_some() {
            self.keyboard_confirm = None;
            return;
        }
        let capabilities = self.capabilities();
        let Some(form) = self.form.as_ref() else {
            return;
        };
        match form.request(session.document(), capabilities) {
            Err(error) => {
                self.keyboard_confirm = None;
                self.error = Some(error);
            }
            Ok(_) => {
                self.arm_confirmation(session, resources);
            }
        }
    }
}

mod context;
mod edge_treatment;
mod face_inputs;
mod profile_targets;
pub use profile_targets::ProfileTarget;
mod fdm;
mod gear_placement;
mod groups;
mod legacy;
mod operation_interaction;
mod operations;
mod panel_points;
mod placement_interaction;
mod preparation;
mod stock;
pub use operation_interaction::OperationViewport;
mod profile_connection;
mod scale_interaction;
mod screw_connection;
#[cfg(test)]
mod screw_connection_tests;
mod surface_structure;
pub use placement_interaction::PlacementViewportResult;
#[cfg(test)]
mod architecture_tests;
#[cfg(test)]
mod compound_cutout_tests;
mod proof;
mod sheet;
mod termination;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod wood_box_tests;

#[cfg(test)]
mod panel_points_tests;
#[cfg(test)]
mod placement_tests;

#[cfg(test)]
mod drag_snap_tests;
#[cfg(test)]
mod face_entry_tests;
#[cfg(test)]
mod gizmo_entry_tests;

#[cfg(test)]
mod scale_tests;

mod advanced;

#[cfg(test)]
mod chamfer_tests;

#[cfg(test)]
mod advanced_tests;

#[cfg(test)]
mod fence_tests;
#[cfg(test)]
mod gear_tests;
#[cfg(test)]
mod thread_tests;

#[cfg(test)]
mod automatic_operation_tests;
#[cfg(test)]
mod mechanical_part_tests;

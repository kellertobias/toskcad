//! Shared, source-bound target acquisition for implemented modeling commands.
//! Selection is local UI state; only the model controller can commit geometry.
use super::*;
use crate::{modeling::ModelingTool, viewport::SceneFeed};
use multicad_core::project_file::{ContentHash, ProjectResources};
use std::collections::BTreeSet;

const PICK_PANELING_SOURCE: &str = "Select an existing panel";

pub(super) struct Acquisition {
    tool: ModelingTool,
    channel: Channel,
    document: EntityId,
    revision: u64,
    source: ContentHash,
    session_guard: Prepared,
    started: bool,
    split_generation: Option<u64>,
    split_scene: Option<crate::viewport::SceneStamp>,
    /// Boolean: bodies in the order they were picked before the form opened.
    picked: Vec<EntityId>,
    /// Extrude / Revolve: the profiles last handed to the open form.
    profile_target: Option<crate::modeling::ProfileTarget>,
}
impl Acquisition {
    fn profiles(&self) -> bool {
        matches!(self.tool, ModelingTool::Extrude | ModelingTool::Revolve)
    }
    pub(super) fn viewport_pick_label(&self) -> &'static str {
        match self.tool {
            ModelingTool::Extrude | ModelingTool::Revolve => "Closed sketch area or planar surface",
            ModelingTool::AttachedPaneling => "Existing panel",
            ModelingTool::Split => "Body, surface or construction plane",
            _ => "Parts (whole bodies)",
        }
    }
    fn accepts(&self, document: &Document, id: EntityId) -> bool {
        if self.tool == ModelingTool::AttachedPaneling {
            return multicad_core::model::paneling_source(document, id).is_some();
        }
        match document.get(id).map(|e| &e.data) {
            Some(EntityData::Sketch { .. }) => self.profiles(),
            Some(EntityData::Plane { .. }) => self.tool == ModelingTool::Split,
            Some(EntityData::Extension { .. })
                if document
                    .get(id)
                    .is_some_and(multicad_core::model::imports::is_mesh_reference) =>
            {
                self.tool == ModelingTool::Move
            }
            // Surface bodies cut (CAD-366) and move rigidly (CAD-454).
            Some(EntityData::Extension { .. })
                if multicad_core::model::imports::read_step_surface(document, id).is_ok() =>
            {
                matches!(self.tool, ModelingTool::Split | ModelingTool::Move)
            }
            Some(EntityData::Part { .. }) => !self.profiles(),
            Some(EntityData::Instance { component, .. }) => {
                matches!(
                    self.tool,
                    ModelingTool::Move
                        | ModelingTool::Copy
                        | ModelingTool::Align
                        | ModelingTool::Scale
                ) && (self.tool != ModelingTool::Scale
                    || matches!(
                        document.get(*component).map(|e| &e.data),
                        Some(EntityData::Part { .. })
                    ))
            }
            _ => false,
        }
    }
    fn minimum(&self) -> usize {
        if self.tool == ModelingTool::Split {
            0
        } else if self.tool == ModelingTool::Boolean {
            2
        } else {
            1
        }
    }
    fn maximum(&self) -> usize {
        if self.profiles()
            || matches!(
                self.tool,
                ModelingTool::Align
                    | ModelingTool::EdgeTreatment
                    | ModelingTool::AttachedPaneling
                    | ModelingTool::Advanced(_)
            )
        {
            1
        } else {
            128
        }
    }
    fn current(&self, session: &Session) -> bool {
        self.document == session.document().id()
            && self.revision == session.revision()
            && session.validate_preview(&self.session_guard).is_ok()
    }
}
/// Status of a tool-first Extrude / Revolve form before any profile.
const PICK_PROFILES: &str = "Pick one or more closed sketch areas or planar model faces in the viewer; Shift, Command or Control adds or removes. The preview follows each pick; Apply or Enter commits";
impl SketchEditor {
    /// Display guide for the Extrude arrow / Revolve handle and the straight
    /// sketch lines offered as explicit revolution axes. Display-only.
    pub(super) fn profile_guide(
        &self,
        document: &Document,
        revision: u64,
        sketch: EntityId,
        profiles: &[multicad_core::sketch_regions::RegionIntent],
    ) -> Result<crate::modeling::ProfileGuide, String> {
        let (solved, frame, _) = self
            .read_sketch(document, sketch, revision)
            .map_err(|error| error.to_string())?;
        let mut points = vec![];
        let mut lines = vec![];
        for geometry in &solved.geometry {
            let id = geometry.id();
            match geometry {
                Geometry::Line { a, b, .. } => {
                    points.extend([(id, *a), (id, *b)]);
                    lines.push(crate::modeling::GuideLine { id, a: *a, b: *b });
                }
                Geometry::Rectangle { a, b, .. } => {
                    let corners = [*a, [b[0], a[1]], *b, [a[0], b[1]]];
                    for i in 0..4 {
                        points.push((id, corners[i]));
                        lines.push(crate::modeling::GuideLine {
                            id,
                            a: corners[i],
                            b: corners[(i + 1) % 4],
                        });
                    }
                }
                Geometry::Circle {
                    center, radius_mm, ..
                } => {
                    for (du, dv) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                        points.push((id, [center[0] + du * radius_mm, center[1] + dv * radius_mm]));
                    }
                }
                Geometry::Arc { a, b, .. } => points.extend([(id, *a), (id, *b)]),
                Geometry::BSpline { poles, .. } => points.extend(poles.iter().map(|p| (id, *p))),
            }
        }
        let selected: Vec<EntityId> = profiles
            .iter()
            .flat_map(|region| region.outer.curves.iter().copied())
            .collect();
        let anchor = crate::modeling::profile_anchor(&points, &selected)
            .ok_or("The selected sketch has no solved geometry for the operation handle")?;
        Ok(crate::modeling::ProfileGuide {
            sketch,
            frame,
            anchor,
            lines,
        })
    }
    #[cfg(test)]
    pub(super) fn model_request_error_for_tests(&self, session: &Session) -> Option<String> {
        self.model.request_error_for_tests(session)
    }
    #[cfg(test)]
    pub(super) fn model_request_for_tests(
        &self,
        session: &Session,
    ) -> Option<crate::modeling::ModelRequest> {
        self.model.request_for_tests(session)
    }
    /// Extrude arrow / Revolve handle hosting. Returns whether the gizmo owns
    /// this pointer gesture so it is not also used for target acquisition.
    pub(super) fn operation_viewport(
        &mut self,
        ui: &mut egui::Ui,
        response: &egui::Response,
        session: &mut Session,
        resources: &ProjectResources,
        rect: Rect,
    ) -> bool {
        let label = self.model.label();
        let result = self.model.operation_viewport(
            ui,
            session,
            resources,
            crate::modeling::OperationViewport {
                camera: self.camera,
                rect,
                start_allowed: response.hovered()
                    || response.dragged_by(egui::PointerButton::Primary),
            },
        );
        let owned = match result {
            Ok(result) => {
                match result.outcome {
                    Some(crate::modeling::ModelToolOutcome::Applied(parts)) => {
                        self.accept_model_outputs(parts, label, true);
                    }
                    Some(crate::modeling::ModelToolOutcome::Cancelled) => self.cancel_model(),
                    Some(crate::modeling::ModelToolOutcome::Placed { parts, .. }) => {
                        self.accept_model_outputs(parts, "Modeling", true)
                    }
                    Some(crate::modeling::ModelToolOutcome::StartFlangeSketch { .. }) | None => {}
                }
                result.input_owned
            }
            Err(error) => {
                self.message = error;
                true
            }
        };
        if self.model.pending() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        owned
    }
    /// Profiles for Extrude / Revolve: the explicitly chosen closed areas, or
    /// every closed area of a sketch selected as a whole.
    pub(super) fn profile_inputs(
        &self,
        document: &Document,
        revision: u64,
    ) -> Result<(EntityId, Vec<multicad_core::sketch_regions::RegionIntent>), String> {
        match self.selected_profiles(document, revision) {
            Ok(result) => Ok(result),
            Err(error) => {
                let Some(id) = self.selected else {
                    return Err(error);
                };
                // Only a sketch explicitly selected as a whole (tree or
                // viewer), not merely the open sketch, means all its areas.
                if self.whole_sketch != Some(id)
                    || !self.profiles.selected().is_empty()
                    || self.pending_profile_pick.is_some()
                    || !self.queued_profile_clicks.is_empty()
                {
                    return Err(error);
                }
                let presentation = self
                    .sketch_evaluation
                    .current(id)
                    .filter(|p| p.evaluated.is_current(document, revision))
                    .ok_or(error)?;
                let all: Vec<_> = presentation
                    .regions
                    .regions
                    .iter()
                    .map(|region| region.intent())
                    .collect();
                if all.is_empty() {
                    return Err("The selected sketch has no closed profile areas".into());
                }
                Ok((id, all))
            }
        }
    }
    /// Capability and conflict check, deliberately independent of selection.
    pub fn modeling_available(&self) -> bool {
        self.primitive_ready()
    }
    pub fn model_interaction_active(&self) -> bool {
        self.generator.is_some()
            || self.spatial_active()
            || self.model.active()
            || self.assembly.active() && !self.assembly.motion_preview()
            || self.transfer.active()
            || self.symbols.dirty()
            || self.acquisition.is_some()
    }
    /// Operation preset for the next Boolean form (ribbon Boolean menu).
    pub fn set_boolean_preset(&mut self, operation: Option<multicad_core::model::Operation>) {
        self.model.set_boolean_preset(operation);
    }
    pub fn boolean_preset(&self) -> Option<multicad_core::model::Operation> {
        self.model.boolean_preset()
    }
    pub fn boolean_operation(&self) -> Option<multicad_core::model::Operation> {
        self.model.boolean_operation()
    }
    pub fn awaiting_model_targets(&self) -> bool {
        self.acquisition.is_some() && !self.model.active()
    }
    pub(super) fn acquiring_profiles(&self) -> bool {
        self.acquisition.as_ref().is_some_and(Acquisition::profiles)
    }
    /// Room door, window or vertical-cutout tool. A wall Part selected in the
    /// tree or viewer is the starting wall; otherwise the first wall.
    pub fn begin_room_opening(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        tool: ModelingTool,
        channel: Channel,
    ) -> Result<(), String> {
        if !self.primitive_ready() {
            return Err(
                "Install native modeling and apply or cancel pending edits before placing an opening"
                    .into(),
            );
        }
        let document = session.document();
        let has_wall = multicad_core::model::walls(document).next().is_some();
        // A vertical cutout can also cut floor slabs alone (a shaft).
        let has_slab = multicad_core::model::slabs(document).next().is_some();
        if !has_wall && !(tool == ModelingTool::Cutout && has_slab) {
            return Err(if tool == ModelingTool::Cutout {
                "Draw a wall or a floor slab first, then place the cutout in it".into()
            } else {
                "Draw a wall first with Room → Wall, then place openings in it".into()
            });
        }
        let wall = self
            .tree_selection
            .iter()
            .find_map(|id| crate::modeling::ModelToolController::wall_of(session.document(), *id));
        self.finish()?;
        self.architecture.sync(document, session.revision());
        if !self.architecture.enabled
            && let Some(wall) = wall
        {
            let level = multicad_core::model::read_wall(document, wall)
                .map_err(|error| error.to_string())?
                .level;
            self.architecture.recall.level = level;
        }
        self.prepare_architecture_level(session)?;
        self.model
            .begin_opening(session, resources, tool, wall, channel)?;
        self.message = crate::localization::localized_format!(
            "{} · click a wall face in the viewport or enter the segment and offset",
            "{} · Eine Wandfläche in der Ansicht anklicken oder Segment und Versatz eingeben",
            tool.label()
        );
        Ok(())
    }
    pub(crate) fn topology_move_active(&self) -> bool {
        self.model.reshape_active()
    }

    fn begin_topology_move(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        hit: crate::viewport::Hit,
        channel: Channel,
    ) -> Result<(), String> {
        use multicad_core::{
            model::{BodyInput, ReshapeRequest, length},
            references::{AnalyticGeometry, GeometryIntent},
        };
        let scene = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()))
            .ok_or("Wait for the current model before moving topology")?;
        if !scene.is_full_model()
            || scene.model_evaluation().is_none_or(|info| {
                ContentHash::document(session.document()).ok() != Some(info.source_hash)
            })
        {
            return Err("Topology movement requires the complete current native model".into());
        }
        if !matches!(
            session
                .document()
                .get(hit.instance)
                .map(|entity| &entity.data),
            Some(EntityData::Part { .. })
        ) {
            return Err("Select a planar face, edge or vertex on the Part definition; a linked Instance moves as a whole".into());
        }
        let hit = scene
            .refresh_hit(&hit)
            .ok_or("Select a current native face, edge or vertex")?;
        if !matches!(
            scene.analytic_hit(&hit),
            Some(
                AnalyticGeometry::Plane { .. }
                    | AnalyticGeometry::Line { .. }
                    | AnalyticGeometry::Point { .. }
            )
        ) {
            return Err("Select a planar face, straight edge or vertex to reshape the part".into());
        }
        let input = BodyInput {
            body: hit.instance,
            producer: hit.geometry,
        };
        let source = scene
            .geometry_snapshot(input.producer)
            .ok_or("The selected Part has no current native producer")?;
        let selection = GeometryIntent::capture(&source, hit.key)?;
        let request = ReshapeRequest::new(input, selection, [0.; 3].map(length));
        self.finish()?;
        self.model
            .begin_reshape(session, resources, request, channel)?;
        self.show_inspector = true;
        self.message = "Drag a world axis to preview the reshaped part.".into();
        Ok(())
    }

    pub fn activate_model_tool(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        tool: ModelingTool,
        channel: Channel,
    ) -> Result<(), String> {
        self.activate_model_tool_with_args(session, resources, feed, tool, channel, &[])
    }
    pub(crate) fn activate_model_tool_with_args(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        tool: ModelingTool,
        channel: Channel,
        args: &[&str],
    ) -> Result<(), String> {
        if !self.modeling_available() {
            return Err("Apply or cancel the current edits before starting another tool".into());
        }
        if self.developed_viewport.is_some() {
            if tool != ModelingTool::Extrude {
                return Err("Fold the sheet to use other Model tools".into());
            }
            if self.developed_sketch_part(session.document()).is_none() {
                return Err(
                    "Select a developed sketch's closed area before starting Extrude".into(),
                );
            }
        }
        if tool == ModelingTool::Move
            && let Some(hit) = self.solid.selected_hit().filter(|hit| {
                use crate::viewport::PickFilter;
                use multicad_core::references::TopologyKind;
                matches!(
                    (self.solid.filter, hit.key.kind),
                    (PickFilter::Faces, TopologyKind::Face)
                        | (PickFilter::Edges, TopologyKind::Edge)
                        | (PickFilter::Vertices, TopologyKind::Vertex)
                )
            })
        {
            return self.begin_topology_move(session, resources, feed, hit.clone(), channel);
        }
        if matches!(
            tool,
            ModelingTool::Box | ModelingTool::Cylinder | ModelingTool::Sphere
        ) {
            return self.begin_primitive_with_args(session, resources, tool, channel, args);
        }
        if tool == ModelingTool::Thread {
            return self.begin_thread(session, resources, feed, channel);
        }
        if tool == ModelingTool::MechanicalPart {
            self.finish()?;
            self.model
                .begin_mechanical_part(session, resources, channel)?;
            self.message = "Hardware · configure a washer, nut or mounting envelope".into();
            return Ok(());
        }
        if tool == ModelingTool::SurfaceStructure {
            return self.begin_surface_structure(session, resources, feed, channel);
        }
        if tool == ModelingTool::ProfileConnection {
            let selected = self
                .tree_selection
                .iter()
                .copied()
                .chain(self.solid.selected_ids())
                .collect();
            self.finish()?;
            self.model
                .begin_profile_connection(session, resources, &selected, channel)?;
            self.message = "Profile connection · choose the two profile members, then pick grooves or an end in the viewer".into();
            return Ok(());
        }
        if tool == ModelingTool::ScrewConnection {
            self.finish()?;
            self.model
                .begin_screw_connection(session, resources, channel)?;
            self.message = "Screw connection · choose a mode, hardware and receiving face".into();
            return Ok(());
        }
        if tool == ModelingTool::Gear {
            self.finish()?;
            self.model.begin_gear(session, resources, channel)?;
            self.message = "Gear · configure its profile and axis".into();
            return Ok(());
        }
        if tool == ModelingTool::Fence {
            return self.begin_fence(session, resources, channel);
        }
        if tool == ModelingTool::Wall {
            return self.begin_wall(session, resources, channel);
        }
        if matches!(
            tool,
            ModelingTool::Door | ModelingTool::Window | ModelingTool::Cutout
        ) {
            return self.begin_room_opening(session, resources, tool, channel);
        }
        if tool == ModelingTool::Weld {
            return self.begin_weld(session, resources, channel);
        }
        if tool == ModelingTool::WeldSchedule {
            let scene = feed
                .visible()
                .filter(|_| feed.is_current(session.document().id(), session.revision()))
                .ok_or("Wait for the current model to open the weld schedule")?;
            let rows = scene.weld_schedule_rows()?;
            self.finish()?;
            self.model
                .begin_weld_schedule(session, resources, rows, channel)?;
            return Ok(());
        }
        if tool == ModelingTool::Connection {
            return self.begin_weld_connection(session, resources, channel);
        }
        if tool == ModelingTool::Member {
            return self.begin_weldment(session, resources, channel);
        }
        if tool == ModelingTool::Frame {
            return self.begin_frame(session, resources, channel);
        }
        if tool == ModelingTool::WoodBox {
            return self.begin_wood_box(session, resources, channel);
        }
        if tool == ModelingTool::Paneling {
            let selection = (self.tree_selection.len() == 1)
                .then(|| self.tree_selection.iter().next().copied())
                .flatten();
            self.finish()?;
            self.model
                .begin_paneling(session, resources, selection, channel)?;
            self.message =
                "Choose your stock, enter the wall size, then check where the pieces meet.".into();
            return Ok(());
        }
        if tool == ModelingTool::Cabinet {
            return self.begin_cabinet(session, resources, channel);
        }
        if tool == ModelingTool::Panel {
            return self.begin_panel(session, resources, channel);
        }
        if tool == ModelingTool::Joint {
            return self.begin_joint(session, resources, channel);
        }
        if tool == ModelingTool::Machining {
            return self.begin_machining(session, resources, channel);
        }
        if tool == ModelingTool::ShelfPins {
            return self.begin_shelf_pins(session, resources, channel);
        }
        if tool == ModelingTool::LooseTenon {
            return self.begin_loose_tenon(session, resources, channel);
        }
        if tool.fdm_kind().is_some() {
            return self.begin_fdm_aid_preset(session, resources, channel, tool);
        }
        if tool == ModelingTool::Sheet {
            return self.begin_sheet(session, resources, channel);
        }
        if tool == ModelingTool::Equipment {
            return self.begin_equipment(session, resources, channel);
        }
        if tool == ModelingTool::Plant {
            return self.begin_planting(session, resources, channel);
        }
        if tool == ModelingTool::Stair {
            return self.begin_stairs(session, resources, channel);
        }
        if let Some(kind) = tool.architecture_form() {
            return self.begin_architecture(session, resources, kind, channel);
        }
        if let Some(
            kind @ (crate::modeling::AdvancedKind::Sweep | crate::modeling::AdvancedKind::Loft),
        ) = tool.advanced_kind()
        {
            return self.begin_advanced_model(session, resources, feed, kind, channel);
        }
        if matches!(tool, ModelingTool::Extrude | ModelingTool::Revolve)
            && (self.pending_profile_pick.is_some() || !self.queued_profile_clicks.is_empty())
        {
            return Err("Wait for the current profile selections, then start the operation".into());
        }
        let sketches: Vec<_> = self
            .tree_selection
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    session.document().get(*id).map(|e| &e.data),
                    Some(EntityData::Sketch { .. })
                )
            })
            .collect();
        // Preserve whole-sketch selection for independent sketches. On a face,
        // Finish Sketch leaves a region-picking context; only explicitly
        // selecting the sketch in the tree requests every region.
        self.whole_sketch = match sketches.as_slice() {
            [id] if !self.editing
                && ((multicad_core::sketch_regions::supporting_face(session.document(), *id)
                    .is_none()
                    && super::developed_sheet::chart(session.document(), *id).is_none())
                    || self.whole_sketch == Some(*id)) =>
            {
                Some(*id)
            }
            _ => None,
        };
        let face_notice = if matches!(tool, ModelingTool::Extrude | ModelingTool::Revolve)
            && sketches.is_empty()
        {
            self.adopt_preselected_profile_faces(session.document(), session.revision())
                .map(|notice| format!("{} · {notice}", tool.label()))
        } else {
            self.profile_faces.clear();
            None
        };
        self.finish()?;
        let acquisition = Acquisition {
            tool,
            channel,
            document: session.document().id(),
            revision: session.revision(),
            source: ContentHash::document(session.document())?,
            session_guard: session
                .prepare(Request {
                    expected_revision: session.revision(),
                    actor: Actor::local(channel),
                    label: "Select modeling targets".into(),
                    edits: vec![],
                })
                .map_err(|e| e.to_string())?,
            started: false,
            split_generation: None,
            split_scene: None,
            picked: Vec::new(),
            profile_target: None,
        };
        let before = self.tree_selection.len();
        // The Part owning a preselected planar face is that face's context,
        // not an extra unused input.
        let face_owners: BTreeSet<EntityId> = self
            .profile_faces
            .iter()
            .flat_map(|pick| {
                let source = pick.face.source;
                session
                    .document()
                    .entities()
                    .filter_map(move |e| match &e.data {
                        EntityData::Part { features, .. } if features.contains(&source) => {
                            Some(e.id)
                        }
                        _ => None,
                    })
            })
            .collect();
        let owned = self
            .tree_selection
            .iter()
            .filter(|id| face_owners.contains(id))
            .count();
        self.tree_selection
            .retain(|id| acquisition.accepts(session.document(), *id));
        let incompatible = (before - self.tree_selection.len()).saturating_sub(owned);
        let mut notice = face_notice;
        if acquisition.profiles() {
            if self.tree_selection.len() > 1 {
                // One Extrude / Revolve feature reads profiles of one sketch.
                // Keep the whole selection visible and ask, never drop silently.
                notice = Some(format!(
                    "{} · {} sketches are selected; one feature uses the closed areas of one sketch. Keep one sketch selected (or choose its areas), then Apply",
                    tool.label(),
                    self.tree_selection.len()
                ));
                self.selected = None;
            } else {
                self.selected = self
                    .tree_selection
                    .first()
                    .copied()
                    .or(self.selected)
                    .filter(|id| acquisition.accepts(session.document(), *id));
                if let Some(id) = self.selected {
                    self.tree_selection = BTreeSet::from([id]);
                }
            }
            if incompatible > 0 && notice.is_none() {
                notice = Some(format!(
                    "{} · {incompatible} selected item(s) are neither sketch profiles nor planar model faces and were not used",
                    tool.label(),
                ));
            }
        } else {
            self.selected = None;
        }
        self.acquisition = Some(acquisition);
        self.message = if let Some(notice) = notice.clone() {
            notice
        } else if tool == ModelingTool::AttachedPaneling {
            PICK_PANELING_SOURCE.into()
        } else if tool == ModelingTool::EdgeTreatment {
            "Fillet / Chamfer · select one Part definition, then its edges. Linked occurrences follow; Instance-only treatment is unsupported".into()
        } else {
            format!(
                "{} · select compatible targets; Shift-click adds or removes",
                tool.label()
            )
        };
        self.advance_model_targets(session, resources, feed, true);
        if let Some(notice) = notice
            && !self.message.starts_with(&notice)
        {
            self.message = format!("{notice}\n{}", self.message);
        }
        Ok(())
    }
    pub(super) fn reconcile_acquisition(&mut self, session: &Session) {
        if self
            .acquisition
            .as_ref()
            .is_some_and(|a| !a.current(session))
        {
            self.acquisition = None;
            self.model.cancel();
            self.message =
                "The source changed · transform cancelled; select the current objects again".into();
        }
    }
    pub(super) fn accept_target_selection(
        &mut self,
        document: &Document,
        selection: &BTreeSet<EntityId>,
    ) -> bool {
        let Some(a) = &self.acquisition else {
            return true;
        };
        if selection.len() > a.maximum() || selection.iter().any(|id| !a.accepts(document, *id)) {
            self.message = if a.tool == ModelingTool::AttachedPaneling {
                PICK_PANELING_SOURCE.into()
            } else if a.tool == ModelingTool::EdgeTreatment {
                "Choose one Part definition. Linked occurrences follow; a placed Instance cannot be treated independently".into()
            } else if a.profiles() {
                "Select one sketch, then choose its closed areas".into()
            } else if a.maximum() == 1 {
                "Select one compatible Part or Instance".into()
            } else {
                "Select compatible Parts or Instances; Shift adds or removes targets".into()
            };
            return false;
        }
        true
    }
    pub(super) fn advance_model_targets(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        confirm: bool,
    ) {
        let Some(mut a) = self.acquisition.take() else {
            return;
        };
        if !a.current(session) {
            self.model.cancel();
            self.message = "The source changed · select current targets again".into();
            return;
        }
        if a.profiles() {
            self.advance_profile_form(session, resources, a);
            return;
        }
        if a.started && a.tool == ModelingTool::Split {
            if confirm && let Err(error) = self.model.confirm_split(session.document()) {
                self.message = error;
            }
            if let Some((generation, _, selected)) = self.model.split_selection() {
                let mut sync = false;
                if a.split_generation != Some(generation) {
                    self.tree_selection = selected;
                    a.split_generation = Some(generation);
                    sync = true;
                } else if self.tree_selection != selected {
                    if let Err(error) = self
                        .model
                        .retarget_split(session.document(), &self.tree_selection)
                    {
                        self.message = error;
                        self.tree_selection = selected;
                    }
                    a.split_generation = self
                        .model
                        .split_selection()
                        .map(|(generation, _, _)| generation);
                    sync = true;
                }
                if let Some(scene) = feed
                    .visible()
                    .filter(|_| feed.is_current(a.document, a.revision))
                    .filter(|scene| sync || a.split_scene != Some(scene.stamp()))
                {
                    a.split_scene = Some(scene.stamp());
                    let bodies = self
                        .tree_selection
                        .iter()
                        .copied()
                        .filter(|id| {
                            matches!(
                                session.document().get(*id).map(|entity| &entity.data),
                                Some(EntityData::Part { .. })
                            )
                        })
                        .collect();
                    if let Err(error) = self.solid.select_source_entities(
                        session.document(),
                        session.revision(),
                        scene,
                        &bodies,
                    ) {
                        self.message = error;
                    }
                }
            }
            self.acquisition = Some(a);
            return;
        }
        if a.started && a.tool == ModelingTool::Boolean {
            self.follow_boolean_selection(session, feed, &mut a);
            self.acquisition = Some(a);
            return;
        }
        if a.started {
            if let Some(scene) = feed
                .visible()
                .filter(|_| feed.is_current(a.document, a.revision))
            {
                let scaling = a.tool == ModelingTool::Scale;
                let targets = if scaling {
                    self.model.scale_targets()
                } else {
                    self.model.placement_targets()
                };
                let result = if targets == Some(&self.tree_selection) {
                    Ok(())
                } else if scaling {
                    self.model
                        .retarget_scale(session, resources, scene, &self.tree_selection)
                } else {
                    self.model
                        .retarget_placement(session, resources, scene, &self.tree_selection)
                };
                if let Err(error) = result {
                    self.message = error;
                    let targets = if scaling {
                        self.model.scale_targets()
                    } else {
                        self.model.placement_targets()
                    };
                    if let Some(targets) = targets {
                        self.tree_selection = targets.clone();
                        if let Err(error) = self.solid.select_source_entities(
                            session.document(),
                            session.revision(),
                            scene,
                            &self.tree_selection,
                        ) {
                            self.message = error;
                        }
                    }
                }
            }
            self.acquisition = Some(a);
            return;
        }
        if let Some(info) = feed
            .visible()
            .filter(|_| feed.is_current(a.document, a.revision))
            .and_then(|scene| scene.model_evaluation())
            && info.source_hash != a.source
        {
            self.message = "The native source receipt changed · wait for the current model".into();
            self.acquisition = Some(a);
            return;
        }
        if a.tool == ModelingTool::Boolean {
            // Record single picks in order. Several bodies arriving at once
            // (a pre-selection or box select) have no pick order; the form
            // lists those in list order after the recorded picks.
            a.picked.retain(|id| self.tree_selection.contains(id));
            let new: Vec<_> = self
                .tree_selection
                .iter()
                .copied()
                .filter(|id| !a.picked.contains(id))
                .collect();
            if let [id] = new.as_slice() {
                a.picked.push(*id);
            }
        }
        let enough =
            self.tree_selection.len() >= a.minimum() && self.tree_selection.len() <= a.maximum();
        let ready = enough
            && (confirm
                || matches!(
                    a.tool,
                    ModelingTool::Boolean
                        | ModelingTool::Move
                        | ModelingTool::Split
                        | ModelingTool::Copy
                        | ModelingTool::Align
                        | ModelingTool::Scale
                        | ModelingTool::EdgeTreatment
                        | ModelingTool::AttachedPaneling
                        | ModelingTool::Advanced(_)
                ));
        if !ready {
            self.acquisition = Some(a);
            return;
        }
        let result = match a.tool {
            ModelingTool::Advanced(kind) => {
                self.begin_advanced_model(session, resources, feed, kind, a.channel)
            }
            ModelingTool::EdgeTreatment => {
                self.begin_edge_treatment(session, resources, feed, a.channel)
            }
            ModelingTool::AttachedPaneling => {
                let source = self
                    .tree_selection
                    .first()
                    .and_then(|id| multicad_core::model::paneling_source(session.document(), *id));
                source
                    .ok_or_else(|| PICK_PANELING_SOURCE.into())
                    .and_then(|source| {
                        self.begin_paneling_on(session, resources, source, a.channel)
                    })
            }
            ModelingTool::Scale => self.begin_scale(session, resources, feed, a.channel),
            ModelingTool::Move | ModelingTool::Copy => self.begin_placement(
                session,
                resources,
                feed,
                if a.tool == ModelingTool::Copy {
                    crate::modeling::PlacementMode::Copy
                } else {
                    crate::modeling::PlacementMode::Move
                },
                a.channel,
            ),
            ModelingTool::Align => self.begin_alignment(session, resources, feed, a.channel),
            ModelingTool::Boolean => self
                .begin_boolean(session, resources, feed, a.channel)
                .map(|()| self.model.prefer_boolean_order(&a.picked)),
            ModelingTool::Split => self.begin_split(session, resources, feed, a.channel),
            _ => unreachable!("primitives have no target acquisition"),
        };
        match result {
            Ok(())
                if matches!(
                    a.tool,
                    ModelingTool::Boolean
                        | ModelingTool::Move
                        | ModelingTool::Copy
                        | ModelingTool::Scale
                        | ModelingTool::Split
                ) =>
            {
                a.started = true;
                self.acquisition = Some(a);
            }
            Ok(()) => {}
            Err(error) => {
                self.message = error;
                self.acquisition = Some(a);
            }
        }
    }
    /// CAD-408: while Boolean is open, the viewer / browser selection and
    /// the Inspector lists stay one selection. A list edit moves the viewer
    /// selection; a viewer or browser pick updates the lists.
    fn follow_boolean_selection(
        &mut self,
        session: &Session,
        feed: &SceneFeed,
        a: &mut Acquisition,
    ) {
        let Some((generation, chosen)) = self.model.boolean_selection() else {
            return;
        };
        let parts: std::collections::BTreeSet<_> = self
            .tree_selection
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    session.document().get(*id).map(|entity| &entity.data),
                    Some(EntityData::Part { .. })
                )
            })
            .collect();
        let mut sync = false;
        if a.split_generation != Some(generation) {
            a.split_generation = Some(generation);
            self.tree_selection = chosen;
            sync = true;
        } else if parts != chosen {
            self.model.sync_boolean_selection(&parts);
            if let Some((_, chosen)) = self.model.boolean_selection() {
                self.tree_selection = chosen;
            }
            sync = true;
        }
        if let Some(scene) = feed
            .visible()
            .filter(|_| feed.is_current(a.document, a.revision))
            .filter(|scene| sync || a.split_scene != Some(scene.stamp()))
        {
            a.split_scene = Some(scene.stamp());
            if let Err(error) = self.solid.select_source_entities(
                session.document(),
                session.revision(),
                scene,
                &self.tree_selection,
            ) {
                self.message = error;
            }
        }
    }
    /// Extrude / Revolve (CAD-400): the form opens at once, also before any
    /// profile is picked, and every later pick or selection change replaces
    /// its profiles live. Apply or Enter in the form commits.
    fn advance_profile_form(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        mut a: Acquisition,
    ) {
        if a.started && !self.model.active() {
            // The form was closed by its own Cancel or a commit elsewhere.
            return;
        }
        let document = session.document();
        let revision = session.revision();
        let waiting = self.pending_profile_pick.is_some()
            || !self.queued_profile_clicks.is_empty()
            || self.profile_faces.is_empty()
                && self.selected.is_some_and(|id| {
                    self.sketch_evaluation
                        .current(id)
                        .is_none_or(|p| !p.evaluated.is_current(document, revision))
                });
        if waiting && a.started {
            self.acquisition = Some(a);
            return;
        }
        let (target, missing) = if waiting {
            (None, "Waiting for the current sketch profiles…".to_string())
        } else {
            self.profile_target(session, a.tool)
        };
        let label = a.tool.label();
        if !a.started {
            let opened = match &target {
                Some(_) => self.begin_profile_model(session, resources, a.tool, a.channel),
                None => Err(missing.clone()),
            };
            if let Err(reason) = opened {
                let pending = self.finish().and_then(|()| {
                    self.model.begin_pending_profiles(
                        session,
                        resources,
                        a.tool,
                        reason.clone(),
                        a.channel,
                    )
                });
                if let Err(error) = pending {
                    self.message = error;
                    self.acquisition = Some(a);
                    return;
                }
                if a.tool == ModelingTool::Extrude
                    && let Some(scene) = self.display_scene.as_deref()
                {
                    let _ = self.model.set_extrusion_context(session, resources, scene);
                }
                self.message = format!("{label} · {reason}");
            }
            a.started = true;
            a.profile_target = target;
            self.acquisition = Some(a);
            return;
        }
        if target != a.profile_target {
            a.profile_target = target.clone();
            if let Err(error) =
                self.model
                    .retarget_profiles(session, target.clone(), missing.clone())
            {
                let _ = self.model.retarget_profiles(session, None, error.clone());
                self.message = format!("{label} · {error}");
            } else {
                self.profile_form_feedback(session, resources, a.tool, target.as_ref(), &missing);
            }
        }
        if a.tool == ModelingTool::Extrude
            && let Some(crate::modeling::ProfileTarget::Sketch { sketch, .. }) = &target
        {
            let extension = self.authored_sheet_extension_profile(document, revision, *sketch);
            self.model.set_sheet_extension_profile(*sketch, extension);
        }
        self.acquisition = Some(a);
    }
    /// The profiles the current selection describes, or why there are none.
    fn profile_target(
        &self,
        session: &Session,
        tool: ModelingTool,
    ) -> (Option<crate::modeling::ProfileTarget>, String) {
        use crate::modeling::ProfileTarget;
        let document = session.document();
        let revision = session.revision();
        if !self.profile_faces.is_empty() {
            if self.profile_inputs(document, revision).is_ok() {
                return (
                    None,
                    "Use either closed areas of one sketch or planar model faces in one operation; clear one of the selections".into(),
                );
            }
            return match self.profile_face_inputs(revision) {
                Ok(faces) => (Some(ProfileTarget::Faces(faces)), String::new()),
                Err(error) => (None, error),
            };
        }
        match self.profile_inputs(document, revision) {
            Ok((sketch, _))
                if tool == ModelingTool::Revolve
                    && super::developed_sheet::chart(document, sketch).is_some() =>
            {
                (
                    None,
                    "Developed sketches support Extrude Cut through sheet".into(),
                )
            }
            Ok((sketch, regions)) => (
                Some(ProfileTarget::Sketch { sketch, regions }),
                String::new(),
            ),
            Err(error) => {
                if tool == ModelingTool::Extrude
                    && let Some(sketch) = self.selected
                    && let Some(region) =
                        self.authored_sheet_extension_profile(document, revision, sketch)
                {
                    return (
                        Some(ProfileTarget::SheetExtension { sketch, region }),
                        String::new(),
                    );
                }
                let unspecific = matches!(
                    error.as_str(),
                    "Select a sketch profile" | "Select one or more closed profile areas"
                );
                let reason = self
                    .selected
                    .and_then(|id| self.closed_area_refusal(session, id))
                    .or((!unspecific).then_some(error))
                    .unwrap_or_else(|| PICK_PROFILES.into());
                (None, reason)
            }
        }
    }
    /// Display guide and status line after the form's profiles changed.
    fn profile_form_feedback(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        tool: ModelingTool,
        target: Option<&crate::modeling::ProfileTarget>,
        missing: &str,
    ) {
        use crate::modeling::ProfileTarget;
        let label = tool.label();
        let (guide, what) = match target {
            None => {
                self.message = format!("{label} · {missing}");
                return;
            }
            Some(ProfileTarget::Sketch { sketch, regions }) => (
                (super::developed_sheet::chart(session.document(), *sketch).is_none())
                    .then(|| {
                        self.profile_guide(session.document(), session.revision(), *sketch, regions)
                            .ok()
                    })
                    .flatten(),
                format!("{} closed area(s)", regions.len()),
            ),
            Some(ProfileTarget::SheetExtension { .. }) => {
                if let Some(scene) = self.display_scene.as_deref() {
                    let _ = self.model.set_extrusion_context(session, resources, scene);
                }
                self.message = "Extrude · preview the sheet edge extension".into();
                return;
            }
            Some(ProfileTarget::Faces(faces)) => (
                self.profile_face_guide(),
                format!("{} planar face(s)", faces.len()),
            ),
        };
        if tool == ModelingTool::Extrude
            && let Some(scene) = self.display_scene.as_deref()
        {
            let _ = self.model.set_extrusion_context(session, resources, scene);
        }
        if let Some(guide) = guide {
            self.model.set_profile_guide(guide);
        }
        self.message = if tool == ModelingTool::Revolve {
            format!(
                "{label} · {what} · Shift, Command or Control adds or removes · choose the axis, set the angle, then Apply or press Enter"
            )
        } else {
            format!(
                "{label} · {what} · Shift, Command or Control adds or removes · drag the arrow or type a signed distance, then Apply or press Enter"
            )
        };
    }
    pub(super) fn placement_basis(
        &self,
        session: &Session,
    ) -> Result<crate::modeling::GizmoBasis, String> {
        if self.model.reshape_active() {
            return Ok(crate::modeling::GizmoBasis::default());
        }
        if self.model.placement_active()
            && let Some(frame) = self.model_coordinates.frame()
        {
            return self.resolve_model_transform_frame(session, frame);
        }
        let frame = match self.coordinates {
            Coordinates::Object if self.model.mesh_placement_active() => Datum::Xy.frame(),
            Coordinates::World => Datum::Xy.frame(),
            Coordinates::Custom(_) => self.basis(session.document(), session.revision())?,
            Coordinates::Object => {
                let scene = self
                    .display_scene
                    .as_deref()
                    .ok_or("Wait for current native geometry")?;
                let targets = self
                    .model
                    .placement_targets()
                    .or_else(|| self.model.scale_targets())
                    .ok_or("Start Move / Copy or Scale first")?;
                return crate::modeling::object_gizmo_basis(
                    session.document(),
                    session.revision(),
                    scene,
                    targets,
                )
                .map(|resolved| resolved.basis);
            }
        };
        Ok(crate::modeling::GizmoBasis {
            axes: [frame.u, frame.v, frame.n],
        })
    }
    /// Returns true when this stage owns the Inspector instead of a model form.
    pub(super) fn target_inspector_title(&self) -> Option<&'static str> {
        let acquisition = self
            .acquisition
            .as_ref()
            .filter(|acquisition| !acquisition.started)?;
        Some(if acquisition.tool == ModelingTool::Boolean {
            match self.model.boolean_preset() {
                Some(multicad_core::model::Operation::Join) => "Join",
                Some(multicad_core::model::Operation::Intersect) => "Intersect",
                Some(multicad_core::model::Operation::Cut) => "Subtract",
                _ => "Boolean",
            }
        } else {
            acquisition.tool.label()
        })
    }

    pub(super) fn target_inspector(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
    ) -> bool {
        let Some(a) = &self.acquisition else {
            return false;
        };
        if a.started
            && (matches!(a.tool, ModelingTool::Split | ModelingTool::Boolean) || a.profiles())
        {
            return false;
        }
        if a.started {
            ui.small(if a.tool == ModelingTool::Scale { "Shift-click objects to add/remove targets. Drag the center for all axes, squares for one axis, or planar handles for two. Hold Shift during the drag to step. Option/Alt copies." } else { "Shift-click objects to add/remove targets. Drag arrows, planes or rings. Option/Alt creates a copy." });
            ui.separator();
            return false;
        }
        if a.tool == ModelingTool::Boolean {
            // CAD-408: plain words; the form opens once two bodies are chosen.
            let hint = match self.model.boolean_preset() {
                Some(multicad_core::model::Operation::Join) => {
                    "Select two or more bodies to join in the viewer or the browser. Shift-click adds or removes a body."
                }
                Some(multicad_core::model::Operation::Intersect) => {
                    "Select two or more bodies to intersect in the viewer or the browser. Shift-click adds or removes a body."
                }
                Some(multicad_core::model::Operation::Cut) => {
                    "Select the body to cut and the bodies to cut away in the viewer or the browser. Shift-click adds or removes a body."
                }
                _ => {
                    "Select two or more bodies in the viewer or the browser. Shift-click adds or removes a body."
                }
            };
            ui.label(crate::localization::text(hint));
        }
        if a.tool == ModelingTool::AttachedPaneling {
            ui.label(crate::localization::text(PICK_PANELING_SOURCE));
        } else if a.tool != ModelingTool::Boolean {
            ui.label(if a.tool==ModelingTool::EdgeTreatment {"Select one Part definition in the tree or viewer, then its native edges. Linked occurrences follow; Instance-only treatment is unsupported."} else if a.profiles() { "Select a sketch in the tree, then choose one or more closed areas below or in the viewer. Or click planar model faces in the viewer (Shift, Command or Control adds)." } else { "Select objects in the tree or viewer. Shift-click adds or removes a target." });
        }
        if a.profiles() && !self.profile_faces.is_empty() {
            ui.small(crate::localization::localized_format!(
                "{} planar face(s) selected as profiles",
                "{} planare Flächen als Profile ausgewählt",
                self.profile_faces.len()
            ));
        }
        ui.small(crate::localization::localized_format!(
            "{} selected",
            "{} ausgewählt",
            self.tree_selection.len()
        ));
        let profiles = a.profiles();
        if profiles && let Some(id) = self.selected {
            if let Some(p) = self.sketch_evaluation.current(id).filter(|p| {
                p.evaluated
                    .is_current(session.document(), session.revision())
            }) {
                if self.profiles.show(ui, id, &p.regions) {
                    self.whole_sketch = None;
                }
            } else {
                ui.small(crate::localization::text(
                    "Waiting for current solved profiles…",
                ));
            }
        }
        if !feed.is_current(session.document().id(), session.revision()) && !profiles {
            ui.small(crate::localization::text(
                "Waiting for the current native model…",
            ));
        }
        let enough = self
            .acquisition
            .as_ref()
            .is_some_and(|a| self.tree_selection.len() >= a.minimum());
        let ready = if profiles {
            self.acquisition
                .as_ref()
                .is_some_and(|target| self.profile_target(session, target.tool).0.is_some())
        } else {
            enough && feed.is_current(session.document().id(), session.revision())
        };
        let clicked = crate::inspector_actions::row(
            ui,
            crate::inspector_actions::Owner::Targets,
            None,
            crate::inspector_actions::Button::new(
                crate::localization::text("Use selected targets"),
                ready,
                "Open the same modeling controls as selection-first entry",
            ),
            crate::inspector_actions::Button::new(
                crate::localization::text("Cancel tool"),
                true,
                "Leave selection mode without changing the document",
            ),
        );
        if clicked.apply {
            self.advance_model_targets(session, resources, feed, true);
        }
        if clicked.cancel {
            self.cancel_model();
        }
        true
    }
    pub(super) fn target_viewport(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        session: &Session,
        resources: &ProjectResources,
        feed: &SceneFeed,
        rect: Rect,
    ) {
        let Some(a) = &self.acquisition else {
            return;
        };
        if !response.clicked() {
            return;
        }
        let Some(pointer) = response.interact_pointer_pos() else {
            return;
        };
        let modifiers = crate::selection_input::click_modifiers(ui, response);
        if a.profiles() {
            let label = a.tool.label();
            let toggle = modifiers.shift || modifiers.command || modifiers.ctrl;
            let current = feed
                .visible()
                .filter(|_| feed.is_current(session.document().id(), session.revision()))
                .cloned();
            if let Some((id, point)) =
                self.sketch_area_under_pointer(session, current.as_deref(), rect, pointer)
            {
                // A finished sketch's closed area: choose that sketch and area.
                if self.selected != Some(id) {
                    self.selected = Some(id);
                    self.whole_sketch = None;
                    self.profiles.clear();
                }
                self.tree_selection = BTreeSet::from([id]);
                self.profile_faces.clear();
                if let Err(error) = self.enqueue_profile_click(
                    session.document(),
                    session.revision(),
                    id,
                    point,
                    toggle,
                ) {
                    self.message = error;
                }
                return;
            }
            let selected_plane = self.selected.and_then(|id| {
                let (_, frame, _) = self
                    .read_sketch(session.document(), id, session.revision())
                    .ok()?;
                Some((id, self.camera.on_plane(pointer, rect, frame)?))
            });
            // Outside every visible area, a planar model face is the next
            // profile, unless a developed sheet is shown flat.
            if self.developed_viewport.is_none()
                && let Some(scene) = &current
                && self.pick_profile_face(session, scene, rect, pointer, toggle)
            {
                if !self.profile_faces.is_empty() && self.selected.is_some() {
                    self.selected = None;
                    self.whole_sketch = None;
                    self.profiles.clear();
                    self.tree_selection.clear();
                }
                return;
            }
            if let Some((id, point)) = selected_plane {
                if let Err(error) = self.enqueue_profile_click(
                    session.document(),
                    session.revision(),
                    id,
                    point,
                    toggle,
                ) {
                    self.message = error;
                }
                return;
            }
            if current.is_none() {
                self.message = "Wait for current native geometry before selecting faces".into();
            } else if self.profile_faces.is_empty()
                && let Some(refusal) = self.refusal_under_pointer(session, rect, pointer)
            {
                self.message = format!("{label} · {refusal}");
            }
            return;
        }
        let Some(scene) = feed
            .visible()
            .filter(|_| feed.is_current(session.document().id(), session.revision()))
        else {
            self.message = "Wait for current native geometry before selecting targets".into();
            return;
        };
        let hit = scene.pick_screen_with(
            self.camera,
            rect,
            pointer,
            crate::viewport::PickOptions {
                filter: crate::viewport::PickFilter::Parts,
                include_hidden: false,
                section: self.solid.section.plane(),
            },
        );
        let Some(hit) = hit else {
            return;
        };
        let id = hit.instance;
        let mut selection = if modifiers.shift || modifiers.command || modifiers.ctrl {
            self.tree_selection.clone()
        } else {
            BTreeSet::new()
        };
        if !selection.insert(id) {
            selection.remove(&id);
        }
        if !self.accept_target_selection(session.document(), &selection) {
            return;
        }
        self.tree_selection = selection;
        self.selected = None;
        if let Err(error) = self.solid.select_source_entities(
            session.document(),
            session.revision(),
            scene,
            &self.tree_selection,
        ) {
            self.message = error;
        }
        self.advance_model_targets(session, resources, feed, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modeling::native_fixture::NativeBackend;
    use multicad_core::model::{
        self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length,
    };
    use std::time::{Duration, Instant};
    #[test]
    fn common_opening_tracks_selected_host_level_while_architecture_uses_active_level() {
        let (mut session, levels, _, _) = crate::architecture_view::tests::building();
        let ty = model::NewType::new(
            "Wall",
            model::NewTypeKind::Wall(model::WallTypeDefinition {
                thickness: length(200.),
                height: length(2500.),
                justification: model::Justification::Center,
                material: None,
            }),
        );
        let mut walls = Vec::new();
        for level in levels {
            let wall = model::WallRequest::new(
                "Wall",
                model::WallDefinition {
                    route: None,
                    tilt_deg: 0.,
                    stair_cut: None,
                    automatic_slab: false,
                    output: model::BodyOutput {
                        body: EntityId::new(),
                    },
                    wall_type: ty.id,
                    layer_placement: None,
                    path: vec![[length(0.), length(0.)], [length(6000.), length(0.)]],
                    closed: false,
                    level: Some(level),
                    base_z: length(0.),
                    thickness: None,
                    height: None,
                    justification: None,
                    openings: vec![],
                    cutouts: vec![],
                },
            );
            let types = if walls.is_empty() {
                vec![ty.clone()]
            } else {
                vec![]
            };
            let prepared = model::prepare_wall_change(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                &types,
                &model::WallChange::Create(&wall),
            )
            .unwrap();
            session.commit(prepared.prepared).unwrap();
            walls.push(wall);
        }
        let source = session.document().clone();
        let resources = ProjectResources::default();
        let mut editor = SketchEditor::default();
        editor.set_model_backend(Box::new(NativeBackend::new()));
        editor.restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: Some(levels[0]),
        });
        editor.tree_selection.insert(walls[1].body);
        editor
            .begin_room_opening(&session, &resources, ModelingTool::Door, Channel::Ui)
            .unwrap();
        let Some(crate::modeling::ModelRequest::Opening(command)) =
            editor.model_request_for_tests(&session)
        else {
            panic!("opening request")
        };
        assert_eq!(command.anchor, walls[1].feature);
        assert_eq!(
            editor.architecture_recall().level,
            Some(levels[1]),
            "Architecture must show the selected opening host's level on entry"
        );
        editor.set_architecture_active(true, &session);
        assert_eq!(editor.camera.target[2], 3000.);
        assert!(!editor.camera.perspective);
        editor.cancel_model();
        editor.restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: Some(levels[0]),
        });
        editor
            .begin_room_opening(&session, &resources, ModelingTool::Door, Channel::Ui)
            .unwrap();
        let Some(crate::modeling::ModelRequest::Opening(command)) =
            editor.model_request_for_tests(&session)
        else {
            panic!("opening request")
        };
        assert_eq!(command.anchor, walls[0].feature);
        editor.cancel_model();
        editor.set_architecture_active(false, &session);
        editor.restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: Some(EntityId::new()),
        });
        editor
            .begin_room_opening(&session, &resources, ModelingTool::Door, Channel::Ui)
            .unwrap();
        assert_eq!(
            editor.architecture_recall().level,
            Some(levels[1]),
            "an explicit readable host overrides stale local floor recall"
        );
        editor.set_architecture_active(true, &session);
        assert_eq!(editor.camera.target[2], 3000.);
        editor.cancel_model();
        assert_eq!(session.document(), &source);
    }
    fn fixture() -> (Session, SceneFeed, SketchEditor, [EntityId; 2]) {
        let mut session =
            Session::new(Document::new("Tool-first native objects").unwrap()).unwrap();
        let mut ids = [EntityId::new(); 2];
        for (i, id) in ids.iter_mut().enumerate() {
            let request = PrimitiveRequest::new(
                format!("Box {}", i + 1),
                PrimitiveParameters::Box {
                    size: [length(30.), length(30.), length(30.)],
                    frame: PrimitiveFrame {
                        origin: [length(i as f64 * 65.), length(0.), length(0.)],
                        ..Default::default()
                    },
                },
            );
            *id = request.body;
            let prepared = model::prepare_primitive(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                &request,
            )
            .unwrap();
            session.commit(prepared.prepared).unwrap();
        }
        let mut feed = SceneFeed::default();
        feed.set_backend(Box::new(NativeBackend::new()));
        let until = Instant::now() + Duration::from_secs(5);
        while !feed.is_current(session.document().id(), session.revision())
            && Instant::now() < until
        {
            feed.tick(session.document(), session.revision());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            feed.is_current(session.document().id(), session.revision()),
            "{:?}",
            feed.error()
        );
        let mut editor = SketchEditor::default();
        editor.set_model_backend(Box::new(NativeBackend::new()));
        (session, feed, editor, ids)
    }
    fn pointer_frame(
        ctx: &egui::Context,
        editor: &mut SketchEditor,
        session: &Session,
        feed: &SceneFeed,
        mut events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> Rect {
        let mut rect = Rect::NOTHING;
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800., 600.))),
                events,
                ..Default::default()
            },
            |ui| {
                let (r, response) =
                    ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
                rect = r;
                editor.target_viewport(ui, &response, session, &Default::default(), feed, r);
            },
        );
        output.textures_delta.clear();
        rect
    }
    fn click(
        ctx: &egui::Context,
        editor: &mut SketchEditor,
        session: &Session,
        feed: &SceneFeed,
        point: [f32; 3],
        rect: Rect,
        shift: bool,
    ) {
        let screen = editor.camera.project(point, rect);
        let pos = Pos2::new(screen[0], screen[1]);
        let modifiers = egui::Modifiers {
            shift,
            ..Default::default()
        };
        pointer_frame(
            ctx,
            editor,
            session,
            feed,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers,
                },
            ],
            modifiers,
        );
        // Release modifiers are authoritative even if Shift is released in the same frame.
        pointer_frame(
            ctx,
            editor,
            session,
            feed,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers,
            }],
            egui::Modifiers::NONE,
        );
    }
    #[test]
    fn native_tool_first_click_and_shift_toggle_match_selection_first_and_cancel_is_neutral() {
        let (session, feed, mut editor, ids) = fixture();
        let source = session.document().clone();
        let revision = session.revision();
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        assert!(editor.awaiting_model_targets());
        assert!(editor.has_pending_edits());
        let ctx = egui::Context::default();
        let rect = pointer_frame(
            &ctx,
            &mut editor,
            &session,
            &feed,
            vec![],
            Default::default(),
        );
        editor.camera.fit(&[[0., 0., 0.], [95., 30., 30.]], rect);
        click(
            &ctx,
            &mut editor,
            &session,
            &feed,
            [15., 15., 15.],
            rect,
            false,
        );
        assert!(editor.model.placement_active(), "{}", editor.message);
        assert_eq!(
            editor.model.placement_targets(),
            Some(&BTreeSet::from([ids[0]]))
        );
        click(
            &ctx,
            &mut editor,
            &session,
            &feed,
            [80., 15., 15.],
            rect,
            true,
        );
        assert_eq!(editor.model.placement_targets(), Some(&BTreeSet::from(ids)));
        click(
            &ctx,
            &mut editor,
            &session,
            &feed,
            [15., 15., 15.],
            rect,
            true,
        );
        assert_eq!(
            editor.model.placement_targets(),
            Some(&BTreeSet::from([ids[1]]))
        );
        click(
            &ctx,
            &mut editor,
            &session,
            &feed,
            [80., 15., 15.],
            rect,
            true,
        );
        assert_eq!(editor.model.placement_targets(), Some(&BTreeSet::new()));
        assert!(!editor.model_can_apply(&session, &Default::default()));
        editor.cancel_model();
        assert!(!editor.has_pending_edits());
        editor.tree_selection = BTreeSet::from([ids[1]]);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        assert_eq!(
            editor.model.placement_targets(),
            Some(&BTreeSet::from([ids[1]]))
        );
        editor.cancel();
        assert_eq!(session.document(), &source);
        assert_eq!(session.revision(), revision);
    }
    #[test]
    fn fit_retains_the_selected_native_target_after_transform_takes_ownership() {
        let (mut session, mut feed, mut editor, ids) = fixture();
        editor.tree_selection = BTreeSet::from([ids[0]]);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        assert!(editor.model.placement_active());
        editor.solid.clear();
        editor.request_fit();
        let ctx = egui::Context::default();
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1360., 860.))),
                ..Default::default()
            },
            |ui| editor.show_project(ui, &mut session, false, &mut feed, &Default::default()),
        )
        .drop_without_applying_deltas();
        for axis in 0..3 {
            assert!(
                (editor.camera.target[axis] - 15.).abs() < 1e-4,
                "{:?}",
                editor.camera.target
            );
        }
    }
    /// CAD-366 / CAD-454: a selected surface body is a target for Move and a
    /// cutter for Split, and nothing else.
    #[test]
    fn a_selected_surface_body_opens_move_and_split() {
        let (mut session, _, mut editor, ids) = fixture();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sheet.step");
        std::fs::write(
            &path,
            multicad_kernel::surface_fixtures::planar_sheet_step(&[
                [-5., -5., 10.],
                [35., -5., 10.],
                [35., 35., 10.],
                [-5., 35., 10.],
            ])
            .unwrap(),
        )
        .unwrap();
        let file = multicad_model::imports::read_step_file_with_backend(
            &path,
            multicad_model::GeometryBackend::Rust,
        )
        .unwrap();
        let imported = model::imports::prepare_step_import(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &file,
        )
        .unwrap();
        session.commit(imported.model.prepared).unwrap();
        let surface = imported.surfaces[0];
        let mut feed = SceneFeed::default();
        feed.set_backend(Box::new(NativeBackend::new()));
        let until = Instant::now() + Duration::from_secs(5);
        while !feed.is_current(session.document().id(), session.revision())
            && Instant::now() < until
        {
            feed.tick(session.document(), session.revision());
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(feed.is_current(session.document().id(), session.revision()));
        let ctx = egui::Context::default();
        let mut frame = |editor: &mut SketchEditor, session: &mut Session| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1360., 860.))),
                    ..Default::default()
                },
                |ui| editor.show_project(ui, session, false, &mut feed, &Default::default()),
            )
            .drop_without_applying_deltas();
        };
        editor.tree_selection = BTreeSet::from([surface]);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &SceneFeed::default(),
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        frame(&mut editor, &mut session);
        assert!(editor.model.placement_active(), "{}", editor.message);
        editor.cancel_model();
        assert!(
            !editor.accept_target_selection(session.document(), &BTreeSet::from([surface]))
                || editor.acquisition.is_none()
        );
        editor.tree_selection = BTreeSet::from([ids[0], surface]);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &SceneFeed::default(),
                ModelingTool::Split,
                Channel::Ui,
            )
            .unwrap();
        frame(&mut editor, &mut session);
        let Some(crate::modeling::ModelRequest::SurfaceSplit(request)) =
            editor.model_request_for_tests(&session)
        else {
            panic!(
                "Split takes the selected surface as its cutter: {}",
                editor.message
            )
        };
        assert_eq!(request.cutter, surface);
        assert_eq!(request.target.body, ids[0]);
        editor.cancel_model();
    }
    #[test]
    fn delayed_native_readiness_cannot_start_placement_while_measure_owns_input() {
        let (mut session, mut feed, mut editor, ids) = fixture();
        editor.tree_selection = BTreeSet::from([ids[0]]);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &SceneFeed::default(),
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        assert!(editor.awaiting_model_targets());
        editor.measurement.open();
        let ctx = egui::Context::default();
        let mut frame = |editor: &mut SketchEditor| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1360., 860.))),
                    ..Default::default()
                },
                |ui| editor.show_project(ui, &mut session, false, &mut feed, &Default::default()),
            )
            .drop_without_applying_deltas();
        };
        frame(&mut editor);
        assert!(editor.measurement.active());
        assert!(editor.awaiting_model_targets());
        assert!(!editor.model.active());
        editor.measurement.close();
        frame(&mut editor);
        assert!(editor.model.placement_active());
        editor.cancel_model();
    }
    #[test]
    fn supported_tools_enter_selection_without_targets_and_stale_source_cancels() {
        let (mut session, feed, mut editor, ids) = fixture();
        for tool in [
            ModelingTool::Move,
            ModelingTool::Copy,
            ModelingTool::Scale,
            ModelingTool::EdgeTreatment,
            ModelingTool::Align,
            ModelingTool::Boolean,
            ModelingTool::Split,
            ModelingTool::Extrude,
            ModelingTool::Revolve,
        ] {
            editor.tree_selection.clear();
            editor.selected = None;
            assert!(editor.modeling_available());
            editor
                .activate_model_tool(&session, &Default::default(), &feed, tool, Channel::Ui)
                .unwrap();
            if tool == ModelingTool::Split {
                assert!(!editor.awaiting_model_targets());
                assert!(editor.model.active());
                assert_eq!(
                    editor.model.split_selection().unwrap().1,
                    crate::modeling::SplitInputField::Targets
                );
            } else if matches!(tool, ModelingTool::Extrude | ModelingTool::Revolve) {
                // CAD-400: the profile form opens at once, still empty.
                assert!(!editor.awaiting_model_targets(), "{tool:?}");
                assert!(editor.model.active(), "{tool:?}: {}", editor.message);
                assert!(editor.model_request_for_tests(&session).is_none());
            } else {
                assert!(editor.awaiting_model_targets(), "{tool:?}");
            }
            assert!(!editor.accept_target_selection(
                session.document(),
                &BTreeSet::from([session.document().id()])
            ));
            editor.cancel_model();
        }
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Move,
                Channel::Ui,
            )
            .unwrap();
        let mut body = session.document().get(ids[0]).unwrap().clone();
        body.name = "Renamed".into();
        session
            .apply(Request {
                expected_revision: session.revision(),
                actor: Actor::local(Channel::Ui),
                label: "Rename target".into(),
                edits: vec![Mutation::Replace(body)],
            })
            .unwrap();
        let changed = session.document().clone();
        editor.reconcile_acquisition(&session);
        assert!(!editor.model_interaction_active());
        assert!(!editor.has_pending_edits());
        assert_eq!(session.document(), &changed);
    }
    fn split_frame(
        ctx: &egui::Context,
        editor: &mut SketchEditor,
        session: &mut Session,
        feed: &mut SceneFeed,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1360., 860.))),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| editor.show_project(ui, session, false, feed, &Default::default()),
        )
    }
    fn split_text(out: &egui::FullOutput, label: &str) -> Pos2 {
        out.shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Split text missing: {label}"))
    }
    fn split_click(
        ctx: &egui::Context,
        editor: &mut SketchEditor,
        session: &mut Session,
        feed: &mut SceneFeed,
        label: &str,
    ) {
        let out = split_frame(ctx, editor, session, feed, vec![]);
        let pos = split_text(&out, label);
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            split_frame(
                ctx,
                editor,
                session,
                feed,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
    }
    fn split_enter() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }
    fn choose_split_plane(
        ctx: &egui::Context,
        editor: &mut SketchEditor,
        session: &mut Session,
        feed: &mut SceneFeed,
    ) {
        split_click(ctx, editor, session, feed, "Plane");
        split_click(ctx, editor, session, feed, "Choose a plane");
        split_click(ctx, editor, session, feed, "XY · +Z normal");
    }
    #[test]
    fn split_tool_first_shows_both_fields_before_display_and_native_failure_then_cancel_changes_nothing()
     {
        let (mut session, _, mut editor, _) = fixture();
        let mut feed = SceneFeed::default();
        let before = session.document().clone();
        let revision = session.revision();
        editor.tree_selection.clear();
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Split,
                Channel::Ui,
            )
            .unwrap();
        assert!(editor.model.active());
        assert!(!editor.awaiting_model_targets());
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        for _ in 0..3 {
            split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![])
                .drop_without_applying_deltas();
        }
        let out = split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![]);
        split_text(&out, "Targets · 0 selected · active");
        split_text(&out, "Splitting tool · 0 selected");
        out.drop_without_applying_deltas();
        // Select source bodies without waiting for a display receipt; actual geometry still gates execution.
        let targets: BTreeSet<_> = session
            .document()
            .entities()
            .filter(|entity| matches!(entity.data, EntityData::Part { .. }))
            .map(|entity| entity.id)
            .collect();
        editor.tree_selection = targets;
        editor.advance_model_targets(&session, &Default::default(), &feed, false);
        choose_split_plane(&ctx, &mut editor, &mut session, &mut feed);
        // The explicitly chosen XY plane at zero is tangent to both boxes.
        split_frame(
            &ctx,
            &mut editor,
            &mut session,
            &mut feed,
            vec![split_enter()],
        )
        .drop_without_applying_deltas();
        let until = Instant::now() + Duration::from_secs(10);
        let mut failed = false;
        while Instant::now() < until {
            let out = split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![]);
            failed=out.shapes.iter().any(|shape|matches!(&shape.shape,egui::Shape::Text(text) if text.galley.text().contains("positive-volume")));
            out.drop_without_applying_deltas();
            if failed {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(failed, "invalid native plane must report failure");
        assert_eq!(session.document(), &before);
        assert_eq!(session.revision(), revision);
        split_click(&ctx, &mut editor, &mut session, &mut feed, "Cancel");
        assert!(!editor.model_interaction_active());
        assert_eq!(session.document(), &before);
    }
    #[test]
    fn split_enter_uses_native_validation_then_applies_two_targets_once_with_undo_redo() {
        let (mut session, mut feed, mut editor, ids) = fixture();
        let before = session.document().clone();
        let revision = session.revision();
        editor.tree_selection = BTreeSet::from(ids);
        editor
            .activate_model_tool(
                &session,
                &Default::default(),
                &feed,
                ModelingTool::Split,
                Channel::Ui,
            )
            .unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        for _ in 0..3 {
            split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![])
                .drop_without_applying_deltas();
        }
        choose_split_plane(&ctx, &mut editor, &mut session, &mut feed);
        let out = split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![]);
        let pos =
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    let bounds = node.bounds()?;
                    (node.role() == egui::accesskit::Role::TextInput && node.value() == Some("0"))
                        .then(|| {
                            Pos2::new(
                                ((bounds.x0 + bounds.x1) * 0.5) as f32,
                                ((bounds.y0 + bounds.y1) * 0.5) as f32,
                            )
                        })
                })
                .expect("plane offset input");
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            split_frame(
                &ctx,
                &mut editor,
                &mut session,
                &mut feed,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        split_frame(
            &ctx,
            &mut editor,
            &mut session,
            &mut feed,
            vec![
                egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: Some(egui::Key::A),
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                },
                egui::Event::Text("15 mm".into()),
            ],
        )
        .drop_without_applying_deltas();
        let Some(crate::modeling::ModelRequest::SplitOperation(request)) =
            editor.model_request_for_tests(&session)
        else {
            panic!("complete typed Split request")
        };
        assert_eq!(request.targets.len(), 2);
        assert_eq!(session.document(), &before);
        // Finish the offset edit by explicitly returning focus to the tool role.
        split_click(
            &ctx,
            &mut editor,
            &mut session,
            &mut feed,
            "Splitting tool · 1 selected · active",
        );
        split_frame(
            &ctx,
            &mut editor,
            &mut session,
            &mut feed,
            vec![split_enter()],
        )
        .drop_without_applying_deltas();
        let until = Instant::now() + Duration::from_secs(10);
        while session.revision() == revision && Instant::now() < until {
            split_frame(&ctx, &mut editor, &mut session, &mut feed, vec![])
                .drop_without_applying_deltas();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(session.revision(), revision + 1, "{}", editor.message);
        assert!(!editor.model_interaction_active());
        let after = session.document().clone();
        let native = multicad_model::Compiler::default()
            .compile(&after, session.revision())
            .unwrap();
        assert_eq!(native.snapshot().bodies.len(), 4);
        for target in &request.targets {
            for output in &target.outputs {
                assert!(
                    (native.solid(output.body).unwrap().volume_mm3().unwrap() - 13500.).abs()
                        < 1e-5
                );
            }
        }
        session
            .undo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(session.document(), &before);
        session
            .redo(session.revision(), Actor::local(Channel::Ui))
            .unwrap();
        assert_eq!(session.document(), &after);
    }
}

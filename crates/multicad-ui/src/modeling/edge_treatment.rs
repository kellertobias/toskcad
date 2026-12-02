//! One edge-treatment Inspector with explicit topology for sided chamfers.
mod command;
mod cutaway;
mod sides;
use super::{
    FormStamp, PreviewState, diagram,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{
    controls, egui,
    viewport::{Scene, SceneStamp},
};
pub use command::EdgeTreatmentCommand;
use multicad_core::{
    document::{Document, EntityId},
    model::{
        self, BodyInput, ChamferSettings, EdgeSide, EdgeTreatmentParameters, EdgeTreatmentProfile,
        EdgeTreatmentRequest,
    },
    project_file::ContentHash,
    references::{self, GeometryIntent, Resolution, TopologyKind},
};
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChamferMode {
    Symmetric,
    TwoDistances,
    DistanceAngle,
}
impl ChamferMode {
    fn label(self) -> &'static str {
        match self {
            Self::Symmetric => "Symmetric distances",
            Self::TwoDistances => "Two distances",
            Self::DistanceAngle => "Distance + angle",
        }
    }
}
/// The values a repeated Fillet / Chamfer starts with (CAD-413).
#[derive(Clone, Debug)]
pub(crate) struct EdgeTreatmentSettings {
    profile: EdgeTreatmentProfile,
    mode: ChamferMode,
    size: DimensionField,
    second: DimensionField,
    angle: DimensionField,
}
pub(super) struct EdgeTreatmentPanel {
    input: BodyInput,
    feature: EntityId,
    editing: bool,
    edges: Vec<GeometryIntent>,
    profile: EdgeTreatmentProfile,
    size: DimensionField,
    stamp: FormStamp,
    picking_available: bool,
    name: String,
    mode: ChamferMode,
    second: DimensionField,
    angle: DimensionField,
    sides: Vec<EdgeSide>,
    side_faces: Vec<GeometryIntent>,
    face_for: Option<EntityId>,
    cutaway: Option<(FormStamp, SceneStamp, Option<diagram::Diagram>)>,
}
impl EdgeTreatmentPanel {
    /// Profile and sizes, without the picked edges (CAD-413).
    pub(super) fn settings(&self) -> EdgeTreatmentSettings {
        EdgeTreatmentSettings {
            profile: self.profile,
            mode: self.mode,
            size: self.size.clone(),
            second: self.second.clone(),
            angle: self.angle.clone(),
        }
    }
    #[cfg(test)]
    pub(super) fn size_text(&self) -> &str {
        &self.size.text
    }
    /// Start from a previous treatment's profile and sizes (CAD-413).
    pub(super) fn restore(&mut self, settings: &EdgeTreatmentSettings) {
        self.profile = settings.profile;
        self.mode = settings.mode;
        self.size = settings.size.clone();
        self.second = settings.second.clone();
        self.angle = settings.angle.clone();
        self.stamp.changed();
    }
    pub fn new(
        document: &Document,
        revision: u64,
        scene: &Scene,
        body: EntityId,
        edges: Vec<GeometryIntent>,
    ) -> Result<Self, String> {
        if scene
            .model_evaluation()
            .is_none_or(|info| ContentHash::document(document).ok() != Some(info.source_hash))
        {
            return Err("Edge selection requires current source-bound native geometry".into());
        }
        let choice = super::body_choices::choices(document, revision, scene)?
            .into_iter()
            .find(|c| c.input.body == body)
            .ok_or(
                "Choose one current Part definition; Instance-only edge treatment is unsupported",
            )?;
        let mut panel = Self::from_source(
            choice.input,
            EntityId::new(),
            false,
            EdgeTreatmentParameters::default(),
            None,
            vec![],
            choice.label,
        )?;
        panel.set_edges(scene, &edges)?;
        panel.picking_available = true;
        Ok(panel)
    }
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let (source, captures) =
            model::read_edge_treatment(document, feature).map_err(|e| e.to_string())?;
        let name = document
            .get(source.input.body)
            .map_or("Missing Part", |e| e.name.as_str())
            .to_owned();
        Self::from_source(
            source.input,
            feature,
            true,
            source.parameters,
            source.chamfer,
            captures,
            name,
        )
    }
    fn from_source(
        input: BodyInput,
        feature: EntityId,
        editing: bool,
        parameters: EdgeTreatmentParameters,
        chamfer: Option<ChamferSettings>,
        captures: Vec<GeometryIntent>,
        name: String,
    ) -> Result<Self, String> {
        let (mode, second, angle, sides) = match chamfer {
            Some(ChamferSettings::TwoDistances { second, sides }) => {
                (ChamferMode::TwoDistances, second, model::angle(45.), sides)
            }
            Some(ChamferSettings::DistanceAngle { angle, sides }) => {
                (ChamferMode::DistanceAngle, model::length(2.), angle, sides)
            }
            None => (
                ChamferMode::Symmetric,
                model::length(2.),
                model::angle(45.),
                vec![],
            ),
        };
        let (edges, side_faces) = captures
            .into_iter()
            .partition(|c| c.kind == TopologyKind::Edge);
        Ok(Self {
            input,
            feature,
            editing,
            edges,
            profile: parameters.profile,
            size: DimensionField::from_dimension(&parameters.size, "mm")?,
            stamp: FormStamp::new(),
            picking_available: false,
            name,
            mode,
            second: DimensionField::from_dimension(&second, "mm")?,
            angle: DimensionField::from_dimension(&angle, "deg")?,
            sides,
            side_faces,
            face_for: None,
            cutaway: None,
        })
    }
    pub fn label(&self) -> &'static str {
        "Fillet / Chamfer"
    }
    /// The neutral instruction shown before the first edge is picked.
    pub fn pick_hint(&self) -> &'static str {
        if self.profile == EdgeTreatmentProfile::Chamfer {
            "Pick edges to chamfer"
        } else {
            "Pick edges to fillet"
        }
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn input(&self) -> &BodyInput {
        &self.input
    }
    pub fn edges(&self) -> &[GeometryIntent] {
        &self.edges
    }
    pub(super) fn set_cutaway_scene(&mut self, scene: Option<&Scene>) {
        let Some(scene) = scene else {
            self.cutaway = None;
            return;
        };
        if self
            .cutaway
            .as_ref()
            .is_some_and(|(form, receipt, _)| *form == self.stamp && *receipt == scene.stamp())
        {
            return;
        }
        let diagram = self
            .edges
            .first()
            .and_then(|edge| cutaway::diagram(scene, self.input.producer, self.feature, edge));
        self.cutaway = Some((self.stamp, scene.stamp(), diagram));
    }

    fn show_cutaway(&self, ui: &mut egui::Ui, preview: PreviewState<'_>, changed: bool) {
        let label = if self.edges.len() > 1 {
            "Cross-section for edge 1"
        } else {
            "Edge cross-section"
        };
        ui.strong(crate::localization::text(label));
        if !self.edges.is_empty() && (changed || matches!(preview, PreviewState::Pending { .. })) {
            ui.small(crate::localization::text("Updating cross-section…"));
        } else if preview.ready(self.stamp)
            && let Some((stamp, _, Some(diagram))) = &self.cutaway
            && *stamp == self.stamp
        {
            diagram::show(
                ui,
                "edge-cross-section",
                diagram,
                96.,
                Default::default(),
                &|_| String::new(),
            );
            ui.small(crate::localization::text("Dashed original, solid preview"));
        } else {
            ui.small(crate::localization::text("Cross-section unavailable"));
        }
    }
    /// CAD-410: edges are picked for as long as the tool is open; there is
    /// no separate step to start or finish picking.
    pub fn picking(&self) -> bool {
        self.picking_available
    }
    /// Auto-preview waits while nothing is picked or a side face is chosen.
    pub fn awaiting_pick(&self) -> bool {
        self.edges.is_empty() || self.face_for.is_some()
    }
    pub fn pick_kind(&self) -> Option<TopologyKind> {
        self.picking().then_some(if self.face_for.is_some() {
            TopologyKind::Face
        } else {
            TopologyKind::Edge
        })
    }
    pub fn pick_captures(&self) -> &[GeometryIntent] {
        if let Some(edge) = self.face_for {
            if let Some(face) = self
                .sides
                .iter()
                .find(|s| s.edge == edge)
                .and_then(|s| self.side_faces.iter().find(|c| c.id == s.face))
            {
                return std::slice::from_ref(face);
            }
            &[]
        } else {
            &self.edges
        }
    }
    pub fn set_picking_available(&mut self, available: bool) {
        self.picking_available = available;
    }
    pub fn stop_picking(&mut self) {
        self.face_for = None;
    }
    /// CAD-409: until the first edge is picked, an edge or face picked on
    /// another displayed body moves a new treatment to that body; size,
    /// profile and chamfer mode are kept. Afterwards the body is fixed.
    pub fn retarget(
        &mut self,
        document: &Document,
        revision: u64,
        scene: &Scene,
        body: EntityId,
        edges: &[GeometryIntent],
    ) -> Result<(), String> {
        if self.editing {
            return Err(format!(
                "This Fillet / Chamfer edits {}; pick one of its edges, or Cancel to treat another body",
                self.name
            ));
        }
        if !self.edges.is_empty() {
            return Err(self.locked_hint());
        }
        let choice = super::body_choices::choices(document, revision, scene)?
            .into_iter()
            .find(|c| c.input.body == body)
            .ok_or("Fillet / Chamfer treats Part bodies; pick an edge of a Part")?;
        validate_captures(scene, &choice.input, edges, TopologyKind::Edge)?;
        self.input = choice.input;
        self.name = choice.label;
        self.edges = edges.to_vec();
        self.sides.clear();
        self.side_faces.clear();
        self.face_for = None;
        self.stamp.changed();
        Ok(())
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Why a pick on another body is ignored once edges are picked.
    pub fn locked_hint(&self) -> String {
        format!(
            "Fillet / Chamfer edits {}; clear its picked edges to switch body",
            self.name
        )
    }
    pub fn set_edges(&mut self, scene: &Scene, edges: &[GeometryIntent]) -> Result<bool, String> {
        if edges.len() > model::MAX_TREATMENT_EDGES {
            return Err("Select at most 128 explicit Part edges".into());
        }
        validate_captures(scene, &self.input, edges, TopologyKind::Edge)?;
        if self.edges == edges {
            return Ok(false);
        }
        self.edges = edges.to_vec();
        self.prune_sides();
        self.stamp.changed();
        Ok(true)
    }
    pub fn set_pick_captures(
        &mut self,
        scene: &Scene,
        captures: &[GeometryIntent],
    ) -> Result<bool, String> {
        if self.face_for.is_some() {
            self.set_side_face(scene, captures)
        } else {
            self.set_edges(scene, captures)
        }
    }
    pub(super) fn remember(&mut self, command: &EdgeTreatmentCommand) {
        let request = match command {
            EdgeTreatmentCommand::Create(request) | EdgeTreatmentCommand::Edit(request) => request,
        };
        self.size.remember(&request.parameters.size);
        match &request.chamfer {
            Some(ChamferSettings::TwoDistances { second, .. }) => self.second.remember(second),
            Some(ChamferSettings::DistanceAngle { angle, .. }) => self.angle.remember(angle),
            None => {}
        }
    }
    fn parameters(&self, document: &Document) -> Result<EdgeTreatmentParameters, String> {
        let parameters = EdgeTreatmentParameters {
            profile: self.profile,
            size: self.size.resolve(document)?,
        };
        parameters
            .resolved_size_mm(
                &multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
        Ok(parameters)
    }
    pub fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<EdgeTreatmentCommand, String> {
        if !enabled {
            return Err("The native edge-treatment provider is unavailable".into());
        }
        if self.edges.is_empty() {
            return Err("Select one or more explicit edges in the viewer before Preview".into());
        }
        let parameters = self.parameters(document)?;
        let chamfer = if self.profile == EdgeTreatmentProfile::Chamfer {
            match self.mode {
                ChamferMode::Symmetric => None,
                ChamferMode::TwoDistances => Some(ChamferSettings::TwoDistances {
                    second: self.second.resolve(document)?,
                    sides: self.sides.clone(),
                }),
                ChamferMode::DistanceAngle => Some(ChamferSettings::DistanceAngle {
                    angle: self.angle.resolve(document)?,
                    sides: self.sides.clone(),
                }),
            }
        } else {
            None
        };
        if let Some(settings) = &chamfer {
            settings
                .validate(&self.edges.iter().map(|c| c.id).collect::<Vec<_>>())
                .map_err(|e| e.to_string())?;
            settings
                .resolve(&multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        }
        let mut captures = self.edges.clone();
        if chamfer.is_some() {
            captures.extend(self.side_faces.clone());
        }
        let request = EdgeTreatmentRequest {
            feature: self.feature,
            input: self.input.clone(),
            parameters,
            edges: captures,
            chamfer,
        };
        Ok(if self.editing {
            EdgeTreatmentCommand::Edit(request)
        } else {
            EdgeTreatmentCommand::Create(request)
        })
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        ui.strong(crate::localization::text(self.label()));
        ui.label(&self.name);
        ui.small(crate::localization::text("Part definition · changes propagate to linked Instances. Instance-only edge treatment is unavailable."));
        let mut changed = false;
        ui.horizontal_wrapped(|ui|{for(profile,label)in[(EdgeTreatmentProfile::Fillet,"Fillet"),(EdgeTreatmentProfile::Chamfer,"Chamfer")]{changed|=ui.selectable_value(&mut self.profile,profile,crate::localization::text(label)).on_hover_text(crate::localization::text("Switch profile while retaining the Part, selected edges and first bound dimension")).changed();}});
        if self.profile == EdgeTreatmentProfile::Chamfer {
            controls::inspector_combo(ui, "chamfer-mode")
                .selected_text(self.mode.label())
                .show_ui(ui, |ui| {
                    for mode in [
                        ChamferMode::Symmetric,
                        ChamferMode::TwoDistances,
                        ChamferMode::DistanceAngle,
                    ] {
                        let choice = ui.selectable_value(&mut self.mode, mode, mode.label());
                        changed |= choice.changed();
                        if choice.clicked() {
                            ui.close();
                        }
                    }
                });
        }
        if self.profile == EdgeTreatmentProfile::Fillet || self.mode == ChamferMode::Symmetric {
            self.sides.clear();
            self.side_faces.clear();
            self.face_for = None;
        }
        let label = if self.profile == EdgeTreatmentProfile::Fillet {
            "Radius"
        } else if self.mode == ChamferMode::Symmetric {
            "Symmetric distance"
        } else {
            "First distance"
        };
        changed |= self.size.show(
            ui,
            label,
            if self.profile==EdgeTreatmentProfile::Chamfer && self.mode!=ChamferMode::Symmetric {
                "Positive millimeters from the original edge along your chosen side face; or =$parameter"
            } else {
                "Positive millimeters or =$parameter; symmetric Chamfer uses the same distance on both adjacent faces"
            },
        );
        if self.profile == EdgeTreatmentProfile::Chamfer {
            match self.mode{
                ChamferMode::TwoDistances=>changed|=self.second.show(ui,crate::localization::text("Second distance"),crate::localization::text("Positive millimeters measured from the original edge along the other adjacent face")),
                ChamferMode::DistanceAngle=>changed|=self.angle.show(ui,crate::localization::text("Chamfer angle"),crate::localization::text("Angle between the chosen side face and the new chamfer surface; strictly between zero and 90 degrees")),
                ChamferMode::Symmetric=>{}
            }
        }
        ui.label(crate::localization::localized_format!(
            "{} captured edge(s)",
            "Erfasste Kanten: {}",
            self.edges.len()
        ));
        if self.picking() {
            ui.small(if self.face_for.is_some() {
                "Choose one adjacent face for the indicated edge."
            } else {
                "Click an edge to preview. Shift adds or removes edges."
            });
        }
        changed |= self.show_edge_sides(ui);
        let validation = self.request(document, enabled);
        if enabled && self.edges.is_empty() {
            // CAD-409: nothing picked yet is the starting state, not an error.
            ui.label(self.pick_hint());
        } else if let Err(error) = &validation {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        form::preview_status(ui, self.stamp, preview);
        self.show_cutaway(
            ui,
            if validation.is_ok() {
                preview
            } else {
                PreviewState::Idle
            },
            changed && validation.is_ok(),
        );
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
        }
        match action {
            Some(FormAction::Preview) => {
                let request = validation.ok()?;
                self.remember(&request);
                Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::EdgeTreatment(Box::new(request)),
                })
            }
            Some(FormAction::Apply) if !changed && preview.ready(self.stamp) => {
                Some(ModelEvent::Apply)
            }
            _ if changed => Some(ModelEvent::Changed),
            _ => None,
        }
    }
}
fn validate_captures(
    scene: &Scene,
    input: &BodyInput,
    captures: &[GeometryIntent],
    kind: TopologyKind,
) -> Result<(), String> {
    let snapshot = scene
        .geometry_snapshot(input.producer)
        .ok_or("The frozen upstream producer has no current native topology")?;
    let mut keys = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for capture in captures {
        capture.validate()?;
        if capture.kind != kind || !ids.insert(capture.id) {
            return Err("Select distinct captures of the requested topology kind".into());
        }
        let Resolution::Resolved { key, .. } =
            references::resolve(capture, &snapshot, scene.stamp().revision)
        else {
            return Err(
                "A capture is missing, ambiguous or belongs to a different upstream source".into(),
            );
        };
        if key.kind != kind || !keys.insert(key) {
            return Err("Select each native element only once".into());
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests;

//! Explicit definition transforms and independent placed copies share the
//! modeling candidate lane; these controls never alter display geometry.
mod command;
pub(in crate::modeling) mod edge_snap;
#[cfg(test)]
mod native_bounds_tests;
pub(crate) mod points;
#[cfg(test)]
mod points_tests;
#[cfg(test)]
mod tests;
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui, viewport::Scene};
pub use command::PlacementCommand;
use multicad_core::{
    commands::Session,
    constraint_sketch::Dimension,
    document::{Document, EntityData, EntityId},
    model::imports::{
        MeshReference, MeshReferenceMove,
        mesh_file::{MeshFormat, MeshUnit},
    },
    model::{self, BodyInput, ModelingCopyMode, NumericTransform, PlacementBatchRequest},
    project_file::ContentHash,
    references::{self, AnalyticGeometry, Resolution, TopologyKind},
};
use points::{PointAlignment, PointPick};
use std::{collections::BTreeSet, sync::Arc};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementMode {
    Move,
    Copy,
}
pub(super) struct PlacementPanel {
    command: PlacementCommand,
    alternate: Option<PlacementCommand>,
    create_copy: bool,
    copy_mode: ModelingCopyMode,
    copy_modifier: bool,
    selected: BTreeSet<EntityId>,
    stamp: FormStamp,
    translation: [DimensionField; 3],
    pivot: [DimensionField; 3],
    angle: DimensionField,
    axis: [f64; 3],
    targets: Vec<String>,
    point_pick: Option<PointPick>,
    alignment: Option<PointAlignment>,
    mesh_layout: Option<MeshDraftLayout>,
}
struct MeshDraftLayout {
    unit: MeshUnit,
    bounds: [[f64; 3]; 2],
    authored_pivot: [bool; 3],
    fit: bool,
}
fn fields(
    values: &[multicad_core::constraint_sketch::Dimension; 3],
) -> Result<[DimensionField; 3], String> {
    Ok([
        DimensionField::from_dimension(&values[0], "mm")?,
        DimensionField::from_dimension(&values[1], "mm")?,
        DimensionField::from_dimension(&values[2], "mm")?,
    ])
}
pub(super) fn available(
    document: &Document,
    revision: u64,
    scene: &Scene,
    selected: &BTreeSet<EntityId>,
) -> bool {
    scene.is_full_model()
        && scene.stamp().document == document.id()
        && scene.stamp().revision == revision
        && scene.model_evaluation().is_some()
        && !selected.is_empty()
        && selected.len() <= model::MAX_TRANSFORM_TARGETS
        && selected.iter().all(|id| {
            scene.reference_instances().iter().any(|i| i.id == *id)
                && (matches!(
                    document.get(*id).map(|e| &e.data),
                    Some(EntityData::Part { .. } | EntityData::Instance { .. })
                ) || is_surface(document, *id)
                    || is_mesh(document, *id))
        })
}
const SURFACE_COPY: &str = "Surface bodies can be moved, not copied; deselect them to place copies";
const MESH_COPY: &str = "Choose Parts or Instances for Copy. Use Move for mesh references.";
/// A surface body (CAD-454) moves rigidly like a Part definition.
fn is_surface(document: &Document, id: EntityId) -> bool {
    model::imports::read_step_surface(document, id).is_ok()
}
fn is_mesh(document: &Document, id: EntityId) -> bool {
    document
        .get(id)
        .is_some_and(model::imports::is_mesh_reference)
}
impl PlacementPanel {
    pub fn from_mesh(name: String, reference: MeshReference) -> Result<Self, String> {
        let id = EntityId::new();
        let source_name = reference.source_name.clone();
        let unit = reference.source_unit;
        let geometry = reference.geometry_mm().map_err(|error| error.to_string())?;
        let bounds = geometry.bounds().expect("validated mesh bounds");
        let pivot = std::array::from_fn(|axis| (bounds[0][axis] + bounds[1][axis]) * 0.5);
        let parameters = NumericTransform {
            pivot: pivot.map(model::length),
            ..Default::default()
        };
        let mut panel = Self::from_command(
            PlacementCommand::Mesh {
                id,
                name,
                reference: Arc::new(reference),
                unit,
                parameters: parameters.clone(),
            },
            parameters,
            vec![source_name],
        )?;
        panel.selected.insert(id);
        panel.mesh_layout = Some(MeshDraftLayout {
            unit,
            bounds,
            authored_pivot: [false; 3],
            fit: true,
        });
        Ok(panel)
    }

    pub fn new(
        document: &Document,
        revision: u64,
        scene: &Scene,
        selected: &BTreeSet<EntityId>,
        mode: PlacementMode,
    ) -> Result<Self, String> {
        if !available(document, revision, scene, selected) {
            return Err(
                "Select 1–128 current native Parts or Instances before placing them".into(),
            );
        }
        if mode == PlacementMode::Copy && selected.iter().any(|id| is_surface(document, *id)) {
            return Err(SURFACE_COPY.into());
        }
        if mode == PlacementMode::Copy && selected.iter().any(|id| is_mesh(document, *id)) {
            return Err(MESH_COPY.into());
        }
        if scene
            .model_evaluation()
            .is_none_or(|info| ContentHash::document(document).ok() != Some(info.source_hash))
        {
            return Err("Placement requires a current source-bound native model".into());
        }
        let mut parameters = NumericTransform::default();
        if let Some(bounds) = selected
            .iter()
            .map(|id| scene.native_instance_bounds(*id))
            .collect::<Option<Vec<_>>>()
        {
            let center = std::array::from_fn(|i| {
                let min = bounds.iter().map(|b| b[0][i]).fold(f64::INFINITY, f64::min);
                let max = bounds
                    .iter()
                    .map(|b| b[1][i])
                    .fold(f64::NEG_INFINITY, f64::max);
                model::length(min + (max - min) * 0.5)
            });
            parameters.pivot = center;
        }
        let (command, targets) = Self::commands(document, scene, selected, mode, &parameters)?;
        let other = if mode == PlacementMode::Move {
            PlacementMode::Copy
        } else {
            PlacementMode::Move
        };
        let (alternate, _) = Self::commands(document, scene, selected, other, &parameters)?;
        let mut panel = Self::from_command(command, parameters, targets)?;
        panel.alternate = Some(alternate);
        panel.selected = selected.clone();
        Ok(panel)
    }
    fn commands(
        document: &Document,
        scene: &Scene,
        selected: &BTreeSet<EntityId>,
        mode: PlacementMode,
        parameters: &NumericTransform,
    ) -> Result<(PlacementCommand, Vec<String>), String> {
        let mut batch = PlacementBatchRequest::default();
        let mut targets = vec![];
        for id in selected {
            let entity = document.get(*id).ok_or("Selected object is missing")?;
            if is_mesh(document, *id) {
                batch.meshes.push(MeshReferenceMove {
                    reference: *id,
                    parameters: parameters.clone(),
                });
                targets.push(crate::localization::localized_format!(
                    "{} · Mesh reference",
                    "{} · Netzreferenz",
                    entity.name
                ));
                continue;
            }
            if is_surface(document, *id) {
                // Copies are separate actions and a surface has none: the
                // batch refuses a Copy that includes one, with the reason.
                batch.surfaces.push(model::imports::SurfaceMoveRequest {
                    surface: *id,
                    parameters: parameters.clone(),
                });
                targets.push(format!("{} · Surface body", entity.name));
                continue;
            }
            let instance = scene
                .reference_instances()
                .iter()
                .find(|i| i.id == *id)
                .ok_or("Selected native object is missing")?;
            match (&entity.data, mode) {
                (EntityData::Part { .. }, PlacementMode::Move) => {
                    batch.transforms.push(model::TransformRequest::new(
                        BodyInput {
                            body: *id,
                            producer: instance.geometry,
                        },
                        parameters.clone(),
                    ))
                }
                (EntityData::Instance { .. }, PlacementMode::Move) => batch
                    .instances
                    .push(model::InstanceMoveRequest::new(*id, parameters.clone())),
                (EntityData::Part { .. }, PlacementMode::Copy) => {
                    batch.model_copies.push(model::ModelingCopyRequest::new(
                        model::InstanceCopySource::Part {
                            source: BodyInput {
                                body: *id,
                                producer: instance.geometry,
                            },
                        },
                        parameters.clone(),
                    ))
                }
                (EntityData::Instance { .. }, PlacementMode::Copy) => {
                    batch.model_copies.push(model::ModelingCopyRequest::new(
                        model::InstanceCopySource::Instance { instance: *id },
                        parameters.clone(),
                    ))
                }
                _ => {
                    return Err(
                        "Only explicit Parts, Instances and surface bodies can be placed".into(),
                    );
                }
            }
            targets.push(format!(
                "{} · {}",
                entity.name,
                if matches!(entity.data, EntityData::Part { .. }) {
                    "Part definition"
                } else {
                    "Instance pose"
                }
            ));
        }
        Ok((PlacementCommand::Batch(batch), targets))
    }
    pub(super) fn reshape(
        document: &Document,
        request: model::ReshapeRequest,
        editing: bool,
    ) -> Result<Self, String> {
        let body = request.input.body;
        let name = document
            .get(body)
            .ok_or("The selected Part is missing")?
            .name
            .clone();
        let parameters = NumericTransform {
            translation: request.displacement.clone(),
            ..Default::default()
        };
        let mut panel = Self::from_command(
            PlacementCommand::Reshape {
                request: Box::new(request),
                editing,
            },
            parameters,
            vec![name],
        )?;
        panel.selected.insert(body);
        Ok(panel)
    }
    pub(super) fn reshape_request(&self) -> Option<&model::ReshapeRequest> {
        let PlacementCommand::Reshape { request, .. } = &self.command else {
            return None;
        };
        Some(request)
    }
    pub(super) fn reshape_origin(&self, session: &Session, scene: &Scene) -> Option<[f64; 3]> {
        let request = self.reshape_request()?;
        let (source, saved_displacement) = match scene.geometry_snapshot(request.input.producer) {
            Some(source) => (source, [0.; 3]),
            None if scene.source_producer(request.input.body) == Some(request.feature) => {
                // A latest-feature edit can recover its original pivot from
                // the moved element's exact inherited provenance.
                let (saved, _) = model::read_reshape(session.document(), request.feature).ok()?;
                let displacement = saved.resolve_displacement(session.parameters()).ok()?;
                (scene.geometry_snapshot(request.feature)?, displacement)
            }
            None => return None,
        };
        let Resolution::Resolved { key, .. } =
            references::resolve(&request.selection, &source, scene.stamp().revision)
        else {
            return None;
        };
        let element = source.elements.iter().find(|e| e.key == key)?;
        let point = match element.geometry? {
            AnalyticGeometry::Plane { .. } => {
                scene
                    .producer_geometry(source.owner)?
                    .face_outward(key.ordinal)?
                    .1
            }
            AnalyticGeometry::Point { position_mm } => position_mm,
            AnalyticGeometry::Line { a_mm, b_mm } => {
                std::array::from_fn(|axis| (a_mm[axis] + b_mm[axis]) * 0.5)
            }
            _ => return None,
        };
        Some(std::array::from_fn(|axis| {
            point[axis] - saved_displacement[axis]
        }))
    }
    fn reshape_label(&self) -> Option<&'static str> {
        match self.reshape_request()?.selection.kind {
            TopologyKind::Edge => Some("Move edge"),
            TopologyKind::Vertex => Some("Move vertex"),
            TopologyKind::Face => Some("Move face"),
        }
    }
    pub fn existing(document: &Document, id: EntityId) -> Result<Self, String> {
        if let Ok(request) = model::ReshapeRequest::existing(document, id) {
            return Self::reshape(document, request, true);
        }
        if let Ok(source) = model::read_transform(document, id) {
            let mut panel = Self::from_command(
                PlacementCommand::EditPart {
                    feature: id,
                    parameters: source.parameters.clone(),
                },
                source.parameters,
                vec![format!(
                    "{} · Part definition",
                    document
                        .get(source.output.body)
                        .map_or("Missing Part", |e| e.name.as_str())
                )],
            )?;
            panel.selected.insert(source.output.body);
            return Ok(panel);
        }
        let source = model::read_instance_placement(document, id).map_err(|e| e.to_string())?;
        let mut panel = Self::from_command(
            PlacementCommand::EditInstance {
                driver: id,
                instance: source.owner,
                parameters: source.parameters.clone(),
            },
            source.parameters,
            vec![format!(
                "{} · Instance pose",
                document
                    .get(source.owner)
                    .map_or("Missing Instance", |e| e.name.as_str())
            )],
        )?;
        panel.selected.insert(source.owner);
        Ok(panel)
    }
    fn from_command(
        command: PlacementCommand,
        parameters: NumericTransform,
        targets: Vec<String>,
    ) -> Result<Self, String> {
        Ok(Self {
            create_copy: command.is_copy(),
            copy_mode: ModelingCopyMode::Independent,
            command,
            alternate: None,
            copy_modifier: false,
            selected: BTreeSet::new(),
            stamp: FormStamp::new(),
            translation: fields(&parameters.translation)?,
            pivot: fields(&parameters.pivot)?,
            angle: DimensionField::from_dimension(&parameters.angle, "deg")?,
            axis: parameters.axis,
            targets,
            point_pick: None,
            alignment: None,
            mesh_layout: None,
        })
    }
    pub(super) fn paste(
        source: Document,
        parts: Arc<[model::PastedModelPart]>,
    ) -> Result<Self, String> {
        Self::from_command(
            PlacementCommand::Paste { source, parts },
            NumericTransform::default(),
            vec![],
        )
    }

    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub(crate) fn inspector_title(&self) -> &'static str {
        if matches!(self.command, PlacementCommand::Paste { .. }) {
            "Paste parts"
        } else if let Some(label) = self.reshape_label() {
            label
        } else if matches!(self.command, PlacementCommand::Mesh { .. }) {
            "Place from file"
        } else {
            "Move / Copy"
        }
    }
    pub fn label(&self) -> &'static str {
        if matches!(self.command, PlacementCommand::Paste { .. }) {
            "Paste parts"
        } else if let Some(label) = self.reshape_label() {
            label
        } else if matches!(self.command, PlacementCommand::Mesh { .. }) {
            "Place from file"
        } else if self.copy_requested() {
            "Copy"
        } else {
            "Move"
        }
    }
    pub fn selected(&self) -> &BTreeSet<EntityId> {
        &self.selected
    }
    pub(super) fn mesh_placement(&self) -> bool {
        match &self.command {
            PlacementCommand::Mesh { .. } => true,
            PlacementCommand::Batch(batch) => !batch.meshes.is_empty(),
            _ => false,
        }
    }
    pub(super) fn imported_mesh_bounds(&self) -> Option<[[f64; 3]; 2]> {
        let layout = self.mesh_layout.as_ref()?;
        let PlacementCommand::Mesh { unit, .. } = &self.command else {
            return None;
        };
        let factor = unit.to_mm() / layout.unit.to_mm();
        Some(
            layout
                .bounds
                .map(|point| point.map(|coordinate| coordinate * factor)),
        )
    }
    pub(super) fn take_mesh_fit(&mut self, scene: &Scene) -> Option<[[f64; 3]; 2]> {
        let layout = self.mesh_layout.as_mut()?;
        if !layout.fit {
            return None;
        }
        let PlacementCommand::Mesh { id, .. } = &self.command else {
            return None;
        };
        let bounds = scene.native_instance_bounds(*id)?;
        layout.fit = false;
        Some(bounds)
    }
    pub fn retarget(
        &mut self,
        document: &Document,
        revision: u64,
        scene: &Scene,
        selected: &BTreeSet<EntityId>,
    ) -> Result<(), String> {
        if self.alternate.is_none() {
            return Err("Finish the saved feature edit before choosing different targets".into());
        }
        if selected == &self.selected {
            return Ok(());
        }
        if !selected.is_empty() && !available(document, revision, scene, selected) {
            return Err("Choose current native Parts or Instances".into());
        }
        if scene
            .model_evaluation()
            .is_none_or(|info| ContentHash::document(document).ok() != Some(info.source_hash))
        {
            return Err("Target selection requires the current native source".into());
        }
        let parameters = self.parameters(document)?;
        let (command, targets) =
            Self::commands(document, scene, selected, PlacementMode::Move, &parameters)?;
        let (alternate, _) =
            Self::commands(document, scene, selected, PlacementMode::Copy, &parameters)?;
        self.command = command;
        self.alternate = Some(alternate);
        self.targets = targets;
        self.selected = selected.clone();
        // Points belong to the previous targets.
        self.point_pick = None;
        self.alignment = None;
        self.stamp.changed();
        Ok(())
    }
    /// Point-to-point applies to new Move / Copy batches, whose staged
    /// translation composes after the current pose of every target.
    pub(super) fn points_available(&self) -> bool {
        self.alternate.is_some()
            && !self.selected.is_empty()
            && !matches!(&self.command, PlacementCommand::Batch(batch) if batch.meshes.len() == self.selected.len())
    }
    pub(super) fn point_pick(&self) -> Option<PointPick> {
        self.point_pick
    }
    pub(super) fn alignment(&self) -> Option<PointAlignment> {
        self.alignment
    }
    pub(super) fn toggle_point_pick(&mut self) {
        self.point_pick = match self.point_pick {
            None if self.points_available() => Some(PointPick::Source),
            _ => None,
        };
    }
    pub(super) fn pick_source(&mut self, source: [f64; 3], label: &'static str) {
        if self.point_pick == Some(PointPick::Source) {
            self.point_pick = Some(PointPick::Target { source, label });
        }
    }
    /// Stage the translation that makes the chosen source coincide with
    /// `target`. A failure keeps the previous staged values and pick state.
    pub(super) fn pick_target(
        &mut self,
        document: &Document,
        evaluated: &multicad_core::parameters::EvaluatedParameters,
        target: [f64; 3],
        target_label: &'static str,
    ) -> Result<(), String> {
        let Some(PointPick::Target { source, label }) = self.point_pick else {
            return Err("Choose a source point on the moving part first".into());
        };
        let next = points::aligned(&self.parameters(document)?, evaluated, source, target)?;
        self.set_drag_parameters(&next)?;
        self.point_pick = None;
        self.alignment = Some(PointAlignment {
            source,
            source_label: label,
            target,
            target_label,
        });
        Ok(())
    }
    fn copy_requested(&self) -> bool {
        self.create_copy || self.copy_modifier
    }
    pub(super) fn edge_snap_enabled(&self) -> bool {
        // A new Move applies a delta to the canonical geometry. Reopening
        // a saved Move already includes that Move in the canonical scene.
        matches!(&self.command, PlacementCommand::Batch(_))
            && !self.create_copy
            && self.point_pick.is_none()
    }
    fn active_command(&self) -> &PlacementCommand {
        if self.copy_requested() != self.command.is_copy() {
            self.alternate.as_ref().unwrap_or(&self.command)
        } else {
            &self.command
        }
    }
    pub fn set_copy_modifier(&mut self, active: bool) -> bool {
        let active = active && self.alternate.is_some();
        if self.copy_modifier == active {
            return false;
        }
        self.copy_modifier = active;
        self.stamp.changed();
        true
    }
    fn requested_copy_mode(&self) -> ModelingCopyMode {
        if self.copy_modifier {
            ModelingCopyMode::Independent
        } else {
            self.copy_mode
        }
    }

    pub(super) fn finish_copy_gesture(&mut self) {
        if self.copy_modifier {
            self.create_copy = true;
            self.copy_mode = ModelingCopyMode::Independent;
            self.copy_modifier = false;
        }
    }

    pub fn request(&self, document: &Document, enabled: bool) -> Result<PlacementCommand, String> {
        if !enabled {
            return Err("Native placement preview is unavailable".into());
        }
        if matches!(self.command, PlacementCommand::Paste { .. }) {
            return Ok(self.command.clone());
        }
        if self.alternate.is_some() && self.selected.is_empty() {
            return Err(
                "Select one or more Parts, Instances or surface bodies; Shift-click adds or removes targets".into(),
            );
        }
        if self.copy_requested() && self.selected.iter().any(|id| is_surface(document, *id)) {
            return Err(SURFACE_COPY.into());
        }
        if self.copy_requested() && self.selected.iter().any(|id| is_mesh(document, *id)) {
            return Err(MESH_COPY.into());
        }
        if !self.active_command().is_copy() && self.selected.iter().any(|id| matches!(document.get(*id).map(|e| &e.data), Some(EntityData::Instance { component, .. }) if self.selected.contains(component))) {
            return Err("Choose a Part definition or its linked Instance for moving; Create copy can copy both independently".into());
        }
        let mut command = self
            .active_command()
            .with_parameters(self.parameters(document)?);
        command.set_copy_mode(self.requested_copy_mode());
        Ok(command)
    }
    pub(super) fn parameters(&self, document: &Document) -> Result<NumericTransform, String> {
        let parameters = NumericTransform {
            translation: [
                self.translation[0].resolve(document)?,
                self.translation[1].resolve(document)?,
                self.translation[2].resolve(document)?,
            ],
            pivot: [
                self.pivot[0].resolve(document)?,
                self.pivot[1].resolve(document)?,
                self.pivot[2].resolve(document)?,
            ],
            axis: self.axis,
            angle: self.angle.resolve(document)?,
        };
        parameters.validate().map_err(|e| e.to_string())?;
        Ok(parameters)
    }
    pub(super) fn set_drag_parameters(
        &mut self,
        parameters: &NumericTransform,
    ) -> Result<(), String> {
        parameters.validate().map_err(|e| e.to_string())?;
        self.translation = fields(&parameters.translation)?;
        self.pivot = fields(&parameters.pivot)?;
        self.angle = DimensionField::from_dimension(&parameters.angle, "deg")?;
        self.axis = parameters.axis;
        self.stamp.changed();
        Ok(())
    }
    pub(super) fn set_reshape_drag_parameters(
        &mut self,
        before: &NumericTransform,
        after: &NumericTransform,
    ) -> bool {
        let mut changed = false;
        for ((field, before), after) in self
            .translation
            .iter_mut()
            .zip(&before.translation)
            .zip(&after.translation)
        {
            if before != after
                && let Dimension::Literal { value, .. } = after
            {
                let text = super::value_entry::format_number(*value);
                if field.text != text {
                    field.text = text;
                    changed = true;
                }
            }
        }
        if changed {
            self.stamp.changed();
        }
        changed
    }
    pub(super) fn remember(&mut self, request: &PlacementCommand) {
        let parameters = match request {
            PlacementCommand::Paste { .. } => return,
            PlacementCommand::Reshape { request, .. } => {
                for (field, value) in self.translation.iter_mut().zip(&request.displacement) {
                    field.remember(value);
                }
                return;
            }

            PlacementCommand::Batch(batch) => batch
                .transforms
                .first()
                .map(|target| &target.parameters)
                .or_else(|| batch.instances.first().map(|target| &target.parameters))
                .or_else(|| batch.copies.first().map(|target| &target.parameters))
                .or_else(|| batch.model_copies.first().map(|target| &target.parameters))
                .or_else(|| batch.surfaces.first().map(|target| &target.parameters))
                .or_else(|| batch.meshes.first().map(|target| &target.parameters)),
            PlacementCommand::Mesh { parameters, .. } => Some(parameters),
            PlacementCommand::EditPart { parameters, .. }
            | PlacementCommand::EditInstance { parameters, .. } => Some(parameters),
        };
        let Some(parameters) = parameters else { return };
        for (field, value) in self.translation.iter_mut().zip(&parameters.translation) {
            field.remember(value);
        }
        for (field, value) in self.pivot.iter_mut().zip(&parameters.pivot) {
            field.remember(value);
        }
        self.angle.remember(&parameters.angle);
    }
    fn preview_request(
        &mut self,
        document: &Document,
        enabled: bool,
    ) -> Result<PlacementCommand, String> {
        let request = self.request(document, enabled)?;
        self.remember(&request);
        Ok(request)
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        let place_mesh = matches!(self.command, PlacementCommand::Mesh { .. });
        crate::controls::inspector_tool_label(ui, self.inspector_title());
        if matches!(self.command, PlacementCommand::Paste { .. }) {
            if let PreviewState::Failed { message, .. } = preview {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(message),
                );
            } else {
                ui.label(crate::localization::text("Checking pasted parts"));
            }
            return ui
                .button(crate::localization::text("Cancel"))
                .clicked()
                .then_some(ModelEvent::Cancel);
        }
        if self.reshape_request().is_some() {
            ui.label(&self.targets[0]);
            controls::form_instruction(ui, "Drag a world axis to preview the reshaped part.");
            let mut changed = false;
            for (field, label) in self.translation.iter_mut().zip(["X", "Y", "Z"]) {
                changed |= field.show(
                    ui,
                    label,
                    "Signed world offset applied to the selected face, edge or vertex",
                );
            }
            return self.show_actions(ui, document, enabled, preview, changed);
        }
        let mut changed = false;
        if let PlacementCommand::Mesh {
            reference, unit, ..
        } = &mut self.command
        {
            ui.label(crate::localization::text("Source unit"));
            let before = *unit;
            if reference.format == MeshFormat::Stl {
                controls::inspector_combo(ui, "mesh-source-unit")
                    .selected_text(crate::localization::text(before.label()))
                    .show_ui(ui, |ui| {
                        for choice in MeshUnit::STL_CHOICES {
                            ui.selectable_value(
                                unit,
                                choice,
                                crate::localization::text(choice.label()),
                            );
                        }
                    });
            } else {
                ui.label(crate::localization::text(before.label()));
            }
            if before != *unit
                && let Some(layout) = &self.mesh_layout
            {
                let factor = unit.to_mm() / layout.unit.to_mm();
                for (axis, field) in self.pivot.iter_mut().enumerate() {
                    if !layout.authored_pivot[axis] {
                        let center = (layout.bounds[0][axis] + layout.bounds[1][axis]) * 0.5;
                        field.set_literal(center * factor, "mm");
                    }
                }
                changed = true;
            }
            controls::form_instruction(
                ui,
                "The mesh is stored in the project for visual reference.",
            );
        }
        if self.alternate.is_some() {
            let create_copy = ui.checkbox(&mut self.create_copy, crate::localization::text("Create copy"))
                .on_hover_text(crate::localization::text("Create an independently editable copy. Hold Option or Alt to make an independent copy while dragging."))
                .changed();
            if create_copy && !self.create_copy {
                self.copy_mode = ModelingCopyMode::Independent;
            }
            changed |= create_copy;
            if self.create_copy {
                let mut linked = self.copy_mode == ModelingCopyMode::Linked;
                if ui.checkbox(&mut linked, crate::localization::text("Linked copy"))
                    .on_hover_text(crate::localization::text("Share one project-local symbol. Edits to the symbol update all its occurrences."))
                    .changed()
                {
                    self.copy_mode = if linked {
                        ModelingCopyMode::Linked
                    } else {
                        ModelingCopyMode::Independent
                    };
                    changed = true;
                }
            }
        }
        if place_mesh {
            ui.strong(crate::localization::text("Apply places the mesh reference"));
        } else if self.copy_requested() {
            let label = match (self.requested_copy_mode(), self.targets.len() > 1) {
                (ModelingCopyMode::Independent, false) => "Apply creates an independent copy",
                (ModelingCopyMode::Independent, true) => "Apply creates independent copies",
                (ModelingCopyMode::Linked, false) => "Apply creates a linked copy",
                (ModelingCopyMode::Linked, true) => "Apply creates linked copies",
            };
            ui.strong(crate::localization::text(label));
        } else {
            ui.strong(crate::localization::text("Apply moves the selection"))
                .on_hover_text(crate::localization::text("Moving a Part definition affects its linked Instances. Select an Instance to move only that occurrence."));
        }
        if self.copy_modifier {
            ui.small(crate::localization::text(
                "Copying this drag with Option / Alt",
            ));
        }
        ui.separator();
        ui.small(crate::localization::text(
            "Release the handle to stage. Press Enter to apply or Escape to cancel.",
        ));
        ui.small(crate::localization::text(
            "Dragging steps by the grid spacing and 45°. Hold Shift for free placement.",
        ));
        ui.small(crate::localization::localized_format!(
            "{} selected object(s)",
            "Gewählte Objekte: {}",
            self.targets.len()
        ));
        egui::ScrollArea::vertical()
            .id_salt("placement-targets")
            .max_height(110.)
            .show(ui, |ui| {
                for target in &self.targets {
                    ui.label(target).on_hover_text(target);
                }
            });
        if self.alternate.is_some() {
            ui.separator();
            ui.strong(crate::localization::text("Point to point"));
            let label = if self.point_pick.is_some() {
                "Cancel Points"
            } else {
                "Choose Points"
            };
            if ui
                .add_enabled(
                    enabled && self.points_available(),
                    egui::Button::new(label),
                )
                .on_hover_text(crate::localization::text("Choose a vertex or edge midpoint on the moving part, then one on other geometry. Only the translation changes; rotation, pivot and dimensions stay."))
                .clicked()
            {
                self.toggle_point_pick();
            }
            match self.point_pick {
                Some(PointPick::Source) => {
                    ui.small(crate::localization::text(
                        "1 · Click a source point on the moving part (orange square).",
                    ));
                }
                Some(PointPick::Target { label, .. }) => {
                    ui.small(crate::localization::localized_format!("2 · Source: {label}. Click a target point on other geometry (green ring).", "2 · Quelle: {label}. Einen Zielpunkt an anderer Geometrie anklicken (grüner Ring)."
                    ));
                }
                None => {
                    if let Some(alignment) = self.alignment {
                        ui.small(crate::localization::localized_format!(
                            "Staged: source {} to target {}",
                            "Vorgemerkt: von Quelle {} zu Ziel {}",
                            alignment.source_label.to_lowercase(),
                            alignment.target_label.to_lowercase()
                        ));
                    }
                }
            }
        }
        ui.separator();
        ui.strong(crate::localization::text("World translation"));
        for (field, label) in self.translation.iter_mut().zip(["X", "Y", "Z"]) {
            changed |= field.show(
                ui,
                label,
                "Translation after rotation; value or a stable parameter formula",
            );
        }
        ui.separator();
        ui.strong(crate::localization::text(
            "Rotation pivot · world coordinates",
        ));
        for (axis, (field, label)) in self
            .pivot
            .iter_mut()
            .zip(["Pivot X", "Pivot Y", "Pivot Z"])
            .enumerate()
        {
            let edited = field.show(
                ui,
                label,
                "Explicit shared world pivot used by every selected object",
            );
            if edited && let Some(layout) = &mut self.mesh_layout {
                layout.authored_pivot[axis] = true;
            }
            changed |= edited;
        }
        ui.label(crate::localization::text("World rotation axis"));
        ui.horizontal_wrapped(|ui| {
            for (label, axis) in [
                ("X", [1., 0., 0.]),
                ("Y", [0., 1., 0.]),
                ("Z", [0., 0., 1.]),
            ] {
                if ui
                    .selectable_label(self.axis == axis, label)
                    .on_hover_text(crate::localization::text(
                        "Use this world axis through the explicit pivot",
                    ))
                    .clicked()
                {
                    self.axis = axis;
                    changed = true;
                }
            }
        });
        for (axis, label) in self.axis.iter_mut().zip(["Axis X", "Axis Y", "Axis Z"]) {
            changed |= crate::numeric_field::NumericField::new(label, "ratio")
                .id(ui.make_persistent_id(("placement-axis", label)))
                .help("Custom finite nonzero axis; normalized by the typed geometric operation")
                .value(ui, axis, f64::NEG_INFINITY..=f64::INFINITY)
                .input
                .changed();
        }
        changed|=self.angle.show(ui,crate::localization::text("Angle"),crate::localization::text("Signed angle: rotate about the pivot first, then translate; formulas retain parameter identities"));
        self.show_actions(ui, document, enabled, preview, changed)
    }

    fn show_actions(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
        changed: bool,
    ) -> Option<ModelEvent> {
        let validation = self.request(document, enabled);
        if let Err(error) = &validation {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        ui.separator();
        form::preview_status(ui, self.stamp, preview);
        let action = form::actions(
            ui,
            validation.is_ok() && self.point_pick.is_none(),
            changed,
            self.stamp,
            preview,
        );
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
        }
        match action {
            Some(FormAction::Preview) => {
                self.preview_request(document, enabled)
                    .ok()
                    .map(|request| ModelEvent::Preview {
                        stamp: self.stamp,
                        request: ModelRequest::Placement(Box::new(request)),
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

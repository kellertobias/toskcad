//! Advanced features retain canonical intent and use the existing native receipt lane.
mod command;
mod fields;
mod inputs;
mod loft;
mod patch;
use super::{
    FormStamp, PreviewState,
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui, viewport::Scene};
pub use command::AdvancedCommand;
use multicad_core::{
    document::{Document, EntityId},
    model::{self, BodyInput, ProfileSource, SketchPathSource},
    project_file::ContentHash,
    references::{self, GeometryIntent, Resolution, TopologyKind},
};
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdvancedKind {
    Shell,
    Thickness,
    Sweep,
    Loft,
    Draft,
    Mirror,
    LinearPattern,
    CircularPattern,
}
impl AdvancedKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shell | Self::Thickness => "Shell / Thickness",
            Self::Sweep => "Sweep",
            Self::Loft => "Loft",
            Self::Draft => "Draft",
            Self::Mirror => "Mirror",
            Self::LinearPattern => "Linear pattern",
            Self::CircularPattern => "Circular pattern",
        }
    }
    pub fn requires_body(self) -> bool {
        !matches!(self, Self::Sweep | Self::Loft)
    }
    fn face_tool(self) -> bool {
        matches!(self, Self::Shell | Self::Thickness | Self::Draft)
    }
    fn canonical(self) -> model::AdvancedKind {
        match self {
            Self::Shell | Self::Thickness => model::AdvancedKind::Shell,
            Self::Sweep => model::AdvancedKind::Sweep,
            Self::Loft => model::AdvancedKind::Loft,
            Self::Draft => model::AdvancedKind::Draft,
            Self::Mirror => model::AdvancedKind::Mirror,
            Self::LinearPattern => model::AdvancedKind::LinearPattern,
            Self::CircularPattern => model::AdvancedKind::CircularPattern,
        }
    }
    fn from_parameters(p: &model::AdvancedParameters) -> Self {
        match p.kind() {
            model::AdvancedKind::Shell => Self::Shell,
            model::AdvancedKind::Sweep => Self::Sweep,
            model::AdvancedKind::Loft => Self::Loft,
            model::AdvancedKind::Draft => Self::Draft,
            model::AdvancedKind::Mirror => Self::Mirror,
            model::AdvancedKind::LinearPattern => Self::LinearPattern,
            model::AdvancedKind::CircularPattern => Self::CircularPattern,
        }
    }
}
#[derive(Clone, Debug, Default)]
pub struct AdvancedSelection {
    pub body: Option<EntityId>,
    pub profile: Option<ProfileSource>,
    pub captures: Vec<GeometryIntent>,
}
pub(super) struct AdvancedPanel {
    request: model::AdvancedRequest,
    kind: AdvancedKind,
    editing: bool,
    stamp: FormStamp,
    fields: fields::ParameterFields,
    inputs: inputs::Inputs,
    loft: Option<loft::Sections>,
    picking_available: bool,
    patch: patch::Patch,
}
impl AdvancedPanel {
    pub fn new(
        document: &Document,
        revision: u64,
        scene: Option<&Scene>,
        kind: AdvancedKind,
        selection: AdvancedSelection,
    ) -> Result<Self, String> {
        let parameters = model::AdvancedParameters::default_for(kind.canonical());
        let profiles = selection.profile.into_iter().collect();
        let request = if kind.requires_body() {
            let scene = scene.ok_or("Wait for the complete current native model")?;
            if !scene.is_full_model()
                || scene.model_evaluation().is_none_or(|info| {
                    ContentHash::document(document).ok() != Some(info.source_hash)
                })
            {
                return Err(
                    "Advanced Part features require source-bound complete native geometry".into(),
                );
            }
            let body = selection.body.ok_or("Select one Part definition")?;
            let input = super::body_choices::choices(document, revision, scene)?
                .into_iter()
                .find(|c| c.input.body == body)
                .ok_or("Choose a current Part definition; Instance-only features are unsupported")?
                .input;
            model::AdvancedRequest::on_body(input, parameters, selection.captures)
        } else {
            let name =
                super::names::GeneratedNames::new(document).numbered(kind.label(), " feature");
            model::AdvancedRequest::new_body(name, parameters, profiles, None)
        };
        let mut panel = Self::from_request(document, request, kind, false)?;
        if let (Some(scene), Some(input)) = (scene, panel.request.input.as_ref()) {
            validate_faces(scene, input, &panel.request.faces)?;
        }
        if kind == AdvancedKind::Loft
            && let Some(scene) = scene
        {
            panel.patch = patch::Patch::from_scene(document, scene, selection.body);
        }
        panel.picking_available = scene.is_some();
        Ok(panel)
    }
    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, String> {
        let request =
            model::AdvancedRequest::existing(document, feature).map_err(|e| e.to_string())?;
        let kind = AdvancedKind::from_parameters(&request.parameters);
        Self::from_request(document, request, kind, true)
    }
    fn from_request(
        document: &Document,
        request: model::AdvancedRequest,
        kind: AdvancedKind,
        editing: bool,
    ) -> Result<Self, String> {
        let loft = match &request.parameters {
            model::AdvancedParameters::Loft(parameters) => Some(loft::Sections::from_request(
                document,
                &request.profiles,
                &parameters.seams,
            )),
            _ => None,
        };
        let inputs = if loft.is_some() {
            inputs::Inputs::new(vec![], request.path.clone())
        } else {
            inputs::Inputs::new(request.profiles.clone(), request.path.clone())
        };
        Ok(Self {
            fields: fields::ParameterFields::new(&request.parameters)?,
            inputs,
            loft,
            request,
            kind,
            editing,
            stamp: FormStamp::new(),
            picking_available: false,
            patch: Default::default(),
        })
    }
    pub fn label(&self) -> &'static str {
        if self.patch.active {
            "Patch"
        } else {
            self.kind.label()
        }
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub fn input(&self) -> Option<&BodyInput> {
        self.request.input.as_ref()
    }
    pub fn captures(&self) -> &[GeometryIntent] {
        &self.request.faces
    }
    /// CAD-410: a face tool picks for as long as it is open; there is no
    /// separate step to start or finish picking.
    pub fn picking(&self) -> bool {
        self.kind.face_tool() && self.picking_available
    }
    pub fn set_picking_available(&mut self, available: bool) {
        self.picking_available = available;
    }
    pub fn set_captures(
        &mut self,
        scene: &Scene,
        captures: Vec<GeometryIntent>,
    ) -> Result<bool, String> {
        if !self.kind.face_tool() {
            return Err("This feature does not select source faces".into());
        }
        let input = self.input().ok_or("Select one native Part definition")?;
        validate_faces(scene, input, &captures)?;
        if captures == self.request.faces {
            return Ok(false);
        }
        self.request.faces = captures;
        self.stamp.changed();
        Ok(true)
    }
    pub fn set_sketch_context(
        &mut self,
        profiles: Vec<ProfileSource>,
        paths: Vec<SketchPathSource>,
    ) {
        self.inputs.set_context(profiles, paths);
    }
    pub(super) fn loft_sections_missing(&self) -> bool {
        !self.patch.active
            && self
                .loft
                .as_ref()
                .is_some_and(loft::Sections::missing_endpoints)
    }
    pub fn loft_profile_picking(&self) -> bool {
        self.loft_profile_pick_revision().is_some()
    }
    pub fn loft_profile_pick_revision(&self) -> Option<u64> {
        self.loft.as_ref().and_then(loft::Sections::pick_revision)
    }
    pub fn cancel_loft_profile_pick(&mut self) -> bool {
        self.loft.as_mut().is_some_and(loft::Sections::cancel)
    }
    pub fn pick_loft_profile(
        &mut self,
        document: &Document,
        profile: ProfileSource,
    ) -> Result<bool, String> {
        let loft = self
            .loft
            .as_mut()
            .ok_or("Open Loft before choosing a profile")?;
        let changed = loft.pick(document, profile)?;
        if changed {
            self.stamp.changed();
        }
        Ok(changed)
    }
    pub fn loft_profiles(&self) -> impl Iterator<Item = &ProfileSource> {
        self.loft.iter().flat_map(loft::Sections::profiles)
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<AdvancedCommand, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.patch.active {
            return self.patch.command(&self.request);
        }
        let mut request = self.request.clone();
        request.parameters = self.fields.resolve(document)?;
        request.profiles = self.inputs.profiles.clone();
        request.path = self.inputs.path.clone();
        if let (Some(loft), model::AdvancedParameters::Loft(parameters)) =
            (&self.loft, &mut request.parameters)
        {
            loft.persist(&mut request.profiles, &mut parameters.seams)?;
        }
        request.parameters.validate().map_err(|e| e.to_string())?;
        // Input readiness is separate from geometric validity. Canonical prepare
        // and the complete native preview remain authoritative for the shape.
        match self.kind {
            AdvancedKind::Shell | AdvancedKind::Thickness | AdvancedKind::Draft
                if request.faces.is_empty() =>
            {
                return Err("Choose at least one current source face before Preview".into());
            }
            AdvancedKind::Sweep
                if request.profiles.len() != 1
                    || request.path.as_ref().is_none_or(|p| p.curves.is_empty()) =>
            {
                return Err("Choose one closed section and an ordered open path".into());
            }
            _ => {}
        }
        request.source().map_err(|e| e.to_string())?;
        Ok(if self.editing {
            AdvancedCommand::Edit(request)
        } else {
            AdvancedCommand::Create(request)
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
        crate::controls::inspector_tool_label(ui, self.label());
        if let Some(input) = self.input() {
            ui.label(
                document
                    .get(input.body)
                    .map_or("Missing Part", |e| e.name.as_str()),
            );
            ui.small(crate::localization::text("Part definition · linked Instances follow this feature. A new preview rebuilds downstream geometry."));
        }
        let mut changed = self.patch.switch(ui);
        if changed {
            self.cancel_loft_profile_pick();
        }
        if self.patch.active {
            changed |= self.patch.show(ui);
        } else {
            if self.input().is_none() && !self.editing {
                let caption = ui.label(crate::localization::text("New Part name"));
                changed |= ui
                .text_edit_singleline(&mut self.request.name)
                .labelled_by(caption.id)
                .on_hover_text(crate::localization::text(
                    "Name of the new native Part; output identities remain fixed across Preview",
                ))
                .changed();
            }
            changed |= self.fields.show(ui);
            if let Some(loft) = &mut self.loft {
                changed |= loft.show(ui, document, self.inputs.choices());
                changed |= self
                    .inputs
                    .loft_controls(ui, document, &mut self.request.loft);
            } else if self.kind == AdvancedKind::Sweep {
                changed |= self.inputs.show(ui, document);
            }
            if self.kind.face_tool() {
                ui.separator();
                ui.label(crate::localization::localized_format!(
                    "{} captured source face(s)",
                    "Erfasste Quellflächen: {}",
                    self.request.faces.len()
                ));
                if self.picking() {
                    ui.small(crate::localization::text(
                        "Click faces to preview. Shift adds or removes faces.",
                    ));
                }
                let mut remove = None;
                for (index, capture) in self.request.faces.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::localized_format!(
                            "Face {}",
                            "Fläche {}",
                            index + 1
                        ))
                        .on_hover_text(
                            crate::localization::localized_format!(
                                "Persistent capture {}",
                                "Dauerhaft erfasste Referenz {}",
                                capture.id
                            ),
                        );
                        if ui
                            .small_button(crate::localization::text("Remove"))
                            .on_hover_text(crate::localization::text(
                                "Remove this local face capture",
                            ))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                }
                if let Some(index) = remove {
                    self.request.faces.remove(index);
                    changed = true;
                }
            }
        }
        let validation = self.request(document, enabled);
        let picking = self.loft_profile_picking();
        if let Err(error) = &validation
            && !picking
        {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        form::preview_status(ui, self.stamp, preview);
        let action = form::actions(
            ui,
            validation.is_ok() && !picking,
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
                let command = self.request(document, enabled).ok()?;
                Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Advanced(Box::new(command)),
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
fn validate_faces(
    scene: &Scene,
    input: &BodyInput,
    captures: &[GeometryIntent],
) -> Result<(), String> {
    let snapshot = scene
        .geometry_snapshot(input.producer)
        .ok_or("The frozen source Part topology is unavailable")?;
    let mut ids = BTreeSet::new();
    let mut keys = BTreeSet::new();
    for capture in captures {
        if capture.kind != TopologyKind::Face || !ids.insert(capture.id) {
            return Err("Choose distinct persistent source faces".into());
        }
        match references::resolve(capture,&snapshot,scene.stamp().revision){Resolution::Resolved{key,..}if key.kind==TopologyKind::Face&&keys.insert(key)=>{},_=>return Err("A selected source face is missing, ambiguous, duplicated or belongs to another Part".into())}
    }
    Ok(())
}

#[cfg(test)]
mod tests;

use super::{TransferCaptureKind, TransferLane, TransferPick, TransferSelection, fields::Fields};
use crate::{
    controls, egui,
    icons::{self, Icon},
    viewport::Scene,
};
use multicad_core::{
    constraint_sketch::Dimension,
    document::{Document, EntityData, EntityId},
    materials,
    model::{
        self, AlignmentInput, BodyInput, OccurrencePath, TransferDepth, TransferRequest,
        TransferSelection as SourceSelection, TransferSource, TransferTarget,
        TransferTargetParameters,
    },
    references::GeometryIntent,
};
pub(super) const WOOD_PILOT_TRANSFER_NAME: &str = "Wood screw pilot holes";
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SourceMode {
    Circles,
    FaceHoles,
    FaceBoundary,
}
impl SourceMode {
    fn label(self) -> &'static str {
        match self {
            Self::Circles => "Individual circles / cylinders",
            Self::FaceHoles => "All circular holes on a face",
            Self::FaceBoundary => "Face outer boundary",
        }
    }
}
#[derive(Clone, Debug)]
pub(super) struct Choice {
    pub path: OccurrencePath,
    pub component: EntityId,
    pub producer: EntityId,
    pub label: String,
    component_name: String,
    discriminator: String,
    ambiguous_name: bool,
    help: String,
}
pub(super) struct Target {
    pub id: EntityId,
    pub feature: EntityId,
    pub input: Option<BodyInput>,
    pub path: Option<OccurrencePath>,
    pub face: Option<GeometryIntent>,
    pub parameters: TransferTargetParameters,
}
pub(super) struct Form {
    pub group: EntityId,
    pub name: String,
    pub editing: bool,
    pub wood_pilot: bool,
    pub version: u64,
    pub source: Option<Choice>,
    pub mode: SourceMode,
    pub captures: Vec<GeometryIntent>,
    pub targets: Vec<Target>,
    pub pick: Option<TransferLane>,
    pub replace_capture: Option<EntityId>,
    pub fields: Fields,
    pub choices: Vec<Choice>,
}
impl Form {
    pub fn new(
        selection: TransferSelection,
        document: &Document,
        scene: Option<&Arc<Scene>>,
    ) -> Result<Self, String> {
        let mut form = Self {
            group: EntityId::new(),
            name: "Transfer features".into(),
            editing: false,
            wood_pilot: false,
            version: 0,
            source: None,
            mode: SourceMode::Circles,
            captures: vec![],
            targets: vec![],
            pick: None,
            replace_capture: None,
            fields: Fields::default(),
            choices: catalogue(document, scene)?,
        };
        if let Some(path) = selection.source {
            form.source = form.choices.iter().find(|c| c.path == path).cloned();
            if form.source.is_some() {
                form.pick = Some(TransferLane::Source);
            }
        }
        for path in selection.targets {
            let row = form.add_target();
            if let Some(choice) = form.choices.iter().find(|c| c.path == path).cloned() {
                let target = form
                    .targets
                    .iter_mut()
                    .find(|t| t.id == row)
                    .expect("new row");
                target.input = Some(BodyInput {
                    body: choice.component,
                    producer: choice.producer,
                });
                target.path = Some(choice.path);
            }
        }
        if form.targets.is_empty() {
            form.add_target();
        }
        form.version = 0;
        Ok(form)
    }
    pub fn from_request(
        request: TransferRequest,
        document: &Document,
        scene: Option<&Arc<Scene>>,
    ) -> Result<Self, String> {
        let source = current_producer(document, request.source.component)
            .ok()
            .map(|producer| {
                make_choice(
                    document,
                    request.source.path,
                    request.source.component,
                    producer,
                )
            });
        let ids = request.source.selection.captures();
        let wood_pilot = matches!(
            request.source.selection,
            SourceSelection::WoodScrewPilot { .. }
        );
        let mode = match request.source.selection {
            SourceSelection::Circles { .. } | SourceSelection::WoodScrewPilot { .. } => {
                SourceMode::Circles
            }
            SourceSelection::FaceHoles { .. } => SourceMode::FaceHoles,
            SourceSelection::FaceBoundary { .. } => SourceMode::FaceBoundary,
        };
        let find = |id| {
            request
                .references
                .iter()
                .find(|r| r.intent.id == id)
                .map(|r| r.intent.clone())
                .ok_or("A stored transfer capture is missing".to_string())
        };
        let captures = ids.into_iter().map(find).collect::<Result<Vec<_>, _>>()?;
        let targets = request
            .targets
            .into_iter()
            .map(|t| {
                Ok(Target {
                    id: t.id,
                    feature: t.feature,
                    input: Some(t.input),
                    path: Some(t.path),
                    face: Some(find(t.face)?),
                    parameters: t.parameters,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            group: request.group,
            wood_pilot,
            name: request.name,
            editing: true,
            version: 0,
            source,
            mode,
            captures,
            targets,
            pick: None,
            replace_capture: None,
            fields: Fields::default(),
            choices: catalogue(document, scene)?,
        })
    }
    pub fn wood_pilot(
        document: &Document,
        scene: &Arc<Scene>,
        source: OccurrencePath,
    ) -> Result<Self, String> {
        let mut form = Self::new(
            TransferSelection {
                source: Some(source),
                ..Default::default()
            },
            document,
            Some(scene),
        )?;
        form.wood_pilot = true;
        form.name = WOOD_PILOT_TRANSFER_NAME.into();
        form.targets[0].parameters = Self::pilot_parameters();
        if let Some(source) = &form.source
            && let Some(topology) = scene.geometry_snapshot(source.producer)
            && let Some(tip) = topology
                .elements
                .iter()
                .find(|element| model::is_wood_screw_tip(element))
            && let Ok(intent) = GeometryIntent::capture(&topology, tip.key)
        {
            form.captures.push(intent);
            form.pick = None;
        }
        Ok(form)
    }
    fn pilot_parameters() -> TransferTargetParameters {
        TransferTargetParameters {
            diameter: Some(model::length(0.)),
            depth: TransferDepth::Blind {
                depth: model::length(0.),
            },
            ..Default::default()
        }
    }
    pub fn request(&self) -> Result<TransferRequest, String> {
        if let Some(error) = &self.fields.error {
            return Err(error.clone());
        }
        let source = self.source.as_ref().ok_or("Choose the source occurrence")?;
        let selection = match self.mode {
            SourceMode::Circles if self.wood_pilot => SourceSelection::WoodScrewPilot {
                reference: self
                    .captures
                    .first()
                    .ok_or("Select the screw shank or its circular tip")?
                    .id,
            },
            SourceMode::Circles => {
                if self.captures.is_empty() {
                    return Err("Select at least one source circle or cylindrical face".into());
                }
                SourceSelection::Circles {
                    references: self.captures.iter().map(|r| r.id).collect(),
                }
            }
            SourceMode::FaceHoles => SourceSelection::FaceHoles {
                face: self
                    .captures
                    .first()
                    .ok_or("Select the source hole-pattern face")?
                    .id,
            },
            SourceMode::FaceBoundary => SourceSelection::FaceBoundary {
                face: self
                    .captures
                    .first()
                    .ok_or("Select the source outline face")?
                    .id,
            },
        };
        let mut references = self
            .captures
            .iter()
            .map(|intent| AlignmentInput {
                source: source.component,
                intent: intent.clone(),
            })
            .collect::<Vec<_>>();
        let targets = self
            .targets
            .iter()
            .map(|target| {
                let input = target
                    .input
                    .clone()
                    .ok_or("Choose every receiving occurrence")?;
                let face = target
                    .face
                    .as_ref()
                    .ok_or("Select every receiving planar face")?;
                if self.wood_pilot {
                    let at_most_zero = |d: &Dimension| matches!(d, Dimension::Literal { value, .. } if *value <= 0.);
                    if target.parameters.diameter.as_ref().is_none_or(at_most_zero) {
                        return Err("Enter a positive pilot diameter".into());
                    }
                    if matches!(&target.parameters.depth, TransferDepth::Blind { depth } if at_most_zero(depth)) {
                        return Err("Enter a positive pilot depth".into());
                    }
                }
                references.push(AlignmentInput {
                    source: input.producer,
                    intent: face.clone(),
                });
                Ok(TransferTarget {
                    id: target.id,
                    feature: target.feature,
                    input,
                    path: target
                        .path
                        .clone()
                        .ok_or("Choose every receiving occurrence")?,
                    face: face.id,
                    parameters: target.parameters.clone(),
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        if targets.is_empty() {
            return Err("Add at least one receiving Part".into());
        }
        Ok(TransferRequest {
            group: self.group,
            name: self.name.clone(),
            source: TransferSource {
                component: source.component,
                path: source.path.clone(),
                selection,
            },
            targets,
            references,
        })
    }

    pub fn missing_input(&self) -> Option<&'static str> {
        if self.source.is_none() {
            return Some("Choose the source occurrence");
        }
        if self.captures.is_empty() {
            return Some(match self.mode {
                SourceMode::Circles if self.wood_pilot => {
                    "Select the screw shank or its circular tip"
                }
                SourceMode::Circles => "Select at least one source circle or cylindrical face",
                SourceMode::FaceHoles => "Select the source hole-pattern face",
                SourceMode::FaceBoundary => "Select the source outline face",
            });
        }
        if self.targets.is_empty() {
            return Some("Add at least one receiving Part");
        }
        if self
            .targets
            .iter()
            .any(|target| target.input.is_none() || target.path.is_none())
        {
            return Some("Choose every receiving occurrence");
        }
        if self.targets.iter().any(|target| target.face.is_none()) {
            return Some("Select every receiving planar face");
        }
        None
    }
    pub fn changed(&mut self) {
        self.version = self.version.saturating_add(1);
    }
    pub fn add_target(&mut self) -> EntityId {
        let id = EntityId::new();
        self.targets.push(Target {
            id,
            feature: EntityId::new(),
            input: None,
            path: None,
            face: None,
            parameters: if self.wood_pilot {
                Self::pilot_parameters()
            } else {
                Default::default()
            },
        });
        self.changed();
        id
    }
    pub fn set_occurrence(
        &mut self,
        lane: TransferLane,
        path: OccurrencePath,
    ) -> Result<(), String> {
        let choice = self
            .choices
            .iter()
            .find(|c| c.path == path)
            .cloned()
            .ok_or("Choose a current authored Part occurrence")?;
        match lane {
            TransferLane::Source => {
                if self
                    .source
                    .as_ref()
                    .is_none_or(|s| s.component != choice.component)
                {
                    self.captures.clear();
                }
                self.source = Some(choice);
                self.pick = Some(lane);
            }
            TransferLane::Target { target } => {
                let target = self
                    .targets
                    .iter_mut()
                    .find(|t| t.id == target)
                    .ok_or("The receiving row no longer exists")?;
                if self.editing
                    && target
                        .input
                        .as_ref()
                        .is_some_and(|i| i.body != choice.component)
                {
                    return Err("An applied receiving Part is fixed; create another transfer to change its definition".into());
                }
                if target
                    .input
                    .as_ref()
                    .is_none_or(|i| i.body != choice.component)
                {
                    target.input = Some(BodyInput {
                        body: choice.component,
                        producer: choice.producer,
                    });
                    target.face = None;
                }
                target.path = Some(choice.path);
                self.pick = Some(lane);
            }
        }
        self.replace_capture = None;
        self.changed();
        Ok(())
    }
    pub fn picker(&self) -> Option<TransferPick> {
        let lane = self.pick?;
        match lane {
            TransferLane::Source => {
                let source = self.source.as_ref()?;
                Some(TransferPick {
                    lane,
                    occurrence: source.path.clone(),
                    component: source.component,
                    producer: source.producer,
                    kind: if self.mode == SourceMode::Circles {
                        TransferCaptureKind::CircularFeature
                    } else {
                        TransferCaptureKind::PlanarFace
                    },
                    replace_capture: self.replace_capture,
                })
            }
            TransferLane::Target { target } => {
                let target = self.targets.iter().find(|t| t.id == target)?;
                let input = target.input.as_ref()?;
                Some(TransferPick {
                    lane,
                    occurrence: target.path.clone()?,
                    component: input.body,
                    producer: input.producer,
                    kind: TransferCaptureKind::PlanarFace,
                    replace_capture: target.face.as_ref().map(|f| f.id),
                })
            }
        }
    }
    fn show_source_settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if self.wood_pilot {
            controls::form_section(ui, "Screw axis", None);
            let Some(source) = &self.source else {
                return false;
            };
            let shown = self
                .choices
                .iter()
                .find(|choice| choice.path == source.path)
                .unwrap_or(source);
            let name = selected_name(ui, shown);
            ui.label(crate::localization::localized_format!(
                "Screw · {name}",
                "Schraube · {name}"
            ))
            .on_hover_text(&shown.help);
            if self.captures.is_empty() || self.pick == Some(TransferLane::Source) {
                if self.captures.is_empty() {
                    controls::form_instruction(
                        ui,
                        "Select a circular rim or the cylindrical screw shank to locate the pilot axis.",
                    );
                }
                return self.show_source_references(ui);
            }
            ui.small(crate::localization::text("Screw axis captured"));
            return controls::inspector_collapsing(
                ui,
                ("wood-pilot-axis", self.group.to_string()),
                crate::localization::text("Screw axis details"),
                |ui| self.show_source_references(ui),
            )
            .body_returned
            .unwrap_or(false);
        }
        controls::form_section(
            ui,
            "Source",
            Some(
                "The source stays independent. The receiving features follow the selected occurrences and their placements.",
            ),
        );
        let mut source = self.source.as_ref().map(|c| c.path.clone());
        if choose(
            ui,
            "transfer-source",
            "Source occurrence",
            &mut source,
            &self.choices.iter().collect::<Vec<_>>(),
            self.source.as_ref().map(|source| source.label.clone()),
        ) && let Some(path) = source
        {
            if let Err(e) = self.set_occurrence(TransferLane::Source, path) {
                self.fields.error = Some(e);
            }
            changed = true;
        }
        let old = self.mode;
        ui.label(crate::localization::text("Source geometry"));
        controls::inspector_combo(ui, "transfer-mode")
            .selected_text(crate::localization::text(self.mode.label()))
            .show_ui(ui, |ui| {
                for mode in [
                    SourceMode::Circles,
                    SourceMode::FaceHoles,
                    SourceMode::FaceBoundary,
                ] {
                    if ui
                        .selectable_value(&mut self.mode, mode, crate::localization::text(mode.label()))
                        .clicked()
                    {
                        ui.close();
                    }
                }
            }).response.on_hover_text(crate::localization::text("Choose individual circular features, all circular holes on a face, or the face's closed outer boundary."));
        if self.mode != old {
            self.captures.clear();
            self.replace_capture = None;
            self.pick = self.source.as_ref().map(|_| TransferLane::Source);
            if self.mode == SourceMode::FaceBoundary {
                for target in &mut self.targets {
                    target.parameters.diameter = None;
                }
            }
            self.fields.clear();
            changed = true;
        }
        if self.mode == SourceMode::FaceHoles {
            ui.small(crate::localization::text("All circular inner loops of this face follow source pattern count and pitch. An empty pattern makes no cuts."));
        } else if self.mode == SourceMode::FaceBoundary {
            ui.small(crate::localization::text("Transfer the face’s outer outline. Nonzero clearance supports circles and strictly convex line outlines; native Preview checks support."));
        }
        changed |= self.show_source_references(ui);
        if self.source.is_some() && self.mode != SourceMode::FaceBoundary {
            controls::form_instruction(ui, "Choose unthreaded geometry for the cut.");
        }
        changed
    }

    fn show_source_references(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        if self.source.is_some() && ui
            .button(crate::localization::text(if self.pick == Some(TransferLane::Source) {
                "Finish source selection"
            } else if self.wood_pilot {
                "Select screw shank"
            } else {
                "Select source geometry"
            }))
            .on_hover_text(crate::localization::text(if self.wood_pilot {
                "Select a circular rim or the cylindrical screw shank to locate the pilot axis."
            } else {
                "Pick exact source geometry in the selected Part. Circles supply hole centers; face modes supply a hole pattern or outer outline."
            }))
            .clicked()
        {
            self.pick = if self.pick == Some(TransferLane::Source) {
                None
            } else {
                Some(TransferLane::Source)
            };
            self.replace_capture = None;
        }
        let mut remove = None;
        for (index, capture) in self.captures.iter().enumerate() {
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::localized_format!(
                    "{} reference {}",
                    "{} · Referenz {}",
                    if self.mode == SourceMode::Circles {
                        "Circular"
                    } else {
                        "Face"
                    },
                    index + 1
                ));
                if ui
                    .small_button(crate::localization::text("Reselect"))
                    .on_hover_text(crate::localization::text(
                        "Replace this reference while retaining its identity",
                    ))
                    .clicked()
                {
                    self.pick = Some(TransferLane::Source);
                    self.replace_capture = Some(capture.id);
                }
                if icons::mini_button(ui, Icon::Trash, "Remove source reference").clicked() {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            let removed = self.captures.remove(index);
            if self.replace_capture == Some(removed.id) {
                self.replace_capture = None;
            }
            changed = true;
        }
        changed
    }

    pub fn show(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        self.fields.start();
        let mut changed = self.show_source_settings(ui);
        controls::form_section(
            ui,
            "Receiving Parts",
            (!self.wood_pilot).then_some(
                "Pick a planar face on each receiving Part. Cut direction follows that face's normal unless you reverse it.",
            ),
        );
        let mut show_shared_part_effect = true;
        let mut remove = None;
        let mut reorder = None;
        for (index, target) in self.targets.iter_mut().enumerate() {
            let lane = TransferLane::Target { target: target.id };
            ui.push_id(target.id.to_string(), |ui| {
                let choices = self
                    .choices
                    .iter()
                    .filter(|c| {
                        !self.editing
                            || target.input.as_ref().is_some_and(|i| i.body == c.component)
                    })
                    .collect::<Vec<_>>();
                let mut path = target.path.clone();
                if choose(
                    ui,
                    "receiver",
                    &crate::localization::localized_format!("Receiving Part {}", "Aufnehmendes Bauteil {}", index + 1),
                    &mut path,
                    &choices,
                    target.path.as_ref().map(|p|{let component=target.input.as_ref().map_or(p.root,|i|i.body);format!("{} · {}",document.get(component).map_or("Missing Part",|e|e.name.as_str()),path_name(document,p))}),
                ) && let Some(choice) = choices.iter().find(|c| Some(&c.path) == path.as_ref())
                {
                    if target
                        .input
                        .as_ref()
                        .is_none_or(|i| i.body != choice.component)
                    {
                        target.input = Some(BodyInput {
                            body: choice.component,
                            producer: choice.producer,
                        });
                        target.face = None;
                    }
                    target.path = path;
                    self.pick = Some(lane);
                    self.replace_capture = None;
                    changed = true;
                }
                if !self.wood_pilot {
                    receiving_row_actions(ui, index, self.editing, &mut reorder, &mut remove);
                }
                if !self.wood_pilot && target.input.is_some() && target.face.is_none() {
                    controls::form_instruction(ui, "Select a receiving planar face.");
                }
                if let Some(input) = &target.input {
                    if !self.wood_pilot {
                        receiving_context(ui, document, input, &mut show_shared_part_effect);
                    }
                    let picking = self.pick == Some(lane);
                    let has_face = target.face.is_some();
                    if self.wood_pilot && has_face && !picking {
                        ui.small(crate::localization::text("Receiving face selected"));
                    } else if choose_receiving_face(ui, picking, has_face) {
                        self.pick = Some(lane);
                        self.replace_capture = None;
                    }
                }
                controls::form_section(
                    ui,
                    if self.wood_pilot { "Pilot hole" } else { "Cut settings" },
                    (!self.wood_pilot && self.mode != SourceMode::FaceBoundary).then_some(
                        "For a circular cut, the final diameter is the source or override diameter plus twice the radial clearance.",
                    ),
                );
                if self.mode != SourceMode::FaceBoundary {
                    let mut override_diameter = target.parameters.diameter.is_some();
                    if !self.wood_pilot && ui
                        .checkbox(&mut override_diameter, crate::localization::text("Override source diameter"))
                        .changed()
                    {
                        target.parameters.diameter = override_diameter.then(|| model::length(4.));
                        self.fields.clear();
                        changed = true;
                    }
                    if let Some(diameter) = &mut target.parameters.diameter {
                        self.fields.length(
                            ui,
                            document,
                            format!("{}/diameter", target.id),
                            if self.wood_pilot { "Pilot diameter" } else { "Hole diameter" },
                            diameter,
                        );
                    }
                }
                if !self.wood_pilot {
                self.fields.length(
                    ui,
                    document,
                    format!("{}/clearance", target.id),
                    if self.mode == SourceMode::FaceBoundary {
                        "Outline clearance (+ expands)"
                    } else {
                        "Radial clearance"
                    },
                    &mut target.parameters.clearance,
                );
                }
                let mut through = matches!(target.parameters.depth, TransferDepth::Through);
                if !self.wood_pilot && ui
                    .checkbox(&mut through, crate::localization::text("Through receiving body"))
                    .changed()
                {
                    target.parameters.depth = if through {
                        TransferDepth::Through
                    } else {
                        TransferDepth::Blind {
                            depth: model::length(10.),
                        }
                    };
                    self.fields.clear();
                    changed = true;
                }
                if let TransferDepth::Blind { depth } = &mut target.parameters.depth {
                    self.fields.length(
                        ui,
                        document,
                        format!("{}/depth", target.id),
                        if self.wood_pilot { "Pilot depth" } else { "Blind cut depth" },
                        depth,
                    );
                } else if self.wood_pilot {
                    ui.small(crate::localization::text("Through receiving body"));
                }
                if self.wood_pilot {
                    controls::inspector_collapsing(
                        ui,
                        "wood-pilot-receiving-details",
                        crate::localization::text("Receiving details"),
                        |ui| {
                            if let Some(input) = &target.input {
                                receiving_context(ui, document, input, &mut show_shared_part_effect);
                                if target.face.is_some()
                                    && self.pick != Some(lane)
                                    && choose_receiving_face(ui, false, true)
                                {
                                    self.pick = Some(lane);
                                    self.replace_capture = None;
                                }
                            }
                            changed |= show_cut_direction(ui, &mut target.parameters.reverse);
                            receiving_row_actions(ui, index, self.editing, &mut reorder, &mut remove);
                            if self.editing {
                                ui.small(crate::localization::text("Receiving definitions and upstream geometry stay fixed in an applied transfer. Create another transfer to add/remove receiving Parts."));
                            }
                        }
                    );
                } else {
                    changed |= show_cut_direction(ui, &mut target.parameters.reverse);
                }
                ui.separator();
            });
        }
        if let Some(index) = remove {
            let id = self.targets.remove(index).id;
            if self.pick == Some(TransferLane::Target { target: id }) {
                self.pick = None;
            }
            changed = true;
        }
        if let Some((from, to)) = reorder
            && to < self.targets.len()
        {
            self.targets.swap(from, to);
            changed = true;
        }
        if !self.editing
            && self.targets.len() < model::MAX_TRANSFER_TARGETS
            && ui
                .button(crate::localization::text("Add receiving Part"))
                .clicked()
        {
            self.add_target();
            changed = true;
        }
        if self.editing && !self.wood_pilot {
            ui.small(crate::localization::text("Receiving definitions and upstream geometry stay fixed in an applied transfer. Create another transfer to add/remove receiving Parts."));
        }
        if !self.wood_pilot {
            controls::form_section(ui, "Naming", None);
            let label = ui.label(crate::localization::text("Transfer name"));
            changed |= ui
                .add(
                    crate::controls::inspector_text_edit(&mut self.name)
                        .id(ui.make_persistent_id("transfer-name"))
                        .desired_width(ui.available_width()),
                )
                .labelled_by(label.id)
                .changed();
        }
        changed |= self.fields.changed;
        if changed {
            self.changed();
        }
        changed
    }
}

fn receiving_row_actions(
    ui: &mut egui::Ui,
    index: usize,
    editing: bool,
    reorder: &mut Option<(usize, usize)>,
    remove: &mut Option<usize>,
) {
    ui.horizontal_wrapped(|ui| {
        if icons::mini_button(ui, Icon::ArrowUp, "Move receiving row up").clicked() && index > 0 {
            *reorder = Some((index, index - 1));
        }
        if icons::mini_button(ui, Icon::ArrowDown, "Move receiving row down").clicked() {
            *reorder = Some((index, index + 1));
        }
        if !editing && icons::mini_button(ui, Icon::Trash, "Remove receiving Part").clicked() {
            *remove = Some(index);
        }
    });
}

fn receiving_context(
    ui: &mut egui::Ui,
    document: &Document,
    input: &BodyInput,
    show_shared_part_effect: &mut bool,
) {
    if std::mem::take(show_shared_part_effect) {
        ui.colored_label(
            egui::Color32::LIGHT_YELLOW,
            egui::RichText::new(crate::localization::text(
                "Cuts edit each Part definition. Every copy of that Part receives the same local cuts.",
            ))
            .size(13.),
        );
    }
    if let Ok(properties) = materials::resolve(document, input.body) {
        ui.small(crate::localization::localized_format!(
            "Material: {}",
            "Material: {}",
            properties
                .material
                .and_then(|id| document.get(id))
                .map_or("Unassigned", |e| e.name.as_str())
        ));
    }
}

fn choose_receiving_face(ui: &mut egui::Ui, picking: bool, has_face: bool) -> bool {
    let label = if picking {
        "Picking receiving face…"
    } else if has_face {
        "Reselect receiving face"
    } else {
        "Select receiving face"
    };
    ui.button(crate::localization::text(label))
        .on_hover_text(crate::localization::text("Choose the receiving planar face before the transferred cuts. Configure cut direction and depth below."))
        .clicked()
}

fn show_cut_direction(ui: &mut egui::Ui, reverse: &mut bool) -> bool {
    let mut changed = false;
    ui.label(crate::localization::text("Cut direction"));
    controls::inspector_combo(ui, "cut-direction")
        .selected_text(crate::localization::text(if *reverse {
            "Opposite face normal (−)"
        } else {
            "Along face normal (+)"
        }))
        .show_ui(ui, |ui| {
            for (value, label) in [
                (true, "Opposite face normal (−)"),
                (false, "Along face normal (+)"),
            ] {
                if ui
                    .selectable_value(reverse, value, crate::localization::text(label))
                    .clicked()
                {
                    changed = true;
                    ui.close();
                }
            }
        });
    changed
}

fn choose(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    path: &mut Option<OccurrencePath>,
    choices: &[&Choice],
    fallback: Option<String>,
) -> bool {
    let label = ui.label(crate::localization::text(label));
    let mut changed = false;
    let selected = path
        .as_ref()
        .and_then(|path| choices.iter().find(|choice| &choice.path == path));
    let name = selected
        .map(|choice| selected_name(ui, choice))
        .or(fallback)
        .unwrap_or_else(|| crate::localization::text("Choose Part occurrence…").into());
    let help=selected.map(|choice|choice.help.clone()).unwrap_or_else(||path.as_ref().map_or("Choose an authored Part occurrence. The path selects which copy supplies the assembly placement.".into(),|path|format!("Stored occurrence path IDs: {}",path_ids(path))));
    ui.add_enabled_ui(!choices.is_empty(), |ui| {
        controls::inspector_combo(ui, id)
            .selected_text(name)
            .show_ui(ui, |ui| {
                for choice in choices {
                    if ui
                        .selectable_label(path.as_ref() == Some(&choice.path), &choice.label)
                        .on_hover_text(&choice.help)
                        .clicked()
                    {
                        changed |= path.as_ref() != Some(&choice.path);
                        *path = Some(choice.path.clone());
                        ui.close();
                    }
                }
            })
            .response
            .labelled_by(label.id)
            .on_hover_text(help)
    });
    changed
}
pub(super) fn catalogue(
    document: &Document,
    scene: Option<&Arc<Scene>>,
) -> Result<Vec<Choice>, String> {
    catalogue_scene(document, scene.map(Arc::as_ref))
}
pub(super) fn catalogue_scene(
    document: &Document,
    scene: Option<&Scene>,
) -> Result<Vec<Choice>, String> {
    let Some(info) = scene.and_then(|s| s.assembly_evaluation()) else {
        return authored_catalogue(document);
    };
    let mut seen = BTreeSet::new();
    let mut choices=info.leaves.iter().map(|leaf|{if !matches!(document.get(leaf.component).map(|e|&e.data),Some(EntityData::Part{..}))||!seen.insert(leaf.path.clone()){return Err("Native transfer catalogue contains a missing Part or duplicate occurrence path".into());}Ok(make_choice(document,leaf.path.clone(),leaf.component,leaf.producer))}).collect::<Result<Vec<_>,String>>()?;
    decorate_choices(document, &mut choices);
    Ok(choices)
}
pub(super) fn path_name(document: &Document, path: &OccurrencePath) -> String {
    std::iter::once(path.root)
        .chain(path.members.iter().copied())
        .map(|id| {
            document
                .get(id)
                .map_or("Missing occurrence".into(), |e| e.name.clone())
        })
        .collect::<Vec<_>>()
        .join(" / ")
}
fn current_producer(document: &Document, part: EntityId) -> Result<EntityId, String> {
    let Some(EntityData::Part { features, .. }) = document.get(part).map(|e| &e.data) else {
        return Err("The transfer source Part is missing".into());
    };
    features
        .iter()
        .rev()
        .copied()
        .find(|id| {
            matches!(
                document.get(*id).map(|e| &e.data),
                Some(EntityData::Feature {
                    suppressed: false,
                    ..
                })
            )
        })
        .ok_or("The transfer source Part has no active producer".into())
}

fn authored_catalogue(document: &Document) -> Result<Vec<Choice>, String> {
    let mut choices = model::transfer_occurrence_catalog(document)
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|entry| make_choice(document, entry.path, entry.component, entry.producer))
        .collect::<Vec<_>>();
    decorate_choices(document, &mut choices);
    Ok(choices)
}
fn path_ids(path: &OccurrencePath) -> String {
    std::iter::once(path.root)
        .chain(path.members.iter().copied())
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(" / ")
}
fn make_choice(
    document: &Document,
    path: OccurrencePath,
    component: EntityId,
    producer: EntityId,
) -> Choice {
    let component_name = document
        .get(component)
        .map_or("Missing Part".into(), |e| e.name.clone());
    let ids = path_ids(&path);
    let digest = multicad_core::project_file::ContentHash::of(ids.as_bytes()).to_string();
    let discriminator = digest[..6].to_owned();
    let readable = path_name(document, &path);
    Choice {
        label: format!("{component_name} · {readable} [{discriminator}]"),
        help: format!(
            "Part: {component_name}\nOccurrence: {readable}\nPath ID: {discriminator}\nFull path IDs: {ids}\nComponent ID: {component}"
        ),
        path,
        component,
        producer,
        component_name,
        discriminator,
        ambiguous_name: true,
    }
}
fn decorate_choices(document: &Document, choices: &mut [Choice]) {
    let digests = choices
        .iter()
        .map(|choice| {
            multicad_core::project_file::ContentHash::of(path_ids(&choice.path).as_bytes())
                .to_string()
        })
        .collect::<Vec<_>>();
    let mut resolved = vec![false; choices.len()];
    let mut name_counts = BTreeMap::new();
    for choice in choices.iter() {
        *name_counts
            .entry(choice.component_name.clone())
            .or_insert(0usize) += 1;
    }
    for width in (6..=64).step_by(2) {
        let mut counts = BTreeMap::new();
        for hash in &digests {
            *counts.entry(&hash[..width]).or_insert(0usize) += 1;
        }
        for (i, choice) in choices.iter_mut().enumerate() {
            if !resolved[i] && counts[&digests[i][..width]] == 1 {
                choice.discriminator = digests[i][..width].into();
                resolved[i] = true;
            }
        }
        if resolved.iter().all(|resolved| *resolved) {
            break;
        }
    }
    for (i, choice) in choices.iter_mut().enumerate() {
        if !resolved[i] {
            choice.discriminator = path_ids(&choice.path);
        }
        choice.ambiguous_name = name_counts[&choice.component_name] > 1;
        let readable = path_name(document, &choice.path);
        choice.label = format!(
            "{} · {readable} [{}]",
            choice.component_name, choice.discriminator
        );
        choice.help = format!(
            "Part: {}\nOccurrence: {readable}\nPath ID: {}\nFull path IDs: {}\nComponent ID: {}",
            choice.component_name,
            choice.discriminator,
            path_ids(&choice.path),
            choice.component
        );
    }
}
fn selected_name(ui: &egui::Ui, choice: &Choice) -> String {
    if !choice.ambiguous_name {
        return choice.component_name.clone();
    }
    let suffix = format!(" ·{}", choice.discriminator);
    let font = egui::TextStyle::Button.resolve(ui.style());
    let width = ui.available_width().min(220.) - 28.;
    let measure = |text: String| {
        ui.painter()
            .layout_no_wrap(text, font.clone(), ui.visuals().text_color())
            .size()
            .x
    };
    let mut name = choice.component_name.clone();
    if measure(format!("{name}{suffix}")) <= width {
        return format!("{name}{suffix}");
    }
    while name.chars().count() > 1 && measure(format!("{name}…{suffix}")) > width {
        name.pop();
    }
    format!("{name}…{suffix}")
}

#[cfg(test)]
mod label_tests {
    use super::*;
    use multicad_core::{
        commands::{Actor, Channel, Session},
        model::{
            AssemblyRequest, ComponentPlacementRequest, PrimitiveParameters, PrimitiveRequest,
            length,
        },
    };
    fn fixture() -> (Document, Vec<EntityId>) {
        let mut session =
            Session::new(Document::new("Readable assembly choices").unwrap()).unwrap();
        let actor = || Actor::local(Channel::Ui);
        let mut parts = vec![];
        let mut members = vec![];
        for name in [
            "Independent drawer rail",
            "Wood receiver",
            "Printed receiver",
            "Sheet receiver",
        ] {
            let part = PrimitiveRequest::new(
                name,
                PrimitiveParameters::Box {
                    size: [length(10.), length(10.), length(10.)],
                    frame: Default::default(),
                },
            );
            session
                .commit(
                    model::prepare_primitive(&session, session.revision(), actor(), &part)
                        .unwrap()
                        .prepared,
                )
                .unwrap();
            parts.push(part.body);
            let member = ComponentPlacementRequest::new(part.body, Default::default());
            session
                .commit(
                    model::prepare_place_component(&session, session.revision(), actor(), &member)
                        .unwrap()
                        .prepared,
                )
                .unwrap();
            members.push(member.instance);
        }
        let assembly = AssemblyRequest::new("Fixture members", members, parts.clone());
        session
            .commit(
                model::prepare_assembly(&session, session.revision(), actor(), &assembly)
                    .unwrap()
                    .prepared,
            )
            .unwrap();
        for _ in 0..2 {
            let root = ComponentPlacementRequest::new(assembly.assembly, Default::default());
            session
                .commit(
                    model::prepare_place_component(&session, session.revision(), actor(), &root)
                        .unwrap()
                        .prepared,
                )
                .unwrap();
        }
        (session.document().clone(), parts)
    }
    #[test]
    fn identical_instance_names_show_part_first_unique_copy_ids_and_full_hover_paths() {
        let (document, parts) = fixture();
        let choices = authored_catalogue(&document).unwrap();
        assert_eq!(choices.len(), 8);
        let original = model::transfer_occurrence_catalog(&document)
            .unwrap()
            .into_iter()
            .map(|c| (c.path, c.component, c.producer))
            .collect::<BTreeSet<_>>();
        assert_eq!(
            choices
                .iter()
                .map(|c| (c.path.clone(), c.component, c.producer))
                .collect::<BTreeSet<_>>(),
            original
        );
        assert!(
            choices
                .iter()
                .all(|c| path_name(&document, &c.path) == "Placed component / Placed component")
        );
        assert_eq!(
            choices
                .iter()
                .map(|c| &c.label)
                .collect::<BTreeSet<_>>()
                .len(),
            8
        );
        assert_eq!(
            choices
                .iter()
                .map(|c| &c.discriminator)
                .collect::<BTreeSet<_>>()
                .len(),
            8
        );
        for part in parts {
            let same = choices
                .iter()
                .filter(|c| c.component == part)
                .collect::<Vec<_>>();
            assert_eq!(same.len(), 2);
            let name = &document.get(part).unwrap().name;
            for choice in &same {
                assert!(choice.label.starts_with(name));
                assert!(choice.label.contains("Placed component / Placed component"));
                assert!(
                    choice
                        .label
                        .ends_with(&format!("[{}]", choice.discriminator))
                );
                for id in
                    std::iter::once(choice.path.root).chain(choice.path.members.iter().copied())
                {
                    assert!(choice.help.contains(&id.to_string()));
                }
                assert!(choice.help.contains(&part.to_string()));
            }
            assert_ne!(same[0].label, same[1].label);
        }
        let mut reordered = choices.clone();
        reordered.reverse();
        decorate_choices(&document, &mut reordered);
        for choice in &reordered {
            let before = choices.iter().find(|c| c.path == choice.path).unwrap();
            assert_eq!(choice.label, before.label);
            assert_eq!(choice.discriminator, before.discriminator);
        }
    }
    #[test]
    fn selected_text_at_narrow_inspector_width_keeps_part_name_and_copy_identity() {
        let (document, _) = fixture();
        let choices = authored_catalogue(&document).unwrap();
        let ctx = egui::Context::default();
        let mut selected = Vec::new();
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(250., 900.),
                )),
                ..Default::default()
            },
            |ui| {
                for choice in &choices {
                    let name = selected_name(ui, choice);
                    assert!(
                        name.starts_with(choice.component_name.split_whitespace().next().unwrap())
                    );
                    assert!(name.contains(&choice.discriminator));
                    selected.push(name);
                    let mut path = Some(choice.path.clone());
                    choose(
                        ui,
                        &choice.discriminator,
                        "Occurrence",
                        &mut path,
                        &choices.iter().collect::<Vec<_>>(),
                        None,
                    );
                    assert_eq!(path, Some(choice.path.clone()));
                }
            },
        );
        output.textures_delta.clear();
        assert_eq!(selected.iter().collect::<BTreeSet<_>>().len(), 8);
        for name in [
            "Independent drawer rail",
            "Wood receiver",
            "Printed receiver",
            "Sheet receiver",
        ] {
            assert!(
                selected.iter().any(|label| label.starts_with(name)),
                "{name}: {selected:?}"
            );
        }
    }
}

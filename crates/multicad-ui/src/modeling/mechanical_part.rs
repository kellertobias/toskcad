//! Generic hardware forms share canonical geometry and thread recipe controls.
mod screw_shape;
mod visual;
#[cfg(test)]
mod visual_tests;
mod wood;
use super::{
    FormStamp, PreviewState,
    diagram::{self, Choice, DiagramLink, Key},
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
    thread::ThreadPanel,
};
use crate::{controls, egui};
use multicad_core::{
    document::Document,
    materials,
    model::{
        self, MechanicalPartParameters, MechanicalPartRequest, PrimitiveFrame, ThreadMode,
        ThreadParameters, ThreadRepresentation, ThreadRequest, length,
    },
    parameters::EvaluatedParameters,
    sketch::Datum,
};
use screw_shape::ScrewShapeForm;
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Washer,
    HexNut,
    MachineScrew,
    WoodScrew,
    BearingEnvelope,
}
impl Kind {
    const ALL: [Self; 5] = [
        Self::Washer,
        Self::HexNut,
        Self::MachineScrew,
        Self::WoodScrew,
        Self::BearingEnvelope,
    ];
    fn hint(self) -> &'static str {
        match self {
            Self::Washer => "Flat ring: bore, outside diameter and thickness",
            Self::HexNut => "Hexagon with an internal thread: across flats, thread and height",
            Self::MachineScrew => "Head, shank and external thread with a chosen length convention",
            Self::WoodScrew => "Simplified hex-head envelope; thread and point are not modeled",
            Self::BearingEnvelope => "Mounting envelope only: bore, outside diameter and width",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Washer => "Plain washer",
            Self::HexNut => "Hex nut",
            Self::MachineScrew => "Machine screw",
            Self::WoodScrew => "Wood screw envelope",
            Self::BearingEnvelope => "Bearing mounting envelope",
        }
    }
}
pub(super) struct MechanicalPartPanel {
    request: MechanicalPartRequest,
    parameters: EvaluatedParameters,
    assigned_material: Option<String>,
    pinned_material: Option<String>,
    kind: Kind,
    fields: [DimensionField; 3],
    thread: ThreadPanel,
    screw_fields: [DimensionField; 2],
    screw_shape: ScrewShapeForm,
    wood: wood::WoodForm,
    screw_length_convention: model::ScrewLengthConvention,
    screw_length_typed: bool,
    origin: [DimensionField; 3],
    plane: Option<Datum>,
    stamp: FormStamp,
    editing: bool,
    link: DiagramLink,
}
const ORIGIN: [Key; 3] = ["hardware.x", "hardware.y", "hardware.z"];
impl MechanicalPartPanel {
    pub fn new(
        request: MechanicalPartRequest,
        parameters: EvaluatedParameters,
        editing: bool,
    ) -> Result<Self, String> {
        let wood_defaults = model::default_wood_screw();
        let MechanicalPartParameters::WoodScrew {
            parameters: wood_source,
        } = (if matches!(
            request.parameters,
            MechanicalPartParameters::WoodScrew { .. }
        ) {
            &request.parameters
        } else {
            &wood_defaults
        })
        else {
            unreachable!("canonical wood default")
        };
        let wood = wood::WoodForm::new(wood_source)?;
        let defaults = model::default_machine_screw();
        let screw_source = if matches!(
            request.parameters,
            MechanicalPartParameters::MachineScrew { .. }
        ) {
            &request.parameters
        } else {
            &defaults
        };
        let MechanicalPartParameters::MachineScrew {
            underhead_length,
            length_input,
            shank_diameter,
            head,
            drive,
            ..
        } = screw_source
        else {
            unreachable!("canonical screw default")
        };
        let (screw_length_convention, screw_length) =
            model::screw_length_source(underhead_length, length_input)
                .map_err(|e| e.to_string())?;
        let screw_length_typed = length_input.is_some();
        let screw_dimensions = [screw_length.clone(), shank_diameter.clone()];
        let screw_shape = ScrewShapeForm::new(head, drive)?;
        let (kind, dimensions, thread) = match &request.parameters {
            MechanicalPartParameters::Washer {
                bore_diameter,
                outside_diameter,
                thickness,
                ..
            } => (
                Kind::Washer,
                [
                    bore_diameter.clone(),
                    outside_diameter.clone(),
                    thickness.clone(),
                ],
                Self::default_thread(),
            ),
            MechanicalPartParameters::BearingEnvelope {
                bore_diameter,
                outside_diameter,
                width,
                ..
            } => (
                Kind::BearingEnvelope,
                [
                    bore_diameter.clone(),
                    outside_diameter.clone(),
                    width.clone(),
                ],
                Self::default_thread(),
            ),
            MechanicalPartParameters::CustomConnection { .. } => {
                return Err("Edit custom connection hardware through its Screw connection editor so the complete receiving stack is validated".into());
            }
            MechanicalPartParameters::WoodScrew { .. } => (
                Kind::WoodScrew,
                [length(0.), length(0.), length(0.)],
                Self::default_thread(),
            ),
            MechanicalPartParameters::MachineScrew { thread, .. } => (
                Kind::MachineScrew,
                [length(0.), length(0.), length(0.)],
                *thread.clone(),
            ),
            MechanicalPartParameters::HexNut {
                across_flats,
                thread,
            } => (
                Kind::HexNut,
                [across_flats.clone(), length(0.), length(0.)],
                *thread.clone(),
            ),
        };
        let assigned_material = if editing && parameters.document.get(request.body).is_some() {
            materials::resolve(&parameters.document, request.body)
                .map_err(|error| error.to_string())?
                .material
                .and_then(|id| parameters.document.get(id))
                .map(|entity| entity.name.clone())
        } else {
            None
        };
        let pinned_material = if editing && parameters.document.get(request.feature).is_some() {
            multicad_core::symbols::pinned_hardware_baseline(
                &parameters.document,
                request.body,
                request.feature,
            )
            .map_err(|error| error.to_string())?
            .and_then(|baseline| baseline.material)
        } else {
            None
        };
        let frame = request.parameters.frame();
        let field = |d| DimensionField::from_dimension(d, "mm");
        Ok(Self {
            kind,
            screw_shape,
            wood,
            screw_length_convention,
            screw_length_typed,
            screw_fields: [field(&screw_dimensions[0])?, field(&screw_dimensions[1])?],
            fields: [
                field(&dimensions[0])?,
                field(&dimensions[1])?,
                field(&dimensions[2])?,
            ],
            origin: [
                field(&frame.origin[0])?,
                field(&frame.origin[1])?,
                field(&frame.origin[2])?,
            ],
            plane: Datum::ALL
                .into_iter()
                .find(|d| d.frame().u == frame.u && d.frame().v == frame.v),
            thread: ThreadPanel::new(
                ThreadRequest::new("Hardware thread recipe", thread),
                parameters.clone(),
                vec![],
                &Default::default(),
                editing,
            )?,
            parameters,
            assigned_material,
            pinned_material,
            request,
            stamp: FormStamp::new(),
            editing,
            link: DiagramLink::default(),
        })
    }
    fn default_thread() -> ThreadParameters {
        ThreadParameters {
            major_diameter: length(6.),
            pitch: length(1.),
            length: length(5.2),
            representation: ThreadRepresentation::CosmeticEnvelope,
            ..Default::default()
        }
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub(crate) fn inspector_title(&self) -> &'static str {
        if self.editing {
            "Edit hardware"
        } else {
            "Create hardware"
        }
    }
    pub fn label(&self) -> &'static str {
        "Hardware"
    }
    pub fn request(
        &self,
        document: &Document,
        enabled: bool,
    ) -> Result<MechanicalPartRequest, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.request.name.trim().is_empty() || self.request.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let basis = self.plane.map(Datum::frame);
        let original = self.request.parameters.frame();
        let frame = PrimitiveFrame {
            origin: [
                self.origin[0].resolve(document)?,
                self.origin[1].resolve(document)?,
                self.origin[2].resolve(document)?,
            ],
            u: basis.map_or(original.u, |b| b.u),
            v: basis.map_or(original.v, |b| b.v),
        };
        let parameters = match self.kind {
            Kind::Washer => MechanicalPartParameters::Washer {
                bore_diameter: self.fields[0].resolve(document)?,
                outside_diameter: self.fields[1].resolve(document)?,
                thickness: self.fields[2].resolve(document)?,
                frame,
            },
            Kind::BearingEnvelope => MechanicalPartParameters::BearingEnvelope {
                bore_diameter: self.fields[0].resolve(document)?,
                outside_diameter: self.fields[1].resolve(document)?,
                width: self.fields[2].resolve(document)?,
                frame,
            },
            Kind::WoodScrew => self.wood.resolve(document, frame)?,
            Kind::MachineScrew => {
                let mut thread = self.thread.recipe(document, ThreadMode::NewExternal)?;
                thread.frame = frame;
                let (head, drive) = self.screw_shape.resolve(document)?;
                MechanicalPartParameters::MachineScrew {
                    underhead_length: if self.screw_length_typed {
                        None
                    } else {
                        Some(self.screw_fields[0].resolve(document)?)
                    },
                    length_input: if self.screw_length_typed {
                        let value = self.screw_fields[0].resolve(document)?;
                        Some(match self.screw_length_convention {
                            model::ScrewLengthConvention::Underhead => {
                                model::ScrewLengthInput::Underhead { value }
                            }
                            model::ScrewLengthConvention::Overall => {
                                model::ScrewLengthInput::Overall { value }
                            }
                        })
                    } else {
                        None
                    },
                    shank_diameter: self.screw_fields[1].resolve(document)?,
                    head,
                    drive,
                    thread: Box::new(thread),
                }
            }
            Kind::HexNut => {
                let mut thread = self.thread.recipe(document, ThreadMode::CutInternal)?;
                thread.frame = frame;
                MechanicalPartParameters::HexNut {
                    across_flats: self.fields[0].resolve(document)?,
                    thread: Box::new(thread),
                }
            }
        };
        parameters
            .resolve(&self.parameters)
            .map_err(|e| e.to_string())?;
        Ok(MechanicalPartRequest {
            parameters,
            ..self.request.clone()
        })
    }
    fn change_kind(&mut self, kind: Kind) {
        self.kind = kind;
        let values = match kind {
            Kind::Washer => [3.2, 7., 0.5],
            Kind::BearingEnvelope => [10., 30., 9.],
            Kind::HexNut => [10., 0., 0.],
            Kind::MachineScrew | Kind::WoodScrew => [0., 0., 0.],
        };
        if kind == Kind::MachineScrew {
            // A new selection starts from the canonical default. Reopening an
            // authored screw never enters this path or rewrites its lengths.
            if let MechanicalPartParameters::MachineScrew { thread, .. } =
                model::default_machine_screw()
                && let Ok(panel) = ThreadPanel::new(
                    ThreadRequest::new("Screw thread recipe", *thread),
                    self.parameters.clone(),
                    vec![],
                    &Default::default(),
                    false,
                )
            {
                self.thread = panel;
            }
        } else if kind == Kind::HexNut
            && let Ok(panel) = ThreadPanel::new(
                ThreadRequest::new("Nut thread recipe", Self::default_thread()),
                self.parameters.clone(),
                vec![],
                &Default::default(),
                false,
            )
        {
            self.thread = panel;
        }
        for (field, value) in self.fields.iter_mut().zip(values) {
            field.set_literal(value, "mm");
        }
    }
    /// Every linked field of the selected family in display order, for
    /// validation targeting and section reveal.
    fn linked_fields(&self) -> Vec<(Key, &DimensionField)> {
        let mut fields: Vec<(Key, &DimensionField)> = match self.kind {
            Kind::Washer => visual::WASHER.into_iter().zip(self.fields.iter()).collect(),
            Kind::BearingEnvelope => visual::BEARING
                .into_iter()
                .zip(self.fields.iter())
                .collect(),
            Kind::HexNut => {
                let mut f = vec![(visual::NUT_FLATS, &self.fields[0])];
                f.extend(self.thread.linked_fields());
                f
            }
            Kind::MachineScrew => {
                let mut f = vec![
                    (visual::SCREW_LENGTH, &self.screw_fields[0]),
                    (visual::SCREW_SHANK, &self.screw_fields[1]),
                ];
                f.extend(self.screw_shape.linked_fields());
                f.extend(self.thread.linked_fields());
                f
            }
            Kind::WoodScrew => self.wood.linked_fields(),
        };
        fields.extend(ORIGIN.into_iter().zip(self.origin.iter()));
        fields
    }
    fn callout_value(&self, key: Key) -> String {
        self.linked_fields()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map_or_else(String::new, |(_, field)| diagram::field_value(field))
    }
    /// The selected family's dimension diagram with the staged values.
    fn schematic(&self, document: &Document) -> diagram::Diagram {
        let value = |f: &DimensionField| diagram::value_of(f, document, &self.parameters);
        let thread = self.thread.diagram_values(document);
        let (head_size, head_height) = self.screw_shape.head_fields();
        let mut values = visual::Values {
            a: value(&self.fields[0]),
            b: value(&self.fields[1]),
            c: value(&self.fields[2]),
            length: value(&self.screw_fields[0]),
            shank: value(&self.screw_fields[1]),
            thread_diameter: thread.diameter,
            thread_length: thread.length,
            head_size: head_size.and_then(value),
            head_height: head_height.and_then(value),
        };
        let mut shape = visual::ScrewShape {
            head: self.screw_shape.head,
            convention: self.screw_length_convention,
            wood: false,
        };
        if self.kind == Kind::WoodScrew {
            shape = visual::ScrewShape {
                head: screw_shape::HeadKind::ExternalHex,
                convention: self.wood.convention(),
                wood: true,
            };
            values.length = value(self.wood.field(0));
            values.shank = value(self.wood.field(1));
            values.head_size = value(self.wood.field(2));
            values.head_height = value(self.wood.field(3));
            values.thread_length = value(self.wood.field(7));
        }
        visual::family(self.kind, &shape, &values)
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, self.inspector_title());
        form::preview_status(ui, self.stamp, preview);
        ui.small(crate::localization::text(
            "Custom parametric hardware. Sourced presets are available through Library.",
        ));
        let mut changed = false;
        let mut selected = self.kind;
        ui.label(crate::localization::text(if self.editing {
            "Hardware family (fixed for an existing part)"
        } else {
            "Hardware family"
        }));
        let choices: Vec<Choice<'_, Kind>> = Kind::ALL
            .into_iter()
            .map(|kind| Choice {
                value: kind,
                label: kind.label(),
                hint: kind.hint(),
                art: visual::art(kind),
            })
            .collect();
        diagram::choice_grid(
            ui,
            "mechanical-kind",
            &mut selected,
            &choices,
            !self.editing,
        );
        if selected != self.kind {
            self.change_kind(selected);
            changed = true;
        }
        ui.label(crate::localization::text("Part name"));
        changed |= ui
            .add_enabled(
                !self.editing,
                crate::controls::inspector_text_edit(&mut self.request.name)
                    .id(ui.make_persistent_id(("hardware_name", self.request.feature)))
                    .desired_width(ui.available_width()),
            )
            .changed();
        self.link.invalid = diagram::first_invalid(document, self.linked_fields());
        let schematic = self.schematic(document);
        let values: Vec<(Key, String)> = schematic
            .keys()
            .into_iter()
            .map(|key| (key, self.callout_value(key)))
            .collect();
        let value = |key: Key| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(String::new, |(_, v)| v.clone())
        };
        self.link.diagram(
            ui,
            ("hardware", self.request.feature),
            &schematic,
            240.,
            &value,
        );
        ui.small(crate::localization::text(
            "Schematic · click a dimension to edit it",
        ));
        let feature = self.request.feature;
        if self.kind == Kind::WoodScrew {
            changed |= self.wood.show_linked(ui, feature, &mut self.link);
        } else if self.kind == Kind::MachineScrew {
            egui::ComboBox::from_id_salt("screw_length_convention")
                .selected_text(match self.screw_length_convention {
                    model::ScrewLengthConvention::Underhead => "Underhead length",
                    model::ScrewLengthConvention::Overall => "Overall length",
                })
                .show_ui(ui, |ui| {
                    for (value, label) in [
                        (model::ScrewLengthConvention::Underhead, "Underhead length"),
                        (model::ScrewLengthConvention::Overall, "Overall length"),
                    ] {
                        if ui
                            .selectable_value(
                                &mut self.screw_length_convention,
                                value,
                                crate::localization::text(label),
                            )
                            .changed()
                        {
                            self.screw_length_typed = true;
                            changed = true;
                        }
                    }
                });
            for (index, (key, label)) in [
                (visual::SCREW_LENGTH, "Length"),
                (visual::SCREW_SHANK, "Shank diameter"),
            ]
            .into_iter()
            .enumerate()
            {
                changed |= self.link.field(ui, key, &mut self.screw_fields[index], (feature, "screw", index), label, "Retained millimeters or a bound expression; the selected length convention is explicit.");
            }
            changed |= self.screw_shape.show_linked(ui, feature, &mut self.link);
            ui.small(crate::localization::text("The head extends behind the neck datum. Overall length includes its actual height; underhead length runs from the neck datum to the tip. Thread length is independent and ends at the tip. Changing convention retains the authored value or expression."));
            changed |= self.thread.recipe_controls_linked(
                ui,
                ThreadMode::NewExternal,
                "Thread length",
                false,
                &mut self.link,
            );
        } else if self.kind == Kind::HexNut {
            changed |= self.link.field(
                ui,
                visual::NUT_FLATS,
                &mut self.fields[0],
                (feature, "nut-flats"),
                "Across flats",
                "Nut height and axis are retained once in the thread recipe",
            );
            changed |= self.thread.recipe_controls_linked(
                ui,
                ThreadMode::CutInternal,
                "Nut height / thread length",
                false,
                &mut self.link,
            );
        } else {
            let keys = if self.kind == Kind::Washer {
                visual::WASHER
            } else {
                visual::BEARING
            };
            for (index, (field, label)) in self
                .fields
                .iter_mut()
                .zip([
                    "Bore diameter",
                    "Outside diameter",
                    if self.kind == Kind::Washer {
                        "Thickness"
                    } else {
                        "Width"
                    },
                ])
                .enumerate()
            {
                changed |= self.link.field(
                    ui,
                    keys[index],
                    field,
                    (feature, "ring", index),
                    label,
                    "Positive dimensions; outside diameter must exceed the bore",
                );
            }
            if self.kind == Kind::BearingEnvelope {
                ui.small(crate::localization::text(
                    "Mounting envelope only. Races, rolling elements and seals are not modeled.",
                ));
            }
        }
        ui.separator();
        let placement = format!(
            "Placement · {} · base center {}, {}, {}",
            self.plane.map_or("Stored orientation", Datum::label),
            diagram::field_value(&self.origin[0]),
            diagram::field_value(&self.origin[1]),
            diagram::field_value(&self.origin[2]),
        );
        let reveal = self.link.reveals(&ORIGIN);
        let screw = matches!(self.kind, Kind::MachineScrew | Kind::WoodScrew);
        diagram::section(
            ui,
            (feature, "hardware-placement"),
            &placement,
            reveal,
            |ui| {
                ui.label(crate::localization::text("Part axis"));
                controls::inspector_combo(ui, "mechanical-plane")
                    .selected_text(self.plane.map_or("Stored orientation", Datum::label))
                    .show_ui(ui, |ui| {
                        for datum in Datum::ALL {
                            changed |= ui
                                .selectable_value(&mut self.plane, Some(datum), datum.label())
                                .changed();
                        }
                    });
                for ((key, field), label) in ORIGIN.into_iter().zip(self.origin.iter_mut()).zip([
                    "Base center X",
                    "Base center Y",
                    "Base center Z",
                ]) {
                    changed |= self.link.field(
                        ui,
                        key,
                        field,
                        key,
                        label,
                        if screw {
                            "Underhead center; shaft extends along the normal and head behind it"
                        } else {
                            "The part extends along the plane normal from this base center"
                        },
                    );
                }
            },
        );
        let validation = self.request(document, enabled);
        match &validation {
            Ok(request) => {
                let source = model::MechanicalPartDefinition {
                    output: model::BodyOutput { body: request.body },
                    parameters: request.parameters.clone(),
                    provenance: request.provenance.clone(),
                };
                if source.provenance.is_some() {
                    match source.attribution(
                        &self.parameters,
                        self.assigned_material.as_deref(),
                        self.pinned_material.as_deref(),
                    ) {
                        Ok(attribution) => {
                            let reference = attribution.reference.expect("sourced hardware");
                            ui.small(crate::localization::localized_format!(
                                "{} · reference: {}",
                                "{} · Referenz: {}",
                                attribution.basis.label(),
                                reference.designation
                            ));
                            ui.small(crate::localization::localized_format!(
                                "Assigned material: {}",
                                "Zugewiesenes Material: {}",
                                attribution
                                    .actual_material
                                    .as_deref()
                                    .unwrap_or("Unassigned")
                            ));
                            ui.small(crate::localization::localized_format!(
                                "Catalog material: {}",
                                "Katalogmaterial: {}",
                                reference.material.as_deref().unwrap_or("Not stated")
                            ));
                        }
                        Err(error) => {
                            ui.small(crate::localization::localized_format!(
                                "Hardware reference unavailable: {error}",
                                "Referenz des Befestigungsteils nicht verfügbar: {error}"
                            ));
                        }
                    }
                } else {
                    ui.small(crate::localization::text(
                        "Custom geometry · no verified catalog designation",
                    ));
                    if let Some(material) = &self.assigned_material {
                        ui.small(crate::localization::localized_format!(
                            "Assigned material: {material}",
                            "Zugewiesenes Material: {material}"
                        ));
                    }
                }
            }
            Err(error) => {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
            }
        }
        let action = form::actions(ui, validation.is_ok(), changed, self.stamp, preview);
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => {
                self.request(document, enabled)
                    .ok()
                    .map(|r| ModelEvent::Preview {
                        stamp: self.stamp,
                        request: ModelRequest::MechanicalPart(Box::new(r)),
                    })
            }
            Some(FormAction::Apply) if preview.ready(self.stamp) && validation.is_ok() => {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod length_contract_tests {
    use super::*;
    use multicad_core::{
        commands::Session, constraint_sketch::Dimension, parameters::BoundExpression,
    };
    #[test]
    fn wood_parent_form_reopens_retained_source_and_keeps_machine_controls_separate() {
        let session = Session::new(Document::new("Wood parent form").unwrap()).unwrap();
        let mut parameters = model::default_wood_screw();
        let MechanicalPartParameters::WoodScrew { parameters: wood } = &mut parameters else {
            unreachable!()
        };
        wood.length_input = model::ScrewLengthInput::Overall {
            value: Dimension::Expression {
                expression: BoundExpression::bind(session.document(), "=44", "mm", None).unwrap(),
            },
        };
        wood.frame.origin[0] = length(15.);
        let request = MechanicalPartRequest::new("Wood parent", parameters);
        let mut panel =
            MechanicalPartPanel::new(request.clone(), session.parameters().clone(), true).unwrap();
        assert!(panel.kind == Kind::WoodScrew);
        assert_eq!(panel.request(session.document(), true).unwrap(), request);
        // Machine recipe drafts must not leak into a reopened wood source.
        panel.screw_fields[0].text = "=".into();
        assert_eq!(panel.request(session.document(), true).unwrap(), request);
        panel.origin[1].text = "21".into();
        let edited = panel.request(session.document(), true).unwrap();
        assert_eq!(edited.feature, request.feature);
        assert_eq!(edited.body, request.body);
        assert_ne!(edited.parameters.frame(), request.parameters.frame());
        assert!(panel.request(session.document(), false).is_err());
    }
    #[test]
    fn one_length_control_retains_expression_and_request_ids() {
        let s = Session::new(Document::new("Length form").unwrap()).unwrap();
        // A constant expression still has authored syntax which must survive loading/editing.
        let expression = Dimension::Expression {
            expression: BoundExpression::bind(s.document(), "=13", "mm", None).unwrap(),
        };
        let mut p = model::default_machine_screw();
        let MechanicalPartParameters::MachineScrew {
            underhead_length,
            length_input,
            ..
        } = &mut p
        else {
            unreachable!()
        };
        *underhead_length = None;
        *length_input = Some(model::ScrewLengthInput::Overall {
            value: expression.clone(),
        });
        let request = MechanicalPartRequest::new("Length form", p);
        let mut panel =
            MechanicalPartPanel::new(request.clone(), s.parameters().clone(), true).unwrap();
        assert_eq!(panel.request(s.document(), true).unwrap(), request);
        panel.screw_shape.head = screw_shape::HeadKind::ExternalHex;
        panel.screw_shape.drive = screw_shape::DriveKind::ExternalHex;
        let changed = panel.request(s.document(), true).unwrap();
        assert_eq!(changed.feature, request.feature);
        let MechanicalPartParameters::MachineScrew {
            underhead_length,
            length_input,
            ..
        } = changed.parameters
        else {
            unreachable!()
        };
        assert_eq!(underhead_length, None);
        assert_eq!(
            length_input,
            Some(model::ScrewLengthInput::Overall { value: expression })
        );
    }
}

//! Thread controls keep one canonical request; native candidate receipts gate Apply.
pub(super) mod visual;
#[cfg(test)]
mod visual_tests;
use super::{
    FormStamp, PreviewState,
    body_choices::BodyChoice,
    diagram::{self, DiagramLink, Key},
    dimension::DimensionField,
    form::{self, FormAction, ModelEvent, ModelRequest},
};
use crate::{controls, egui};
use multicad_core::{
    document::{Document, EntityId},
    model::{
        self, CustomThreadProfile, PrimitiveFrame, ThreadFamily, ThreadFit, ThreadHand, ThreadMode,
        ThreadParameters, ThreadRepresentation, ThreadRequest,
    },
    parameters::EvaluatedParameters,
    sketch::Datum,
};

pub(super) struct ThreadPanel {
    request: ThreadRequest,
    parameters: EvaluatedParameters,
    stamp: FormStamp,
    choices: Vec<BodyChoice>,
    target: Option<EntityId>,
    picking_receiver: bool,
    mode: ThreadMode,
    family: ThreadFamily,
    fit: ThreadFit,
    engagement_basis: model::MetricFitEngagementBasis,
    /// The basis is only the unset default (no intent stored, no metric fit).
    /// Selecting 6g/6H then states normal-group intent explicitly instead of
    /// silently validating the whole physical thread as the mating length.
    /// Any user choice or stored intent clears it and is never overwritten.
    implicit_engagement: bool,
    engagement_length: DimensionField,
    end_treatments_enabled: bool,
    start_chamfer: bool,
    end_relief: bool,
    start_depth: DimensionField,
    end_length: DimensionField,
    end_depth: DimensionField,
    pipe: Option<model::PipeThreadIntent>,
    npt: Option<model::NptThreadIntent>,
    buttress: Option<model::ButtressIntent>,
    hand: ThreadHand,
    starts: u32,
    representation: ThreadRepresentation,
    representation_parameter: Option<EntityId>,
    name: String,
    diameter: DimensionField,
    pitch: DimensionField,
    length: DimensionField,
    preset_length_default: bool,
    radial: DimensionField,
    axial: DimensionField,
    wall: DimensionField,
    custom: [DimensionField; 5],
    origin: [DimensionField; 3],
    plane: Option<Datum>,
    editing: bool,
    error: Option<String>,
    /// Diagram ↔ field linking for the standalone Thread form.
    link: DiagramLink,
}
impl ThreadPanel {
    pub fn new(
        request: ThreadRequest,
        parameters: EvaluatedParameters,
        choices: Vec<BodyChoice>,
        selected: &std::collections::BTreeSet<EntityId>,
        editing: bool,
    ) -> Result<Self, String> {
        let p = &request.parameters;
        let custom = p.custom.clone().unwrap_or_default();
        let target = request.target.as_ref().map(|t| t.body).or_else(|| {
            choices
                .iter()
                .find(|c| selected.contains(&c.input.body))
                .map(|c| c.input.body)
        });
        let field = |dimension, unit| DimensionField::from_dimension(dimension, unit);
        let start = p.end_treatments.as_ref().and_then(|t| match &t.start {
            model::ThreadStartTreatment::Chamfer45 { radial_depth } => Some(radial_depth),
            _ => None,
        });
        let end = p.end_treatments.as_ref().and_then(|t| match &t.end {
            model::ThreadEndTreatment::CylindricalRelief {
                length,
                radial_depth,
            } => Some((length, radial_depth)),
            _ => None,
        });
        Ok(Self {
            parameters,
            stamp: FormStamp::new(),
            choices,
            target,
            picking_receiver: false,
            mode: request.mode,
            family: p.family,
            fit: p.fit,
            engagement_basis: match &p.metric_fit_engagement {
                None => model::MetricFitEngagementBasis::LegacyCompleteProfile,
                Some(model::MetricFitEngagement::IntendedLength { .. }) => {
                    model::MetricFitEngagementBasis::IntendedLength
                }
                Some(model::MetricFitEngagement::NormalGroupAssumed {}) => {
                    model::MetricFitEngagementBasis::NormalGroupAssumed
                }
            },
            implicit_engagement: p.metric_fit_engagement.is_none() && !Self::metric_fit(p.fit),
            engagement_length: field(
                match &p.metric_fit_engagement {
                    Some(model::MetricFitEngagement::IntendedLength { length }) => length,
                    _ => &p.length,
                },
                "mm",
            )?,
            end_treatments_enabled: p.end_treatments.is_some(),
            start_chamfer: start.is_some(),
            end_relief: end.is_some(),
            start_depth: field(start.unwrap_or(&model::length(0.2)), "mm")?,
            end_length: field(end.map_or(&model::length(0.5), |e| e.0), "mm")?,
            end_depth: field(end.map_or(&model::length(0.1), |e| e.1), "mm")?,
            pipe: p.pipe,
            npt: p.npt,
            buttress: p.buttress,
            hand: p.hand,
            starts: p.starts,
            representation: p.representation,
            representation_parameter: p.representation_parameter,
            name: request.name.clone(),
            diameter: field(&p.major_diameter, "mm")?,
            pitch: field(&p.pitch, "mm")?,
            length: field(&p.length, "mm")?,
            preset_length_default: !editing && *p == ThreadParameters::default(),
            radial: field(&p.radial_allowance, "mm")?,
            axial: field(&p.axial_allowance, "mm")?,
            wall: field(&p.minimum_wall, "mm")?,
            custom: [
                field(&custom.depth, "mm")?,
                field(&custom.crest_width, "mm")?,
                field(&custom.lower_flank, "deg")?,
                field(&custom.upper_flank, "deg")?,
                field(&custom.radial_taper, "ratio")?,
            ],
            origin: [
                field(&p.frame.origin[0], "mm")?,
                field(&p.frame.origin[1], "mm")?,
                field(&p.frame.origin[2], "mm")?,
            ],
            plane: Datum::ALL
                .into_iter()
                .find(|d| d.frame().u == p.frame.u && d.frame().v == p.frame.v),
            editing,
            error: None,
            link: DiagramLink::default(),
            request,
        })
    }
    pub fn stamp(&self) -> FormStamp {
        self.stamp
    }
    pub(super) fn picking_receiver(&self) -> bool {
        self.picking_receiver
    }
    pub(super) fn cancel_receiver_pick(&mut self) -> bool {
        std::mem::take(&mut self.picking_receiver)
    }
    pub(super) fn receiving_part(&self) -> Option<EntityId> {
        if self.mode == ThreadMode::NewExternal {
            None
        } else {
            self.target
        }
    }
    pub(super) fn pick_receiving_part(
        &mut self,
        hit: &crate::viewport::Hit,
        choices: Vec<BodyChoice>,
    ) -> bool {
        if !self.picking_receiver
            || !choices.iter().any(|choice| {
                choice.input.body == hit.instance && choice.input.producer == hit.geometry
            })
        {
            return false;
        }
        let changed = self.target != Some(hit.instance);
        self.choices = choices;
        self.target = Some(hit.instance);
        self.picking_receiver = false;
        if changed {
            self.error = None;
            self.stamp.changed();
        }
        true
    }
    pub fn label(&self) -> &'static str {
        "Thread"
    }
    pub fn request(&self, document: &Document, enabled: bool) -> Result<ThreadRequest, String> {
        if !enabled {
            return Err("The native modeling preview provider is unavailable".into());
        }
        if self.name.trim().is_empty() || self.name.len() > 1000 {
            return Err("Enter a name with 1–1000 bytes".into());
        }
        let mut request = self.request.clone();
        request.name = self.name.clone();
        request.mode = self.mode;
        if !self.editing {
            request.target = if self.mode == ThreadMode::NewExternal {
                None
            } else {
                Some(
                    self.choices
                        .iter()
                        .find(|choice| Some(choice.input.body) == self.target)
                        .ok_or("Choose a current receiving Part")?
                        .input
                        .clone(),
                )
            };
            request.body = request
                .target
                .as_ref()
                .map_or(self.request.body, |target| target.body);
        }
        request.parameters = self.recipe(document, self.mode)?;
        Ok(request)
    }
    pub(super) fn recipe(
        &self,
        document: &Document,
        mode: ThreadMode,
    ) -> Result<ThreadParameters, String> {
        let basis = self.plane.map(Datum::frame);
        let parameters = ThreadParameters {
            family: self.family,
            buttress: if self.family == ThreadFamily::Buttress {
                self.buttress
            } else {
                None
            },
            npt: if self.family == ThreadFamily::Npt {
                self.npt
            } else {
                None
            },
            pipe: if self.family == ThreadFamily::Bspt {
                self.pipe
            } else {
                None
            },
            custom: if self.family == ThreadFamily::Custom {
                Some(CustomThreadProfile {
                    depth: self.custom[0].resolve(document)?,
                    crest_width: self.custom[1].resolve(document)?,
                    lower_flank: self.custom[2].resolve(document)?,
                    upper_flank: self.custom[3].resolve(document)?,
                    radial_taper: self.custom[4].resolve(document)?,
                })
            } else {
                None
            },
            major_diameter: self.diameter.resolve(document)?,
            pitch: self.pitch.resolve(document)?,
            length: self.length.resolve(document)?,
            hand: self.hand,
            starts: self.starts,
            radial_allowance: self.radial.resolve(document)?,
            axial_allowance: self.axial.resolve(document)?,
            minimum_wall: self.wall.resolve(document)?,
            representation: self.representation,
            representation_parameter: self.representation_parameter,
            frame: PrimitiveFrame {
                origin: [
                    self.origin[0].resolve(document)?,
                    self.origin[1].resolve(document)?,
                    self.origin[2].resolve(document)?,
                ],
                u: basis.map_or(self.request.parameters.frame.u, |b| b.u),
                v: basis.map_or(self.request.parameters.frame.v, |b| b.v),
            },
            fit: self.fit,
            // Core accepts engagement intent only with a 6g/6H fit. Another fit
            // omits it from the request; the panel retains it for a later 6g/6H.
            metric_fit_engagement: match self.engagement_basis {
                _ if !Self::metric_fit(self.fit) => None,
                model::MetricFitEngagementBasis::LegacyCompleteProfile => None,
                model::MetricFitEngagementBasis::IntendedLength => {
                    Some(model::MetricFitEngagement::IntendedLength {
                        length: self.engagement_length.resolve(document)?,
                    })
                }
                model::MetricFitEngagementBasis::NormalGroupAssumed => {
                    Some(model::MetricFitEngagement::NormalGroupAssumed {})
                }
            },
            runout: self.request.parameters.runout,
            end_treatments: if self.end_treatments_enabled {
                Some(model::ThreadEndTreatments {
                    start: if self.start_chamfer {
                        model::ThreadStartTreatment::Chamfer45 {
                            radial_depth: self.start_depth.resolve(document)?,
                        }
                    } else {
                        model::ThreadStartTreatment::FlatCut
                    },
                    end: if self.end_relief {
                        model::ThreadEndTreatment::CylindricalRelief {
                            length: self.end_length.resolve(document)?,
                            radial_depth: self.end_depth.resolve(document)?,
                        }
                    } else {
                        model::ThreadEndTreatment::FlatCut
                    },
                })
            } else {
                None
            },
        };
        parameters
            .resolve(&self.parameters, mode)
            .map_err(|e| e.to_string())?;
        Ok(parameters)
    }
    pub(super) fn recipe_controls(
        &mut self,
        ui: &mut egui::Ui,
        mode: ThreadMode,
        length_label: &str,
        show_frame: bool,
    ) -> bool {
        let mut link = std::mem::take(&mut self.link);
        let changed = self.recipe_controls_linked(ui, mode, length_label, show_frame, &mut link);
        self.link = link;
        changed
    }
    /// Every linked recipe field in display order, for validation targeting.
    pub(super) fn linked_fields(&self) -> Vec<(Key, &DimensionField)> {
        let mut fields = vec![
            (visual::DIAMETER, &self.diameter),
            (visual::PITCH, &self.pitch),
            (visual::LENGTH, &self.length),
        ];
        if self.family == ThreadFamily::Custom {
            fields.extend(visual::CUSTOM.into_iter().zip(self.custom.iter()));
        }
        if self.engagement_basis == model::MetricFitEngagementBasis::IntendedLength {
            fields.push((visual::ENGAGEMENT, &self.engagement_length));
        }
        fields.extend([
            (visual::ALLOWANCE[0], &self.radial),
            (visual::ALLOWANCE[1], &self.axial),
        ]);
        if self.mode == ThreadMode::CutInternal {
            fields.push((visual::ALLOWANCE[2], &self.wall));
        }
        if self.end_treatments_enabled {
            if self.start_chamfer {
                fields.push((visual::START_DEPTH, &self.start_depth));
            }
            if self.end_relief {
                fields.push((visual::RELIEF_LENGTH, &self.end_length));
                fields.push((visual::RELIEF_DEPTH, &self.end_depth));
            }
        }
        fields
    }
    /// Values for the thread schematic from the staged fields.
    pub(super) fn diagram_values(&self, document: &Document) -> visual::Values {
        let value = |f: &DimensionField| diagram::value_of(f, document, &self.parameters);
        let custom = (self.family == ThreadFamily::Custom).then(|| {
            let v = |i: usize| value(&self.custom[i]).unwrap_or([0.5, 0.2, 30., 30., 0.][i]);
            [v(0), v(1), v(2), v(3), v(4)]
        });
        visual::Values {
            diameter: value(&self.diameter),
            pitch: value(&self.pitch),
            length: value(&self.length),
            custom,
            start_chamfer: self.end_treatments_enabled && self.start_chamfer,
            end_relief: self.end_treatments_enabled && self.end_relief,
        }
    }
    pub(super) fn variant(&self, mode: ThreadMode) -> visual::Variant {
        visual::Variant {
            family: self.family,
            mode,
            hand: self.hand,
            starts: self.starts,
        }
    }
    /// The staged text a thread callout shows.
    pub(super) fn callout_value(&self, key: Key) -> Option<String> {
        self.linked_fields()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, f)| diagram::field_value(f))
    }
    pub(super) fn recipe_controls_linked(
        &mut self,
        ui: &mut egui::Ui,
        mode: ThreadMode,
        length_label: &str,
        show_frame: bool,
        link: &mut DiagramLink,
    ) -> bool {
        let mut changed = false;
        ui.separator();
        ui.label(crate::localization::text("Profile family"));
        controls::inspector_combo(ui, "thread-family")
            .selected_text(self.family.label())
            .show_ui(ui, |ui| {
                for family in ThreadFamily::ALL {
                    let response = ui
                        .add_enabled(
                            family.supported(),
                            egui::Button::selectable(self.family == family, family.label()),
                        )
                        .on_hover_text(family.source())
                        .on_disabled_hover_text(crate::localization::text(
                            "Not implemented; no standard-family geometry is claimed",
                        ));
                    if response.clicked() && self.family != family {
                        changed = true;
                        self.family = family;
                        self.fit = Self::fit_for(family, mode);
                        if family != ThreadFamily::IsoMetric {
                            self.end_treatments_enabled = false;
                        }
                        if family == ThreadFamily::Buttress {
                            self.starts = 1;
                            if self.buttress.is_some() {
                                let row = model::buttress_thread_presets().remove(0);
                                self.diameter.set_exact_literal(row.diameter_mm, "mm");
                                self.pitch.set_exact_literal(row.pitch_mm, "mm");
                            }
                        }
                        if family == ThreadFamily::Npt
                            && let Some(mut npt) = self.npt
                        {
                            npt.form = if mode == ThreadMode::CutInternal {
                                model::NptThreadForm::Internal
                            } else {
                                model::NptThreadForm::External
                            };
                            self.npt = Some(npt);
                            self.diameter.set_exact_literal(npt.base_major_mm(), "mm");
                            self.pitch.set_exact_literal(npt.preset().pitch_mm, "mm");
                            self.starts = 1;
                            self.hand = ThreadHand::Right;
                        }
                        if family == ThreadFamily::Bspt
                            && let Some(mut pipe) = self.pipe
                        {
                            pipe.form = if mode == ThreadMode::CutInternal {
                                model::PipeThreadForm::Rc
                            } else {
                                model::PipeThreadForm::R
                            };
                            self.pipe = Some(pipe);
                            self.diameter.set_exact_literal(pipe.base_major_mm(), "mm");
                            self.pitch.set_exact_literal(pipe.preset().pitch_mm, "mm");
                            self.starts = 1;
                            self.hand = ThreadHand::Right;
                        }
                        if family.is_unified()
                            || family.is_rounded()
                            || family == ThreadFamily::Round
                        {
                            self.starts = 1;
                        }
                    }
                }
            });
        ui.small(self.family.source());
        if self.family == ThreadFamily::Buttress {
            changed |= self.buttress_controls(ui);
        }
        if self.family == ThreadFamily::Round {
            changed |= self.round_controls(ui);
        }
        if self.family.is_lead_screw() {
            changed |= self.lead_screw_controls(ui);
        }
        if self.family == ThreadFamily::Npt {
            changed |= self.npt_controls(ui, mode);
        }
        if self.family == ThreadFamily::Bspt {
            changed |= self.pipe_controls(ui, mode);
        }
        if self.family.is_rounded() {
            changed |= self.rounded_controls(ui, mode);
        }
        if self.family == ThreadFamily::IsoMetric {
            let mut preset = None;
            controls::inspector_combo(ui, "thread-preset")
                .selected_text(crate::localization::text("Choose a sourced metric preset…"))
                .show_ui(ui, |ui| {
                    for p in model::metric_thread_presets() {
                        if ui.selectable_label(false, &p.designation).clicked() {
                            preset = Some(p);
                        }
                    }
                });
            if let Some(p) = preset {
                self.diameter = DimensionField::from_dimension(&model::length(p.diameter_mm), "mm")
                    .expect("finite preset");
                self.pitch = DimensionField::from_dimension(&model::length(p.pitch_mm), "mm")
                    .expect("finite preset");
                changed = true;
            }
            changed |= self.metric_fit_controls(ui, mode);
        }
        if self.family.is_unified() {
            let fit = Self::fit_for(self.family, mode);
            ui.label(crate::localization::text("Fit class"));
            controls::inspector_combo(ui, "thread-fit")
                .selected_text(self.fit.label())
                .show_ui(ui, |ui| {
                    for class in [ThreadFit::Unified2A, ThreadFit::Unified2B] {
                        if ui
                            .add_enabled(
                                class == fit,
                                egui::Button::selectable(self.fit == class, class.label()),
                            )
                            .on_disabled_hover_text(crate::localization::text(
                                "Choose an external or internal thread mode for this class",
                            ))
                            .clicked()
                        {
                            changed |= self.fit != class;
                            self.fit = class;
                        }
                    }
                });
            let mut selected = None;
            let presets: Vec<_> = model::unified_thread_presets()
                .into_iter()
                .filter(|p| p.family == self.family)
                .collect();
            controls::inspector_combo(ui, "thread-unified-preset")
                .selected_text(crate::localization::localized_format!(
                    "Choose a sourced {} preset…",
                    "Eine Vorlage mit Quelldaten für {} wählen …",
                    self.family.label()
                ))
                .show_ui(ui, |ui| {
                    for p in &presets {
                        if ui
                            .selectable_label(false, &p.designation)
                            .on_hover_text(crate::localization::localized_format!(
                                "{} in nominal · {} TPI · {:.9} mm pitch",
                                "Nennmaß {} in · {} TPI · Steigung {:.9} mm",
                                p.nominal_diameter_inch,
                                p.threads_per_inch,
                                p.pitch_mm
                            ))
                            .clicked()
                        {
                            selected = Some(p.clone());
                        }
                    }
                });
            if let Some(p) = selected {
                self.diameter
                    .set_exact_literal(p.nominal_diameter_inch, "in");
                self.pitch.set_exact_literal(p.pitch_mm, "mm");
                if self.preset_length_default {
                    self.length.set_exact_literal(3. * p.pitch_mm, "mm");
                }
                self.starts = 1;
                self.fit = fit;
                changed = true;
            }
            ui.small(crate::localization::text("Only listed 1/4 and 5/16 inch sizes, single-start uncoated UN flat roots. UNR and other classes are unavailable."));
            ui.small(crate::localization::text("Thread length must not exceed 1.5 times the nominal diameter. Physical fit and current ASME compliance are unverified."));
            ui.collapsing("Published size and fit limits", |ui| {
                for p in &presets {
                    ui.strong(crate::localization::localized_format!(
                        "{} · {} TPI",
                        "{} · {} TPI",
                        p.designation,
                        p.threads_per_inch
                    ));
                    let limits = if mode == ThreadMode::CutInternal {
                        &p.internal
                    } else {
                        &p.external
                    };
                    Self::show_limits(ui, limits);
                }
            });
        }
        changed |= link.field(
            ui,
            visual::DIAMETER,
            &mut self.diameter,
            "thread-diameter",
            "Nominal major diameter",
            "Basic crest diameter at the base plane, before fabrication allowance",
        );
        changed |= link.field(
            ui,
            visual::PITCH,
            &mut self.pitch,
            "thread-pitch",
            "Pitch",
            "Axial spacing of adjacent threads; lead = pitch × starts",
        );
        let length_changed = link.field(
            ui,
            visual::LENGTH,
            &mut self.length,
            "thread-length",
            length_label,
            "Complete receiving length from the base plane; at least one pitch",
        );
        self.preset_length_default &= !length_changed;
        changed |= length_changed;
        let starts_enabled = !(self.family == ThreadFamily::IsoMetric
            && (self.fit != ThreadFit::NominalBasic || self.end_treatments_enabled))
            && !self.family.is_unified()
            && !self.family.is_rounded()
            && !matches!(
                self.family,
                ThreadFamily::Bspt
                    | ThreadFamily::Npt
                    | ThreadFamily::Buttress
                    | ThreadFamily::Round
            );
        ui.add_enabled_ui(starts_enabled, |ui| {
            changed |= crate::numeric_field::NumericField::new(
                crate::localization::text("Starts"),
                "count",
            )
            .id(ui.make_persistent_id("thread-starts"))
            .value(ui, &mut self.starts, 1..=8)
            .input
            .changed();
        });
        ui.horizontal(|ui| {
            for (hand, label) in [
                (ThreadHand::Right, "Right hand"),
                (ThreadHand::Left, "Left hand"),
            ] {
                ui.add_enabled_ui(
                    !matches!(self.family, ThreadFamily::Bspt | ThreadFamily::Npt)
                        || hand == ThreadHand::Right,
                    |ui| {
                        changed |= ui
                            .radio_value(&mut self.hand, hand, crate::localization::text(label))
                            .changed();
                    },
                );
            }
        });
        if self.family == ThreadFamily::Custom {
            for ((key, field), label) in
                visual::CUSTOM.into_iter().zip(self.custom.iter_mut()).zip([
                    "Radial thread depth",
                    "Axial crest width",
                    "Lower flank from radial (deg)",
                    "Upper flank from radial (deg)",
                    "Radius taper (mm/mm)",
                ])
            {
                changed |= link.field(
                    ui,
                    key,
                    field,
                    key,
                    label,
                    "Explicit custom axial profile; diameter taper is twice radius taper",
                );
            }
        }
        if matches!(
            self.fit,
            ThreadFit::Metric6gExternal | ThreadFit::Metric6HInternal
        ) || self.engagement_basis != model::MetricFitEngagementBasis::LegacyCompleteProfile
        {
            ui.strong(crate::localization::text("Metric fit engagement"));
            for (basis, label) in [
                (
                    model::MetricFitEngagementBasis::LegacyCompleteProfile,
                    "Use complete physical thread",
                ),
                (
                    model::MetricFitEngagementBasis::IntendedLength,
                    "Declare intended engagement",
                ),
                (
                    model::MetricFitEngagementBasis::NormalGroupAssumed,
                    "Assume normal group; mate unknown",
                ),
            ] {
                if ui
                    .radio_value(
                        &mut self.engagement_basis,
                        basis,
                        crate::localization::text(label),
                    )
                    .changed()
                {
                    self.implicit_engagement = false;
                    changed = true;
                }
            }
            if !Self::metric_fit(self.fit) {
                ui.small(crate::localization::text("The selected fit uses no metric engagement; this choice is retained for 6g/6H."));
            } else if self.implicit_engagement
                && self.engagement_basis == model::MetricFitEngagementBasis::NormalGroupAssumed
            {
                ui.small(crate::localization::localized_format!("No mating depth was given, so {} assumes the normal engagement group. Declare the intended engagement, or choose the complete physical thread to validate all {} of it.", "Es wurde keine Eingriffstiefe angegeben. Daher verwendet {} die normale Eingriffslängengruppe. Die vorgesehene Eingriffslänge angeben oder das vollständige physische Gewinde wählen, um seine gesamte Länge ({}) zu prüfen.",
                    self.fit.label(),
                    diagram::field_value(&self.length)
                ));
            }
            if self.engagement_basis == model::MetricFitEngagementBasis::IntendedLength {
                changed |= link.field(
                    ui,
                    visual::ENGAGEMENT,
                    &mut self.engagement_length,
                    visual::ENGAGEMENT,
                    "Intended engagement",
                    "Mating length inside the complete thread profile; does not shorten the screw",
                );
            }
            ui.small(crate::localization::text("Fit intent does not verify assembled engagement, strength or blind-hole clearance."));
        }
        ui.separator();
        let allowance_title = format!(
            "Fabrication allowance · radial {} · axial {}",
            diagram::field_value(&self.radial),
            diagram::field_value(&self.axial)
        );
        let reveal = link.reveals(&visual::ALLOWANCE);
        diagram::section(ui, "thread-allowance", &allowance_title, reveal, |ui| {
            ui.small(crate::localization::text("Separate from the nominal basic profile. Positive clearance shrinks external material or enlarges an internal cut."));
            changed |= link.field(
                ui,
                visual::ALLOWANCE[0],
                &mut self.radial,
                visual::ALLOWANCE[0],
                "Radial clearance",
                "Millimetres on radius; not an ISO tolerance class",
            );
            changed |= link.field(
                ui,
                visual::ALLOWANCE[1],
                &mut self.axial,
                visual::ALLOWANCE[1],
                "Axial clearance",
                "Total tooth-width allowance in millimetres",
            );
            if self.family.is_rounded() || self.family == ThreadFamily::Bspt {
                ui.small(crate::localization::text("Rounded profiles currently require zero axial clearance; radial clearance must remain within the selected fit limits."));
            }
            if self.family == ThreadFamily::Npt {
                ui.small(
                    crate::localization::text("NPT requires zero axial clearance and radial clearance from zero to pitch / 32."),
                );
            }
            if mode == ThreadMode::CutInternal {
                changed |= link.field(
                    ui,
                    visual::ALLOWANCE[2],
                    &mut self.wall,
                    visual::ALLOWANCE[2],
                    "Minimum receiving wall",
                    "Required material around the complete thread, beyond the major radius",
                );
            }
        });
        changed |= self.representation_controls(ui);
        if show_frame && self.family == ThreadFamily::IsoMetric {
            changed |= ui
                .checkbox(
                    &mut self.end_treatments_enabled,
                    "Custom entry and end relief",
                )
                .changed();
            if self.end_treatments_enabled {
                self.starts = 1;
                changed |= ui
                    .checkbox(
                        &mut self.start_chamfer,
                        crate::localization::text("45° entry chamfer at z = 0"),
                    )
                    .changed();
                if self.start_chamfer {
                    changed |= link.field(
                        ui,
                        visual::START_DEPTH,
                        &mut self.start_depth,
                        visual::START_DEPTH,
                        "Entry radial depth",
                        "Authored millimetres on radius; axial extent equals radial depth",
                    );
                }
                changed |= ui
                    .checkbox(
                        &mut self.end_relief,
                        crate::localization::text("Cylindrical relief at z = length"),
                    )
                    .changed();
                if self.end_relief {
                    changed |= link.field(
                        ui,
                        visual::RELIEF_LENGTH,
                        &mut self.end_length,
                        visual::RELIEF_LENGTH,
                        "Relief axial length",
                        "Consumes the end of the authored length",
                    );
                    changed |= link.field(
                        ui,
                        visual::RELIEF_DEPTH,
                        &mut self.end_depth,
                        visual::RELIEF_DEPTH,
                        "Relief radial depth",
                        "Beyond the external root or internal major radius",
                    );
                }
                ui.small(crate::localization::text("Custom geometry inside unchanged length. Retains at least one full pitch. Not DIN 76 shoulder relief or natural runout. Modeled geometry required."));
            }
        }
        if show_frame {
            ui.separator();
            let title = format!(
                "Axis placement · {}",
                self.plane.map_or("Stored orientation", Datum::label)
            );
            let reveal = link.reveals(&visual::ORIGIN);
            diagram::section(ui, "thread-placement", &title, reveal, |ui| {
                ui.label(crate::localization::text("Axis plane"));
                controls::inspector_combo(ui, "thread-plane")
                    .selected_text(self.plane.map_or("Stored orientation", Datum::label))
                    .show_ui(ui, |ui| {
                        for datum in Datum::ALL {
                            changed |= ui
                                .selectable_value(&mut self.plane, Some(datum), datum.label())
                                .changed();
                        }
                    });
                ui.small(crate::localization::text("The thread axis follows the plane normal. Origin is the base center in project coordinates."));
                for ((key, field), label) in visual::ORIGIN
                    .into_iter()
                    .zip(self.origin.iter_mut())
                    .zip(["Base center X", "Base center Y", "Base center Z"])
                {
                    changed |= link.field(
                        ui,
                        key,
                        field,
                        key,
                        label,
                        "Explicit axis placement; formulas may reference $parameters",
                    );
                }
            });
        }
        changed | self.sync_implicit_engagement()
    }
    fn metric_fit(fit: ThreadFit) -> bool {
        matches!(
            fit,
            ThreadFit::Metric6gExternal | ThreadFit::Metric6HInternal
        )
    }
    /// Keeps an unset default engagement meaningful for the current fit: an
    /// explicit normal group for 6g/6H, no intent otherwise. Returns whether
    /// the staged recipe changed.
    fn sync_implicit_engagement(&mut self) -> bool {
        if !self.implicit_engagement {
            return false;
        }
        let basis = if Self::metric_fit(self.fit) {
            model::MetricFitEngagementBasis::NormalGroupAssumed
        } else {
            model::MetricFitEngagementBasis::LegacyCompleteProfile
        };
        let changed = self.engagement_basis != basis;
        self.engagement_basis = basis;
        changed
    }
    #[cfg(test)]
    pub(super) fn set_intended_engagement_mm(&mut self, value: f64) {
        self.engagement_length.set_literal(value, "mm");
    }
    fn representation_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        ui.separator();
        ui.strong(crate::localization::text("Representation"));
        let effective = ThreadParameters {
            representation: self.representation,
            representation_parameter: self.representation_parameter,
            ..Default::default()
        }
        .resolved_representation(&self.parameters);
        if self.representation_parameter.is_some() {
            ui.add(egui::Label::new(crate::localization::text("Thread representation follows a parameter; edit its value in Project or the Library instance")).wrap());
            match &effective {
                Ok(value) => {
                    ui.label(crate::localization::localized_format!(
                        "Effective representation: {}",
                        "Wirksame Darstellung: {}",
                        value.label()
                    ));
                }
                Err(error) => {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(error.to_string()),
                    );
                }
            }
            if ui
                .button(crate::localization::text("Use fixed thread representation"))
                .clicked()
            {
                if let Ok(value) = &effective {
                    self.representation = *value;
                }
                self.representation_parameter = None;
                changed = true;
            }
        }
        if self.representation_parameter.is_none() {
            for representation in [
                ThreadRepresentation::Modeled,
                ThreadRepresentation::CosmeticEnvelope,
            ] {
                changed |= ui
                    .radio_value(
                        &mut self.representation,
                        representation,
                        representation.label(),
                    )
                    .changed();
            }
        }
        let cosmetic = if self.representation_parameter.is_some() {
            matches!(effective, Ok(ThreadRepresentation::CosmeticEnvelope))
        } else {
            self.representation == ThreadRepresentation::CosmeticEnvelope
        };
        if cosmetic {
            ui.colored_label(
                egui::Color32::YELLOW,
                "Display only. Switch to Modeled before STEP, mesh or print export.",
            );
        }
        changed
    }
    fn buttress_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        let mut selected = None;
        controls::inspector_combo(ui, "thread-buttress-preset")
            .selected_text(crate::localization::text("Choose sourced ST size…"))
            .show_ui(ui, |ui| {
                for row in model::buttress_thread_presets() {
                    if ui.selectable_label(false, row.designation).clicked() {
                        selected = Some(row);
                    }
                }
            });
        if let Some(row) = selected {
            let side = self
                .buttress
                .map_or(model::ButtressLoadFlankSide::NegativeAxisSide, |b| {
                    b.load_flank_side
                });
            self.buttress = Some(model::ButtressIntent {
                series: row.series,
                load_flank_side: side,
            });
            self.diameter.set_exact_literal(row.diameter_mm, "mm");
            self.pitch.set_exact_literal(row.pitch_mm, "mm");
            if self.preset_length_default {
                self.length.set_exact_literal(3. * row.pitch_mm, "mm");
            }
            self.starts = 1;
            self.fit = ThreadFit::NominalBasic;
            changed = true;
        }
        if let Some(intent) = &mut self.buttress {
            ui.label(crate::localization::text("3° load flank placement"));
            for (side, label) in [
                (
                    model::ButtressLoadFlankSide::NegativeAxisSide,
                    "Negative local axis side",
                ),
                (
                    model::ButtressLoadFlankSide::PositiveAxisSide,
                    "Positive local axis side",
                ),
            ] {
                changed |= ui
                    .radio_value(
                        &mut intent.load_flank_side,
                        side,
                        crate::localization::text(label),
                    )
                    .changed();
            }
        }
        ui.small(crate::localization::text("The side names the external tooth's 3° face, independently of RH/LH. It does not name applied force; the mating material normal reverses."));
        ui.small(crate::localization::text("BIS 2004 nominal ST20×4 only, one start. External roots are circular; the internal cutter is flat. Axial fabrication allowance is zero. No default 7e/7H fit class is claimed."));
        changed
    }
    fn round_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut selected = None;
        controls::inspector_combo(ui, "thread-round-preset")
            .selected_text(crate::localization::text("Choose a sourced Rd preset…"))
            .show_ui(ui, |ui| {
                for row in model::round_thread_presets() {
                    if ui.selectable_label(false, row.designation).clicked() {
                        selected = Some(row);
                    }
                }
            });
        if let Some(row) = &selected {
            self.diameter.set_exact_literal(row.diameter_mm, "mm");
            self.pitch
                .set_exact_literal(1. / f64::from(row.threads_per_inch), "in");
            if self.preset_length_default {
                self.length.set_exact_literal(3. * row.pitch_mm, "mm");
            }
            self.fit = ThreadFit::NominalBasic;
            self.starts = 1;
        }
        ui.small(crate::localization::text("Metric nominal diameter with reciprocal-inch pitch. True 30° circular crest/root profiles; external and internal threads use different radii."));
        ui.small(crate::localization::text("Nominal source contour and radial crest clearance; RH/LH, one start, zero axial fabrication allowance. No fit-class or physical-fit certification."));
        selected.is_some()
    }
    fn lead_screw_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let mut selected = None;
        controls::inspector_combo(ui, "thread-lead-screw-preset")
            .selected_text(crate::localization::localized_format!(
                "Choose a sourced {} preset…",
                "Eine Vorlage mit Quelldaten für {} wählen …",
                self.family.label()
            ))
            .show_ui(ui, |ui| {
                for row in model::lead_screw_presets()
                    .into_iter()
                    .filter(|p| p.family == self.family)
                {
                    if ui.selectable_label(false, row.designation).clicked() {
                        selected = Some(row);
                    }
                }
            });
        if let Some(row) = &selected {
            if let Some(inches) = row.nominal_diameter_inch {
                self.diameter.set_exact_literal(inches, "in");
            } else {
                self.diameter.set_exact_literal(row.diameter_mm, "mm");
            }
            if let Some(tpi) = row.threads_per_inch {
                self.pitch.set_exact_literal(1. / f64::from(tpi), "in");
            } else {
                self.pitch.set_exact_literal(row.pitch_mm, "mm");
            }
            if self.preset_length_default {
                self.length.set_exact_literal(3. * row.pitch_mm, "mm");
            }
            self.fit = ThreadFit::NominalBasic;
        }
        ui.small(crate::localization::text("Nominal sharp limiting profiles with separate source crest/root clearance. Equal basic pitch diameters have zero theoretical flank allowance; fabrication clearance is separate."));
        ui.small(crate::localization::text("RH/LH, 1–8 starts are bounded engineering geometry. Pitch is adjacent thread spacing; lead is pitch × starts. No fit-class or physical-fit certification."));
        selected.is_some()
    }
    fn rounded_controls(&mut self, ui: &mut egui::Ui, mode: ThreadMode) -> bool {
        let mut changed = false;
        let fit = Self::fit_for(self.family, mode);
        let classes = if self.family == ThreadFamily::Bspp {
            [ThreadFit::BsppClassBExternal, ThreadFit::BsppInternal]
        } else {
            [
                ThreadFit::WhitworthMediumExternal,
                ThreadFit::WhitworthMediumInternal,
            ]
        };
        ui.label(crate::localization::text("Fit class"));
        controls::inspector_combo(ui, "thread-rounded-fit")
            .selected_text(self.fit.label())
            .show_ui(ui, |ui| {
                for class in classes {
                    if ui
                        .add_enabled(
                            class == fit,
                            egui::Button::selectable(self.fit == class, class.label()),
                        )
                        .on_disabled_hover_text(crate::localization::text(
                            "Choose the corresponding external or internal thread mode",
                        ))
                        .clicked()
                    {
                        changed |= self.fit != class;
                        self.fit = class;
                    }
                }
            });
        let presets: Vec<_> = model::whitworth_thread_presets()
            .into_iter()
            .filter(|p| p.family == self.family)
            .collect();
        let mut selected = None;
        controls::inspector_combo(ui, "thread-rounded-preset")
            .selected_text(crate::localization::localized_format!(
                "Choose a sourced {} preset…",
                "Eine Vorlage mit Quelldaten für {} wählen …",
                self.family.label()
            ))
            .show_ui(ui, |ui| {
                for p in &presets {
                    if ui
                        .selectable_label(false, &p.designation)
                        .on_hover_text(crate::localization::localized_format!(
                            "Physical major {:.6} mm · {} TPI · {:.9} mm pitch",
                            "Tatsächlicher Außen-Ø {:.6} mm · {} TPI · Steigung {:.9} mm",
                            p.diameter_mm,
                            p.threads_per_inch,
                            p.pitch_mm
                        ))
                        .clicked()
                    {
                        selected = Some(p.clone());
                    }
                }
            });
        if let Some(p) = selected {
            if let Some(inches) = p.nominal_diameter_inch {
                self.diameter.set_exact_literal(inches, "in");
            } else {
                self.diameter.set_exact_literal(p.diameter_mm, "mm");
            }
            self.pitch.set_exact_literal(p.pitch_mm, "mm");
            if self.preset_length_default {
                self.length.set_exact_literal(3. * p.pitch_mm, "mm");
            }
            self.starts = 1;
            self.fit = fit;
            changed = true;
        }
        ui.small(crate::localization::text("55° profile with circular crests and roots. Listed sizes support one start and zero axial relief."));
        if self.family == ThreadFamily::Bspp {
            ui.small(crate::localization::text("G pipe-size labels are nominal; use the listed physical major diameter. A BSPP joint seals outside the thread."));
        } else {
            ui.small(crate::localization::text("Uncoated Medium limits from BS 84:2007; supported engagement is at most 15 pitches."));
        }
        ui.collapsing("Published size and fit limits", |ui| {
            for p in &presets {
                ui.strong(crate::localization::localized_format!(
                    "{} · {} TPI",
                    "{} · {} TPI",
                    p.designation,
                    p.threads_per_inch
                ));
                Self::show_limits(
                    ui,
                    if mode == ThreadMode::CutInternal {
                        &p.internal
                    } else {
                        &p.external
                    },
                );
            }
        });
        changed
    }
    fn fit_for(family: ThreadFamily, mode: ThreadMode) -> ThreadFit {
        if family == ThreadFamily::Npt {
            ThreadFit::NptHistoricalMidpoint
        } else if family == ThreadFamily::Bspt {
            ThreadFit::BsptNominal
        } else if matches!(family, ThreadFamily::Bsw | ThreadFamily::Bsf) {
            if mode == ThreadMode::CutInternal {
                ThreadFit::WhitworthMediumInternal
            } else {
                ThreadFit::WhitworthMediumExternal
            }
        } else if family == ThreadFamily::Bspp {
            if mode == ThreadMode::CutInternal {
                ThreadFit::BsppInternal
            } else {
                ThreadFit::BsppClassBExternal
            }
        } else if !family.is_unified() {
            ThreadFit::NominalBasic
        } else if mode == ThreadMode::CutInternal {
            ThreadFit::Unified2B
        } else {
            ThreadFit::Unified2A
        }
    }
    fn npt_controls(&mut self, ui: &mut egui::Ui, mode: ThreadMode) -> bool {
        let form = if mode == ThreadMode::CutInternal {
            model::NptThreadForm::Internal
        } else {
            model::NptThreadForm::External
        };
        let mut selected = None;
        controls::inspector_combo(ui, "thread-npt-preset")
            .selected_text(self.npt.map_or("Choose sourced NPT size…".into(), |p| {
                format!("NPT {}", p.preset().size_label)
            }))
            .show_ui(ui, |ui| {
                for row in model::npt_thread_presets() {
                    if ui
                        .selectable_label(
                            self.npt
                                .is_some_and(|p| p.size == row.size && p.form == form),
                            format!("NPT {} · {} TPI", row.size_label, row.threads_per_inch),
                        )
                        .clicked()
                    {
                        selected = Some(model::NptThreadIntent {
                            form,
                            size: row.size,
                            gauge: model::NptGaugeConvention::Nbs1959PlainFace,
                            truncation: model::NptTruncationTarget::MidpointConeParallel,
                        });
                    }
                }
            });
        if let Some(npt) = selected {
            self.npt = Some(npt);
            self.diameter.set_exact_literal(npt.base_major_mm(), "mm");
            self.pitch.set_exact_literal(npt.preset().pitch_mm, "mm");
            if self.preset_length_default {
                self.length.set_exact_literal(npt.default_length_mm(), "mm");
            }
            self.fit = ThreadFit::NptHistoricalMidpoint;
            self.starts = 1;
            self.hand = ThreadHand::Right;
        }
        if let Some(npt) = self.npt {
            ui.small(crate::localization::localized_format!("Gauge {:.6} mm inward · radius slope {:+.5} · nominal gauge pitch diameter {:.6} mm", "Lehrenebene {:.6} mm nach innen · Radiussteigung {:+.5} · Nenn-Flanken-Ø an der Lehrenebene {:.6} mm", npt.gauge_offset_mm(),npt.radial_taper(),npt.preset().published.e1_inch*25.4));
            ui.small(if form==model::NptThreadForm::External {"External length is sourced L2; crests are clipped to nominal pipe stock OD."}else{"Internal depth includes three wrench turns plus positive gauge travel; the default adds one pitch of gauge travel."});
        }
        ui.small(crate::localization::text("Historical NBS 1959 dimensions; midpoint cone-parallel truncations. RH, one start, 1/8 and 1/4 only. NPTF and vanish/runout are unavailable."));
        selected.is_some()
    }
    fn pipe_controls(&mut self, ui: &mut egui::Ui, mode: ThreadMode) -> bool {
        let form = if mode == ThreadMode::CutInternal {
            model::PipeThreadForm::Rc
        } else {
            model::PipeThreadForm::R
        };
        let mut selected = None;
        controls::inspector_combo(ui, "thread-pipe-preset")
            .selected_text(self.pipe.map_or("Choose sourced R/Rc size…".into(), |p| {
                format!(
                    "{} {}",
                    if p.form == model::PipeThreadForm::R {
                        "R"
                    } else {
                        "Rc"
                    },
                    p.preset().size_label
                )
            }))
            .show_ui(ui, |ui| {
                for row in model::pipe_thread_presets() {
                    if ui
                        .selectable_label(
                            self.pipe
                                .is_some_and(|p| p.size == row.size && p.form == form),
                            format!(
                                "{} {} · {} TPI",
                                if form == model::PipeThreadForm::R {
                                    "R"
                                } else {
                                    "Rc"
                                },
                                row.size_label,
                                row.threads_per_inch
                            ),
                        )
                        .clicked()
                    {
                        selected = Some(model::PipeThreadIntent {
                            form,
                            size: row.size,
                            gauge: model::PipeGaugeConvention::Iso7Nominal1994,
                        });
                    }
                }
            });
        if let Some(pipe) = selected {
            self.pipe = Some(pipe);
            self.diameter.set_exact_literal(pipe.base_major_mm(), "mm");
            self.pitch.set_exact_literal(pipe.preset().pitch_mm, "mm");
            if self.preset_length_default {
                self.length
                    .set_exact_literal(pipe.default_length_mm(), "mm");
            }
            self.fit = ThreadFit::BsptNominal;
            self.starts = 1;
            self.hand = ThreadHand::Right;
        }
        if let Some(pipe) = self.pipe {
            ui.small(crate::localization::localized_format!("{} reference · gauge {:.6} mm inward · radius slope {:+.5} · gauge major {:.3} mm", "Referenz: {} · Lehrenebene {:.6} mm nach innen · Radiussteigung {:+.5} · Außen-Ø an der Lehrenebene {:.3} mm",
                if pipe.form == model::PipeThreadForm::R {
                    "Small end"
                } else {
                    "Fitting face"
                },
                pipe.gauge_offset_mm(),
                pipe.radial_taper(),
                pipe.preset().gauge_major_mm
            ));
            ui.small(crate::localization::localized_format!("Minimum complete/useful length {:.6} mm. Nominal gauge; position tolerance ±{} turns. Flat ends, no washout.", "Mindestlänge des vollständigen, nutzbaren Profils: {:.6} mm. Nennposition der Lehre mit einer Toleranz von ±{} Umdrehungen. Ebene Enden ohne Gewindeauslauf.", pipe.default_length_mm(), if pipe.form == model::PipeThreadForm::R { 1. } else { 1.25 }));
        }
        ui.small(crate::localization::text("Right-hand R/Rc 1/8 and 1/4 only; Rp unavailable. Suitable jointing medium is required; geometry does not certify sealing or pressure rating."));
        selected.is_some()
    }
    fn metric_fit_controls(&mut self, ui: &mut egui::Ui, mode: ThreadMode) -> bool {
        let mut changed = false;
        let mode_fit = if mode == ThreadMode::CutInternal {
            ThreadFit::Metric6HInternal
        } else {
            ThreadFit::Metric6gExternal
        };
        ui.label(crate::localization::text("Fit class"));
        controls::inspector_combo(ui, "thread-metric-fit")
            .selected_text(self.fit.label())
            .show_ui(ui, |ui| {
                for class in [
                    ThreadFit::NominalBasic,
                    ThreadFit::Metric6gExternal,
                    ThreadFit::Metric6HInternal,
                ] {
                    if ui
                        .add_enabled(
                            class == ThreadFit::NominalBasic || class == mode_fit,
                            egui::Button::selectable(self.fit == class, class.label()),
                        )
                        .on_disabled_hover_text(crate::localization::text(
                            "Choose the matching external/internal mode",
                        ))
                        .clicked()
                    {
                        changed |= self.fit != class;
                        self.fit = class;
                        if class != ThreadFit::NominalBasic {
                            self.starts = 1;
                        }
                    }
                }
            });
        let mut selected = None;
        controls::inspector_combo(ui, "thread-metric-fit-preset")
            .selected_text(crate::localization::text(
                "Choose a sourced M3/M6 fit preset…",
            ))
            .show_ui(ui, |ui| {
                for p in model::metric_fit_presets() {
                    if ui
                        .selectable_label(
                            false,
                            format!("{} · {}", p.designation, mode_fit.label()),
                        )
                        .clicked()
                    {
                        selected = Some(p);
                    }
                }
            });
        if let Some(p) = selected {
            self.diameter.set_exact_literal(p.diameter_mm, "mm");
            self.pitch.set_exact_literal(p.pitch_mm, "mm");
            self.fit = mode_fit;
            self.starts = 1;
            if self.preset_length_default {
                self.length.set_exact_literal(p.diameter_mm, "mm");
            }
            changed = true;
        }
        ui.small(crate::localization::text("6g/6H: historical 2001/1998 source, M3×0.5 and M6×1 only, one start. Other metric sizes retain Nominal basic. Fabrication allowance cannot change the selected class or its limits."));
        ui.collapsing("Published metric fit limits", |ui| {
            for p in model::metric_fit_presets() {
                ui.strong(p.designation);
                ui.small(crate::localization::localized_format!(
                    "Complete profile engagement > {} and ≤ {} mm",
                    "Eingriff mit vollständigem Profil > {} und ≤ {} mm",
                    p.engagement_over_mm,
                    p.engagement_up_to_mm
                ));
                Self::show_limits(
                    ui,
                    &if mode == ThreadMode::CutInternal {
                        p.internal
                    } else {
                        p.external
                    },
                );
            }
        });
        changed
    }
    fn show_limits(ui: &mut egui::Ui, limits: &model::ThreadFitLimits) {
        for (label, range) in [
            ("Major", &limits.major),
            ("Pitch", &limits.pitch),
            ("Minor", &limits.minor),
        ] {
            let text = match (range.min_mm, range.max_mm) {
                (Some(min), Some(max)) => format!("{min:.6} to {max:.6} mm"),
                (Some(min), None) => format!("at least {min:.6} mm"),
                (None, Some(max)) => format!("at most {max:.6} mm"),
                (None, None) => "No published bound in this table".into(),
            };
            ui.small(crate::localization::localized_format!(
                "{label} diameter: {text}",
                "Durchmesser ({label}): {text}"
            ));
        }
    }
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        enabled: bool,
        preview: PreviewState<'_>,
    ) -> Option<ModelEvent> {
        controls::inspector_layout(ui);
        crate::controls::inspector_tool_label(ui, "Thread");
        ui.small(crate::localization::text("Preview checks the complete native solid before one undoable Apply. End geometry is explicit; no automatic runout."));
        ui.label(if self.mode == ThreadMode::NewExternal {
            "Part name"
        } else {
            "Feature name"
        });
        let mut changed = ui
            .add_enabled(
                !self.editing,
                crate::controls::inspector_text_edit(&mut self.name)
                    .desired_width(ui.available_width()),
            )
            .changed();
        let previous_mode = self.mode;
        ui.add_enabled_ui(!self.editing, |ui| {
            controls::inspector_combo(ui, "thread-mode")
                .selected_text(match self.mode {
                    ThreadMode::NewExternal => "New threaded shaft",
                    ThreadMode::CutExternal => "Cut external thread",
                    ThreadMode::CutInternal => "Cut internal thread",
                })
                .show_ui(ui, |ui| {
                    for (mode, label) in [
                        (ThreadMode::NewExternal, "New threaded shaft"),
                        (ThreadMode::CutExternal, "Cut external thread"),
                        (ThreadMode::CutInternal, "Cut internal thread"),
                    ] {
                        changed |= ui
                            .selectable_value(
                                &mut self.mode,
                                mode,
                                crate::localization::text(label),
                            )
                            .changed();
                    }
                });
            if self.mode != ThreadMode::NewExternal {
                ui.label(crate::localization::text("Receiving Part"));
                if let Some(selected) = self
                    .choices
                    .iter()
                    .find(|c| Some(c.input.body) == self.target)
                {
                    ui.label(&selected.label);
                }
                let button = if self.picking_receiver {
                    "Cancel picking"
                } else {
                    "Pick in the model"
                };
                if ui.button(crate::localization::text(button)).clicked() {
                    self.picking_receiver = !self.picking_receiver;
                }
                if self.picking_receiver {
                    ui.small(crate::localization::text(
                        "Click the receiving Part in the model.",
                    ));
                }
            }
        });
        if previous_mode != self.mode {
            self.cancel_receiver_pick();
        }
        if previous_mode != self.mode && (self.family.is_unified() || self.family.is_rounded()) {
            self.fit = Self::fit_for(self.family, self.mode);
        }
        if previous_mode != self.mode
            && self.family == ThreadFamily::IsoMetric
            && self.fit != ThreadFit::NominalBasic
        {
            self.fit = if self.mode == ThreadMode::CutInternal {
                ThreadFit::Metric6HInternal
            } else {
                ThreadFit::Metric6gExternal
            };
        }
        if previous_mode != self.mode
            && self.family == ThreadFamily::Bspt
            && let Some(mut pipe) = self.pipe
        {
            pipe.form = if self.mode == ThreadMode::CutInternal {
                model::PipeThreadForm::Rc
            } else {
                model::PipeThreadForm::R
            };
            self.pipe = Some(pipe);
            self.diameter.set_exact_literal(pipe.base_major_mm(), "mm");
            self.fit = ThreadFit::BsptNominal;
        }
        if previous_mode != self.mode
            && self.family == ThreadFamily::Npt
            && let Some(mut npt) = self.npt
        {
            npt.form = if self.mode == ThreadMode::CutInternal {
                model::NptThreadForm::Internal
            } else {
                model::NptThreadForm::External
            };
            self.npt = Some(npt);
            self.diameter.set_exact_literal(npt.base_major_mm(), "mm");
            if self.preset_length_default {
                self.length.set_exact_literal(npt.default_length_mm(), "mm");
            }
            self.fit = ThreadFit::NptHistoricalMidpoint;
        }
        if self.editing
            && let Some(target) = &self.request.target
        {
            ui.small(crate::localization::localized_format!(
                "Receiving Part: {} · original predecessor retained",
                "Aufnahmebauteil: {} · ursprünglicher Vorgänger bleibt erhalten",
                document
                    .get(target.body)
                    .map_or("Missing Part", |e| e.name.as_str())
            ));
        }
        let mut fields = self.linked_fields();
        fields.extend(visual::ORIGIN.into_iter().zip(self.origin.iter()));
        self.link.invalid = diagram::first_invalid(document, fields);
        let schematic = visual::diagram(&self.variant(self.mode), &self.diagram_values(document));
        let values: Vec<(Key, String)> = schematic
            .keys()
            .into_iter()
            .map(|k| (k, self.callout_value(k).unwrap_or_default()))
            .collect();
        let value = |key: Key| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(String::new, |(_, v)| v.clone())
        };
        self.link.diagram(
            ui,
            ("thread", self.request.feature),
            &schematic,
            190.,
            &value,
        );
        changed |= self.recipe_controls(ui, self.mode, "Thread length", true);
        let validation = self.request(document, enabled);
        match &validation {
            Ok(request) => {
                if let Ok(resolved) = request.parameters.resolve(&self.parameters, request.mode) {
                    ui.small(crate::localization::localized_format!(
                        "Pitch {:.4} mm · lead {:.4} mm · {} starts",
                        "Teilung {:.4} mm · Vorschub pro Umdrehung {:.4} mm · Gangzahl {}",
                        resolved.pitch_mm,
                        resolved.lead_mm,
                        resolved.starts
                    ));
                    if let Some(round) = &resolved.round {
                        ui.strong(&round.designation);
                        ui.small(crate::localization::localized_format!("Thread crest R {:.6} mm · root R {:.6} mm · source radial crest clearance {:.6} mm", "Gewindekopf R {:.6} mm · Gewindegrund R {:.6} mm · radiales Spiel am Gewindekopf laut Quelle: {:.6} mm",round.material_crest_radius_mm,round.material_root_radius_mm,round.source_radial_crest_clearance_mm));
                        ui.small(round.scope);
                    }
                    if let Some(buttress) = &resolved.buttress {
                        ui.strong(&buttress.designation);
                        ui.small(crate::localization::localized_format!(
                            "Engagement height {:.6} mm · actual profile depth {:.6} mm",
                            "Tragende Gewindehöhe {:.6} mm · tatsächliche Profiltiefe {:.6} mm",
                            buttress.nominal_engagement_height_mm,
                            buttress.depth_mm
                        ));
                        if let Some(circle) = &buttress.root_circle {
                            ui.small(crate::localization::localized_format!("Tangent external root circle · radius {:.6} mm", "Tangentialer Ausrundungskreis am Außengewindefuß · Radius {:.6} mm",
                                circle.radius_mm
                            ));
                        } else {
                            ui.small(crate::localization::localized_format!("Flat internal cutter · source relief-side axial clearance {:.6} mm · crest phase {:+.6} mm", "Flaches Schneidprofil für Innengewinde · axiales Spiel an der Freiseite laut Quelle: {:.6} mm · axiale Lage des Gewindekopfs: {:+.6} mm",buttress.axial_relief_clearance_mm,buttress.crest_phase_axial_mm));
                        }
                    }
                    if let Some(lead) = &resolved.lead_screw {
                        ui.strong(&lead.designation);
                        ui.small(crate::localization::localized_format!("{}° axial form · source radial crest/root clearance {:.6} mm", "Axialprofil {}° · radiales Spiel an Gewindekopf und -grund laut Quelle: {:.6} mm",
                            lead.preset.included_angle_deg, lead.preset.basic_radial_clearance_mm
                        ));
                        ui.small(crate::localization::localized_format!("Basic pitch diameter {:.6} mm · construction major {:.6} mm · minor {:.6} mm", "Grund-Flanken-Ø {:.6} mm · Konstruktions-Außen-Ø {:.6} mm · Kern-Ø {:.6} mm",lead.nominal_pitch_diameter_mm,lead.nominal_construction_major_diameter_mm,lead.nominal_construction_minor_diameter_mm));
                        if let Some(tpi) = lead.preset.threads_per_inch {
                            ui.small(crate::localization::localized_format!(
                                "{tpi} adjacent threads per inch",
                                "{tpi} Gewindegänge pro Zoll"
                            ));
                        }
                    }
                    if let Some(npt) = &resolved.npt {
                        ui.strong(&npt.designation);
                        ui.small(crate::localization::localized_format!("Pitch diameter at nominal gauge plane {:.6} mm · gauge shift {:.6} turns", "Flanken-Ø an der Nenn-Lehrenebene {:.6} mm · Lehrenversatz {:.6} Umdrehungen",npt.actual_pitch_at_nominal_gauge_mm,npt.gauge_displacement_turns));
                        if let Some(z) = npt.actual_stock_intersection_mm {
                            ui.small(crate::localization::localized_format!("Actual stock intersection {:.6} mm · source basic L5 {:.6} mm", "Tatsächlicher Schnittpunkt mit dem Rohteil: {:.6} mm · Grundmaß L5 laut Quelle: {:.6} mm",
                                z, npt.source_basic_complete_length_mm
                            ));
                        }
                    }
                    if let Some(pipe) = &resolved.pipe {
                        ui.strong(&pipe.designation);
                        ui.small(crate::localization::localized_format!("At nominal gauge plane: major {:.6} mm · pitch {:.6} mm · minor {:.6} mm", "An der Nenn-Lehrenebene: Außen-Ø {:.6} mm · Flanken-Ø {:.6} mm · Kern-Ø {:.6} mm",
                            pipe.actual_gauge_major_mm,
                            pipe.actual_gauge_pitch_mm,
                            pipe.actual_gauge_minor_mm
                        ));
                        ui.small(crate::localization::localized_format!("Allowance shifts nominal gauge position {:.6} turns; this is construction intent, not a measured gage result.", "Die Zugabe verschiebt die Nennposition der Lehre um {:.6} Umdrehungen. Der Wert beschreibt die Konstruktion. Er wurde nicht mit einer Lehre gemessen.", pipe.gauge_displacement_turns));
                    }
                    if let Some(fit) = &resolved.fit {
                        ui.strong(format!("{} · {}", fit.designation, fit.class.label()));
                        if self.family == ThreadFamily::IsoMetric {
                            ui.small(crate::localization::localized_format!(
                                "Nominal {:.6} mm · pitch {:.6} mm",
                                "Nennmaß {:.6} mm · Steigung {:.6} mm",
                                2. * resolved.nominal_major_radius_mm,
                                resolved.pitch_mm
                            ));
                        } else if self.family == ThreadFamily::Bspp {
                            ui.small(crate::localization::localized_format!(
                                "Basic physical major {:.6} mm · {:.0} TPI",
                                "Tatsächlicher Grund-Außen-Ø {:.6} mm · {:.0} TPI",
                                2. * resolved.nominal_major_radius_mm,
                                25.4 / resolved.pitch_mm
                            ));
                        } else {
                            ui.small(crate::localization::localized_format!(
                                "Nominal {:.4} in · {:.0} TPI",
                                "Nennmaß {:.4} in · {:.0} TPI",
                                2. * resolved.nominal_major_radius_mm / 25.4,
                                25.4 / resolved.pitch_mm
                            ));
                        }
                        ui.small(crate::localization::localized_format!(
                            "Resolved major {:.6} mm · pitch {:.6} mm · minor {:.6} mm",
                            "Berechneter Außen-Ø {:.6} mm · Flanken-Ø {:.6} mm · Kern-Ø {:.6} mm",
                            fit.major_diameter_mm,
                            fit.pitch_diameter_mm,
                            fit.minor_diameter_mm
                        ));
                        if let Some(limit) = fit.engagement_limit_mm {
                            ui.small(crate::localization::localized_format!(
                                "Maximum sourced engagement length {limit:.6} mm",
                                "Maximale nutzbare Eingriffslänge laut Quelle: {limit:.6} mm"
                            ));
                        } else {
                            ui.small(crate::localization::text("The source table specifies no engagement-length bound; native construction limits still apply."));
                        }
                        if let Some(engagement) = &resolved.metric_fit_engagement {
                            ui.small(crate::localization::localized_format!("Physical thread {:.4} mm · complete profile {:.4} to {:.4} mm", "Physisches Gewinde {:.4} mm · vollständiges Profil von {:.4} bis {:.4} mm",
                                resolved.length_mm,
                                engagement.full_profile_start_mm,
                                engagement.full_profile_end_mm
                            ));
                            match engagement.basis {
                                model::MetricFitEngagementBasis::NormalGroupAssumed => {
                                    ui.small(crate::localization::text("Normal group assumed; actual mating engagement is unknown."));
                                }
                                model::MetricFitEngagementBasis::IntendedLength => {
                                    ui.small(crate::localization::localized_format!("Intended engagement {:.4} mm; assembled overlap not yet verified.", "Vorgesehener Gewindeeingriff: {:.4} mm. Die Überdeckung im montierten Zustand wurde noch nicht geprüft.", engagement.intended_length_mm.expect("intended receipt")));
                                }
                                model::MetricFitEngagementBasis::LegacyCompleteProfile => {
                                    ui.small(crate::localization::text("Fit group uses the complete physical profile (legacy source)."));
                                }
                            }
                        }
                        if let Some(radius) = resolved.profile.rounding_radius_mm {
                            ui.small(crate::localization::localized_format!("Rounded crest and root · radius {radius:.6} mm · 55° included angle", "Gerundeter Gewindekopf und -grund · Radius {radius:.6} mm · Flankenwinkel 55°"));
                        }
                        if let Some(metric) = &resolved.metric_fit
                            && let Some(radius) = metric.external_root_radius_mm
                        {
                            ui.small(crate::localization::localized_format!("Tangent external root radius {radius:.6} mm · 60° included angle", "Tangentialer Fußradius des Außengewindes {radius:.6} mm · Flankenwinkel 60°"
                            ));
                        }
                        Self::show_limits(ui, &fit.limits);
                        if let Some(reference) = fit.external_minor_reference_mm {
                            ui.small(crate::localization::localized_format!("Published external minor reference {reference:.6} mm; not a fit limit", "Veröffentlichter Referenz-Kern-Ø für das Außengewinde: {reference:.6} mm. Der Wert gibt keine Passungsgrenze an."));
                        }
                    }
                }
            }
            Err(error) if !self.picking_receiver => {
                ui.colored_label(
                    egui::Color32::LIGHT_RED,
                    crate::localization::feedback(error),
                );
            }
            Err(_) => {}
        }
        form::preview_status(ui, self.stamp, preview);
        let action = form::actions(
            ui,
            validation.is_ok() && !self.picking_receiver,
            changed,
            self.stamp,
            preview,
        );
        if let Some(error) = &self.error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error),
            );
        }
        if action == Some(FormAction::Cancel) {
            return Some(ModelEvent::Cancel);
        }
        if changed {
            self.stamp.changed();
            self.error = None;
            if action != Some(FormAction::Preview) {
                return Some(ModelEvent::Changed);
            }
        }
        match action {
            Some(FormAction::Preview) => match self.request(document, enabled) {
                Ok(request) => Some(ModelEvent::Preview {
                    stamp: self.stamp,
                    request: ModelRequest::Thread(Box::new(request)),
                }),
                Err(error) => {
                    self.error = Some(error);
                    None
                }
            },
            Some(FormAction::Apply) if preview.ready(self.stamp) && validation.is_ok() => {
                Some(ModelEvent::Apply)
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod representation_binding_tests {
    use super::*;
    use multicad_core::{
        document::{Entity, EntityData},
        parameters,
    };

    #[test]
    fn painted_engagement_choice_changes_the_canonical_recipe_without_applying() {
        let document = Document::new("Painted engagement").unwrap();
        let before = document.clone();
        let mut panel = ThreadPanel::new(
            ThreadRequest::new(
                "Long metric",
                ThreadParameters {
                    major_diameter: model::length(3.),
                    pitch: model::length(0.5),
                    length: model::length(8.),
                    fit: ThreadFit::Metric6gExternal,
                    metric_fit_engagement: Some(model::MetricFitEngagement::NormalGroupAssumed {}),
                    ..Default::default()
                },
            ),
            parameters::evaluate(&document).unwrap(),
            vec![],
            &Default::default(),
            true,
        )
        .unwrap();
        panel.engagement_length.set_literal(3., "mm");
        let context = egui::Context::default();
        let mut frame = |events| {
            let mut output = context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2400.),
                    )),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    panel.recipe_controls(
                        ui,
                        ThreadMode::NewExternal,
                        "Physical thread length",
                        true,
                    );
                },
            );
            output.textures_delta.clear();
            output
        };
        let output = frame(vec![]);
        let position = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Declare intended engagement" => {
                    Some(t.pos + t.galley.size() / 2.)
                }
                _ => None,
            })
            .expect("visible engagement choice");
        for pressed in [true, false] {
            frame(vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        assert_eq!(
            panel
                .request(&document, true)
                .unwrap()
                .parameters
                .metric_fit_engagement,
            Some(model::MetricFitEngagement::IntendedLength {
                length: model::length(3.)
            })
        );
        assert_eq!(document, before);
    }

    #[test]
    fn engagement_edit_retains_intent_and_can_restore_legacy_validation() {
        let document = Document::new("Engagement form").unwrap();
        for intent in [
            model::MetricFitEngagement::IntendedLength {
                length: model::length(3.),
            },
            model::MetricFitEngagement::NormalGroupAssumed {},
        ] {
            let source = ThreadParameters {
                major_diameter: model::length(3.),
                pitch: model::length(0.5),
                length: model::length(8.),
                fit: ThreadFit::Metric6gExternal,
                metric_fit_engagement: Some(intent.clone()),
                ..Default::default()
            };
            let mut panel = ThreadPanel::new(
                ThreadRequest::new("Long screw", source),
                parameters::evaluate(&document).unwrap(),
                vec![],
                &Default::default(),
                true,
            )
            .unwrap();
            panel.length.set_literal(9., "mm");
            let edited = panel.request(&document, true).unwrap();
            assert_eq!(edited.parameters.metric_fit_engagement, Some(intent));
            panel.engagement_basis = model::MetricFitEngagementBasis::LegacyCompleteProfile;
            assert!(panel.request(&document, true).is_err());
            panel.length.set_literal(4., "mm");
            assert_eq!(
                panel
                    .request(&document, true)
                    .unwrap()
                    .parameters
                    .metric_fit_engagement,
                None
            );
        }
    }

    #[test]
    fn bound_representation_is_retained_and_fixed_action_adopts_effective_mode() {
        let mut document = Document::new("Thread choice form").unwrap();
        let parameter = Entity::new(
            "thread_mode",
            EntityData::Parameter {
                expression: "0".into(),
                unit: "count".into(),
                exposed: true,
                inputs: vec![],
            },
        );
        let binding = parameter.id;
        document.insert(parameter).unwrap();
        let before = document.clone();
        let recipe = ThreadParameters {
            representation: ThreadRepresentation::Modeled,
            representation_parameter: Some(binding),
            ..Default::default()
        };
        let request = ThreadRequest::new("Bound thread", recipe.clone());
        let feature = request.feature;
        let mut panel = ThreadPanel::new(
            request,
            parameters::evaluate(&document).unwrap(),
            vec![],
            &Default::default(),
            true,
        )
        .unwrap();
        panel.length.set_literal(8., "mm");
        let edited = panel.request(&document, true).unwrap();
        assert_eq!(edited.feature, feature);
        assert_eq!(edited.parameters.representation_parameter, Some(binding));
        assert_eq!(edited.parameters.representation, recipe.representation);
        assert_eq!(
            edited
                .parameters
                .resolved_representation(&panel.parameters)
                .unwrap(),
            ThreadRepresentation::CosmeticEnvelope
        );
        let context = egui::Context::default();
        fn frame(
            context: &egui::Context,
            panel: &mut ThreadPanel,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            context.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 500.),
                    )),
                    events,
                    focused: true,
                    ..Default::default()
                },
                |ui| {
                    panel.representation_controls(ui);
                },
            )
        }
        let output = frame(&context, &mut panel, vec![]);
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.text().to_owned()),
                _ => None,
            })
            .collect();
        assert!(
            texts
                .iter()
                .any(|t| t.contains("Thread representation follows a parameter"))
        );
        assert!(texts.iter().any(|t| t
            == &format!(
                "Effective representation: {}",
                ThreadRepresentation::CosmeticEnvelope.label()
            )));
        assert!(
            !texts
                .iter()
                .any(|t| t == ThreadRepresentation::Modeled.label())
        );
        assert!(
            !texts
                .iter()
                .any(|t| t == ThreadRepresentation::CosmeticEnvelope.label())
        );
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "Use fixed thread representation" =>
                {
                    Some(text.pos + text.galley.size() / 2.)
                }
                _ => None,
            })
            .expect("explicit unbinding action");
        output.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(
                &context,
                &mut panel,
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
        let fixed = panel.request(&document, true).unwrap();
        assert_eq!(fixed.feature, feature);
        assert_eq!(fixed.parameters.representation_parameter, None);
        assert_eq!(
            fixed.parameters.representation,
            ThreadRepresentation::CosmeticEnvelope
        );
        assert_eq!(fixed.parameters.length, model::length(8.));
        assert_eq!(document, before);
    }
}

//! Linked slab, pedestal and stair Inspector sections (CAD-395): each shows
//! its schematic first, whose callouts focus the same staged fields listed
//! below it; secondary inputs sit in named sections that validation opens.
use super::{ArchitectureKind, ArchitecturePanel, RoomBoundary, StairBaseMode, rooms, visual};
use crate::{
    egui,
    modeling::diagram::{self, Choice, Key},
};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    model, parameters,
};

impl ArchitecturePanel {
    /// The slab, pedestal or stair fields linked to callouts, in display order.
    pub(super) fn linked_fields(&self) -> Vec<(Key, &super::DimensionField)> {
        match self.kind {
            ArchitectureKind::Pedestal if self.pedestal.rectangular() => vec![
                (visual::PEDESTAL_WIDTH, &self.pedestal.width),
                (visual::PEDESTAL_DEPTH, &self.pedestal.depth),
                (visual::PEDESTAL_HEIGHT, &self.thickness),
            ],
            ArchitectureKind::Pedestal => vec![(visual::PEDESTAL_HEIGHT, &self.thickness)],
            ArchitectureKind::Slab if self.override_thickness => {
                vec![(visual::SLAB_THICKNESS, &self.thickness)]
            }
            ArchitectureKind::Stair => vec![
                (visual::STAIR_WIDTH, &self.width),
                (visual::STAIR_GOING, &self.going),
            ],
            _ => vec![],
        }
    }
    fn level_slab_mm(&self, document: &Document) -> Option<f64> {
        let parameters = parameters::evaluate(document).ok()?;
        model::resolve_level(document, &parameters, self.level?)
            .ok()
            .map(|l| l.slab_mm)
    }
    pub(super) fn slab_values(&self, document: &Document) -> visual::SlabValues {
        let evaluated = parameters::evaluate(document).ok();
        let pedestal = self.kind == ArchitectureKind::Pedestal;
        let rectangle = pedestal && self.pedestal.rectangular();
        visual::SlabValues {
            outline: if rectangle {
                evaluated
                    .as_ref()
                    .and_then(|parameters| self.pedestal.rectangle_points(document, parameters))
                    .map(Vec::from)
            } else if pedestal && !self.pedestal.draws_outline() {
                None
            } else {
                self.outline.positions(document).ok()
            },
            pedestal,
            rectangle,
            sketch_selected: pedestal && self.pedestal.linked_sketch_selected(),
            override_thickness: self.override_thickness,
            thickness: evaluated
                .as_ref()
                .and_then(|p| diagram::value_of(&self.thickness, document, p)),
            level_thickness: self.level_slab_mm(document),
        }
    }
    pub(super) fn stair_values(&self, document: &Document) -> visual::StairValues {
        let evaluated = parameters::evaluate(document).ok();
        let value = |f| {
            evaluated
                .as_ref()
                .and_then(|p| diagram::value_of(f, document, p))
        };
        let resolved = self
            .stair(document)
            .ok()
            .and_then(|stair| model::resolve_stair(document, evaluated.as_ref()?, &stair).ok());
        visual::StairValues {
            width: value(&self.width),
            going: value(&self.going),
            risers: self.risers,
            riser: resolved.as_ref().map(|r| r.check.riser_mm),
            lift_plan: resolved.and_then(|r| r.lift_plan),
        }
    }
    /// The staged text a callout shows.
    pub(super) fn callout_value(&self, document: &Document, key: Key) -> String {
        if let Some((_, field)) = self.linked_fields().into_iter().find(|(k, _)| *k == key) {
            return diagram::field_value(field);
        }
        match key {
            visual::SLAB_OVERRIDE => self
                .level_slab_mm(document)
                .map_or("from level".into(), |mm| format!("{mm} mm")),
            visual::STAIR_RISERS => self.risers.to_string(),
            visual::STAIR_DIRECTION => format!("{}°", self.direction_deg),
            visual::STAIR_START => format!("{}, {} mm", self.start[0], self.start[1]),
            _ => String::new(),
        }
    }
    pub(super) fn paint_diagram(&mut self, ui: &mut egui::Ui, document: &Document) {
        let mut link = std::mem::take(&mut self.link);
        link.invalid = diagram::first_invalid(document, self.linked_fields());
        let schematic = if self.kind == ArchitectureKind::Stair {
            visual::stair(self.form, &self.stair_values(document))
        } else {
            visual::slab(&self.slab_values(document))
        };
        let values: Vec<(Key, String)> = schematic
            .keys()
            .into_iter()
            .map(|k| (k, self.callout_value(document, k)))
            .collect();
        let value = |key: Key| {
            values
                .iter()
                .find(|(k, _)| *k == key)
                .map_or_else(String::new, |(_, v)| v.clone())
        };
        link.diagram(
            ui,
            ("architecture", self.kind.label(), self.feature),
            &schematic,
            240.,
            &value,
        );
        ui.small(crate::localization::text(
            "Schematic of this draft · click a dimension to edit it",
        ));
        self.link = link;
    }
    pub(super) fn show_slab(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        levels: &[(EntityId, String)],
    ) -> bool {
        let mut changed = false;
        self.paint_diagram(ui, document);
        ui.label(crate::localization::text("Level"));
        changed |= Self::level_combo(ui, "slab-level", levels, &mut self.level, None);
        changed |= self.show_room_outline(ui, document);
        let plane = format!("the level floor (z = {} mm)", self.plane_z(document));
        changed |= self.outline.show(ui, document, &plane);
        let mut link = std::mem::take(&mut self.link);
        let title = if self.override_thickness {
            format!("Thickness · {}", diagram::field_value(&self.thickness))
        } else {
            format!(
                "Thickness · level {}",
                self.callout_value(document, visual::SLAB_OVERRIDE)
            )
        };
        let reveal = link.reveals(&[visual::SLAB_OVERRIDE, visual::SLAB_THICKNESS]);
        diagram::section(ui, "slab-thickness-section", &title, reveal, |ui| {
            let response = ui.checkbox(
                &mut self.override_thickness,
                "Override the level's slab thickness",
            );
            link.track(visual::SLAB_OVERRIDE, &response);
            changed |= response.changed();
            if self.override_thickness {
                changed |= link.field(
                    ui,
                    visual::SLAB_THICKNESS,
                    &mut self.thickness,
                    "slab-thickness",
                    "Thickness",
                    "Below the floor",
                );
            }
        });
        self.link = link;
        changed
    }
    pub(super) fn show_room_outline(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        let rooms = rooms(document);
        let room = rooms
            .iter()
            .find(|(id, _)| Some(*id) == self.room)
            .map_or("none".to_owned(), |(_, n)| n.clone());
        diagram::section(
            ui,
            "slab-room-section",
            &format!("Room boundary · {room}"),
            false,
            |ui| {
                Self::level_combo(
                    ui,
                    "slab-room",
                    &rooms,
                    &mut self.room,
                    Some("None (draw or enter the outline)"),
                );
                if self.room.is_some() {
                    ui.horizontal_wrapped(|ui| {
                        for b in RoomBoundary::ALL {
                            ui.radio_value(
                                &mut self.room_boundary,
                                b,
                                crate::localization::text(b.label()),
                            );
                        }
                    });
                    ui.small(crate::localization::localized_format!("Only {room}'s boundary (green dashes in the viewport) is used; other rooms are not included. The outline is copied, so later wall edits do not move it.", "Der Umriss von {room} wird übernommen (grün gestrichelt im 3D-Fenster). Andere Räume bleiben unberücksichtigt. Spätere Wandänderungen verschieben den kopierten Umriss nicht."
                    ));
                    if ui
                        .button(crate::localization::text("Use room boundary"))
                        .clicked()
                    {
                        match self.use_room(document) {
                            Ok(()) => changed = true,
                            Err(e) => self.error = Some(e),
                        }
                    }
                }
            },
        );
        changed
    }
    fn show_stair_form(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        use crate::localization::text;
        use model::{StairForm, Turn};

        ui.label(text("Form"));
        let was_linked = self.around_lift();
        let around = if was_linked {
            self.form
        } else {
            StairForm::AroundLift {
                turn: Turn::Left,
                lift: EntityId::nil(),
            }
        };
        let choices: Vec<_> = visual::FORMS
            .into_iter()
            .chain([around])
            .map(|form| Choice {
                value: form,
                label: text(visual::form_label(form)),
                hint: text(if form == around {
                    "The flights follow the sides of the lift. The landing runs behind it."
                } else {
                    "Plan of the flights and landing; risers split evenly between flights"
                }),
                art: visual::form_art(form),
            })
            .collect();
        let mut changed = diagram::choice_grid(ui, "stair-form", &mut self.form, &choices, true);
        if was_linked != self.around_lift() {
            self.stair_placing = !self.around_lift() && self.feature.is_none();
            self.stair_start_pick = None;
            self.stair_corner_picked = false;
            self.stair_enter = None;
            self.stair_walls = None;
        }
        if let StairForm::AroundLift { lift, turn } = &mut self.form {
            let lifts = multicad_core::equipment::lifts(document);
            let Some((first, _)) = lifts.first() else {
                return changed;
            };
            // Only choose a default when switching forms. A missing link in
            // an edited stair must be repaired explicitly.
            if !was_linked {
                *lift = *first;
            }
            let caption = ui.label(text("Lift"));
            let selected = lifts.iter().find(|(id, _)| id == lift).map_or_else(
                || text("Choose an existing lift."),
                |(_, name)| name.as_str(),
            );
            crate::controls::inspector_combo(ui, "stair-lift")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for (id, name) in &lifts {
                        changed |= ui.selectable_value(lift, *id, name).changed();
                    }
                })
                .response
                .labelled_by(caption.id);
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .selectable_value(turn, Turn::Left, text("Turn left"))
                    .changed();
                changed |= ui
                    .selectable_value(turn, Turn::Right, text("Turn right"))
                    .changed();
            });
            ui.small(text(
                "The flights follow the sides of the lift. The landing runs behind it.",
            ));
        }
        changed
    }

    pub(super) fn show_stair(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        levels: &[(EntityId, String)],
    ) -> bool {
        if self.stair_base_draft() {
            ui.label(crate::localization::text(
                "Preview and Apply Ground floor to continue placing the stair.",
            ));
            if ui
                .button(crate::localization::text("Back to stair"))
                .clicked()
            {
                self.stair_base_mode = StairBaseMode::Select;
                self.level = levels.first().map(|(level, _)| *level);
                return true;
            }
            return self.show_level_dimensions(ui, true);
        }
        ui.label(crate::localization::text("From level"));
        if levels.is_empty() {
            ui.label(crate::localization::text("This model has no named levels."));
            if ui
                .button(crate::localization::text("Create Ground floor"))
                .clicked()
            {
                self.stair_base_mode = StairBaseMode::Create;
                return true;
            }
            return false;
        }

        let mut changed = false;
        let base_changed = Self::level_combo(ui, "stair-level", levels, &mut self.level, None);
        if base_changed {
            self.stair_start_pick = None;
            self.stair_corner_picked = false;
            self.stair_enter = None;
            changed = true;
        }
        let evaluated = parameters::evaluate(document).ok();
        let upper_levels = evaluated.as_ref().and_then(|parameters| {
            let base = model::resolve_level(document, parameters, self.level?).ok()?;
            let mut floors: Vec<_> = levels
                .iter()
                .filter_map(|(id, name)| {
                    let upper = model::resolve_level(document, parameters, *id).ok()?;
                    (upper.elevation_mm - base.elevation_mm > 1.)
                        .then(|| (upper.elevation_mm, (*id, name.clone())))
                })
                .collect();
            floors.sort_by(|(a, (id_a, _)), (b, (id_b, _))| a.total_cmp(b).then(id_a.cmp(id_b)));
            Some(
                floors
                    .into_iter()
                    .map(|(_, floor)| floor)
                    .collect::<Vec<_>>(),
            )
        });
        let upper_levels = upper_levels.as_deref().unwrap_or(levels);
        let pedestals = evaluated
            .as_ref()
            .and_then(|parameters| {
                let base = model::resolve_level(document, parameters, self.level?).ok()?;
                Some(pedestal_destinations(
                    document,
                    parameters,
                    base.elevation_mm,
                ))
            })
            .unwrap_or_default();
        if base_changed {
            self.to_level = self
                .to_level
                .filter(|id| upper_levels.iter().any(|(upper, _)| upper == id));
            self.to_pedestal = self
                .to_pedestal
                .filter(|id| pedestals.iter().any(|(pedestal, _)| pedestal == id));
        }
        let next = if self.automatic_stairwell {
            evaluated.as_ref().and_then(|parameters| {
                model::nearest_stair_destination(document, parameters, self.level?)
                    .ok()
                    .flatten()
            })
        } else {
            None
        };
        let automatic_name = next.and_then(|id| document.get(id)).map(|level| {
            crate::localization::localized_format!(
                "Next floor: {}",
                "Nächstes Geschoss: {}",
                level.name,
            )
        });
        let automatic_label = automatic_name.as_deref().unwrap_or_else(|| {
            crate::localization::text(if self.automatic_stairwell {
                "Create next floor"
            } else {
                "Floor-to-floor height of the base level"
            })
        });
        if self.to_pedestal.is_none() {
            ui.label(crate::localization::text("To level"));
            changed |= Self::level_combo(
                ui,
                "stair-to-level",
                upper_levels,
                &mut self.to_level,
                Some(automatic_label),
            );
        }
        if self.to_pedestal.is_some() || !pedestals.is_empty() {
            let caption = ui.label(crate::localization::text("To pedestal"));
            let (response, edited) = Self::choice_combo(
                ui,
                "stair-to-pedestal",
                &pedestals,
                &mut self.to_pedestal,
                Some(crate::localization::text("No pedestal")),
            );
            response.labelled_by(caption.id);
            changed |= edited;
        }
        changed |= self.show_stair_form(ui, document);
        if let model::StairForm::AroundLift { lift, .. } = self.form
            && document.get(lift).is_none()
        {
            return changed;
        }
        let stair = self.stair(document).ok();
        if let Some(parameters) = &evaluated {
            let source = stair.as_ref().and_then(|stair| {
                model::stair_creates_destination(
                    document,
                    parameters,
                    stair,
                    self.feature.is_some(),
                )
                .is_ok_and(|creates| creates)
                .then_some(stair.level)
            });
            changed |= self.show_copy_exterior_offer(ui, document, parameters, source);
        }
        let resolved = stair
            .and_then(|stair| model::resolve_stair(document, evaluated.as_ref()?, &stair).ok());
        if let Some(resolved) = &resolved {
            ui.small(crate::localization::localized_format!(
                "Rise {:.0} mm",
                "Höhendifferenz {:.0} mm",
                resolved.check.rise_mm
            ));
        }
        if self.to_pedestal.is_some() {
            ui.small(crate::localization::text(
                "Preview checks the opening where the stair enters the pedestal.",
            ));
        } else if self.automatic_stairwell {
            let destination = self.to_level.or(next);
            let has_slab = destination.is_some_and(|destination| {
                model::slabs(document).any(|feature| {
                    matches!(
                        feature.data,
                        EntityData::Feature {
                            suppressed: false,
                            ..
                        }
                    ) && model::read_slab(document, feature.id).is_ok_and(|slab| {
                        slab.level == destination && slab.kind == model::SlabKind::Slab
                    })
                })
            });
            ui.small(crate::localization::text(if has_slab {
                "Preview checks the opening in the destination slab."
            } else if destination.is_some() {
                "The opening cuts a slab when one is added at the destination."
            } else {
                "Apply creates the destination level and saves the opening for a future slab."
            }));
        }
        if !self.around_lift() {
            if ui
                .selectable_label(
                    self.stair_placing,
                    crate::localization::text("Place in view"),
                )
                .clicked()
            {
                self.stair_placing = !self.stair_placing;
                self.stair_start_pick = None;
                self.stair_corner_picked = false;
                self.stair_enter = None;
                changed = true;
            }
            ui.strong(crate::localization::text(self.stair_step()));
            if self.stair_placing {
                ui.small(crate::localization::text(if self.stair_start_pick.is_some() {
                "Enter applies the direction shown. Hold Shift for free placement and direction."
            } else {
                "Hold Shift for free placement and direction"
            }));
            }
        }
        self.paint_diagram(ui, document);
        let mut link = std::mem::take(&mut self.link);
        changed |= link.field(
            ui,
            visual::STAIR_WIDTH,
            &mut self.width,
            "stair-width",
            "Width",
            "Clear stair width",
        );
        let response =
            crate::numeric_field::NumericField::new(crate::localization::text("Risers"), "count")
                .id(ui.make_persistent_id("stair-risers"))
                .value(ui, &mut self.risers, 2..=64)
                .input;
        link.track(visual::STAIR_RISERS, &response);
        changed |= response.changed();
        changed |= link.field(
            ui,
            visual::STAIR_GOING,
            &mut self.going,
            "stair-going",
            "Going",
            "Horizontal depth of one tread",
        );
        changed |= ui
            .checkbox(
                &mut self.stair_slab,
                crate::localization::text("Sloped stair slab"),
            )
            .changed();
        if self.stair_slab {
            changed |= self.stair_thickness.show(
                ui,
                crate::localization::text("Stair slab thickness"),
                crate::localization::text("Vertical thickness below the tread roots"),
            );
        }
        if !self.around_lift() {
            let title = format!(
                "Position · {}, {} mm · {}°",
                self.start[0], self.start[1], self.direction_deg
            );
            let reveal = link.reveals(&visual::STAIR_POSITION);
            diagram::section(ui, "stair-position-section", &title, reveal, |ui| {
                for (axis, (label, v)) in ["First riser start X", "First riser start Y"]
                    .into_iter()
                    .zip(self.start.iter_mut())
                    .enumerate()
                {
                    let response = crate::numeric_field::NumericField::new(label, "mm")
                        .id(ui.make_persistent_id(("stair-start", axis)))
                        .value(ui, v, f64::NEG_INFINITY..=f64::INFINITY)
                        .input;
                    if axis == 0 {
                        link.track(visual::STAIR_START, &response);
                    }
                    changed |= response.changed();
                }
                let response = crate::numeric_field::NumericField::new(
                    crate::localization::text("Direction"),
                    "deg",
                )
                .id(ui.make_persistent_id("stair-direction"))
                .value(ui, &mut self.direction_deg, -360.0..=360.0)
                .input;
                link.track(visual::STAIR_DIRECTION, &response);
                changed |= response.changed();
                ui.checkbox(
                    &mut self.stair_snap,
                    crate::localization::text("Snap placement to 10 mm"),
                );
            });
        }
        self.link = link;
        if let Some(resolved) = resolved {
            let c = resolved.check;
            ui.small(crate::localization::localized_format!(
                "Riser {:.1} mm · going {:.0} mm · 2R+G {:.0} mm · run {:.0} mm",
                "Steigungshöhe {:.1} mm · Auftritt {:.0} mm · 2R+G {:.0} mm · Lauflänge {:.0} mm",
                c.riser_mm,
                c.going_mm,
                c.step_measure_mm,
                c.run_mm
            ));
            for note in &c.notes {
                ui.small(note);
            }
            ui.small(crate::localization::text(
                "Geometric measures only; not a building-code or accessibility approval.",
            ));
        }
        changed
    }
}

fn pedestal_destinations(
    document: &Document,
    parameters: &parameters::EvaluatedParameters,
    base_z: f64,
) -> Vec<(EntityId, String)> {
    let mut pedestals = model::slabs(document)
        .filter_map(|feature| {
            if !matches!(
                feature.data,
                EntityData::Feature {
                    suppressed: false,
                    ..
                }
            ) {
                return None;
            }
            let slab = model::read_slab(document, feature.id).ok()?;
            let top_z = model::resolve_pedestal_top(document, parameters, &slab).ok()?;
            let body = document.get(slab.output.body).unwrap_or(feature);
            (top_z - base_z > 1.).then(|| (feature.id, body.name.clone()))
        })
        .collect::<Vec<_>>();
    pedestals.sort_by(|(a_id, a), (b_id, b)| a.cmp(b).then(a_id.cmp(b_id)));
    pedestals
}

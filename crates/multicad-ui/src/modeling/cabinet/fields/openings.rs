//! A fixed shelf identifies a row. The first column identifies a span.
//! Only actual edits to the layout or fittings should restart Preview.
use super::*;
use crate::{
    localization::{localized_format, text},
    numeric_field::NumericField,
};
use model::{CabinetCompartment, CabinetHinge, CabinetLip, MAX_CABINET_COLUMNS};

impl CabinetFields {
    pub(in crate::modeling::cabinet) fn select_opening(&mut self, key: u32) {
        self.selected_bay = Some(key);
        self.reveal_opening = true;
    }

    pub(in crate::modeling::cabinet) fn show_compartments(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
    ) -> bool {
        let minimum = self
            .compartments
            .iter()
            .filter(|r| !r.pins)
            .map(|r| r.column + r.span)
            .max()
            .unwrap_or(1);
        let mut changed = false;
        ui.label(text("Columns"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let width = ((ui.available_width() + 2.) / f32::from(MAX_CABINET_COLUMNS) - 2.)
                .floor()
                .max(20.);
            for n in 1..=MAX_CABINET_COLUMNS {
                let button = egui::Button::selectable(self.columns == n, n.to_string())
                    .min_size(egui::vec2(width, 24.));
                if ui
                    .add_enabled(n >= minimum, button)
                    .on_disabled_hover_text(text(
                        "Separate or clear the opening in the last column first.",
                    ))
                    .clicked()
                    && n != self.columns
                {
                    self.columns = n;
                    for row in self.compartments.iter_mut().filter(|r| r.pins) {
                        row.span = n;
                    }
                    self.reveal_opening = true;
                    changed = true;
                }
            }
        });
        ui.small(text(
            "Click an opening in Front to add doors, drawers or a clothes rail.",
        ));
        let reveal = std::mem::take(&mut self.reveal_opening);
        let panel = egui::CollapsingHeader::new(text("Compartments"))
            .open(reveal.then_some(true))
            .show(ui, |ui| {
                let mut row = self.pick_opening(ui, doc);
                let before = row;
                ui.push_id(("opening", row.key()), |ui| {
                    self.span_controls(ui, &mut row);
                    door_controls(ui, &mut row);
                    contents(ui, &mut row, self.columns);
                    if row.enabled() && ui.button(text("Clear opening")).clicked() {
                        row = CabinetCompartment {
                            bay: row.bay,
                            column: row.column,
                            ..Default::default()
                        };
                    }
                });
                if before != row {
                    self.compartments.retain(|r| r.key() != row.key());
                    if row.enabled() {
                        self.compartments.push(row);
                    }
                    self.compartments.sort_by_key(|r| (r.bay, r.column));
                    changed = true;
                }
                row.key()
            });
        if reveal {
            panel.header_response.scroll_to_me(Some(egui::Align::Min));
        }
        // The first animation frame can still have zero body height.
        if !reveal || panel.body_returned.is_some() {
            self.selected_bay = panel.body_returned;
        }
        changed
    }

    fn row(&self, bay: u32, column: u8) -> CabinetCompartment {
        self.compartments
            .iter()
            .find(|r| r.bay == bay && (r.column..r.column + r.span).contains(&column))
            .copied()
            .unwrap_or(CabinetCompartment {
                bay,
                column,
                ..Default::default()
            })
    }

    fn pick_opening(&self, ui: &mut egui::Ui, doc: &Document) -> CabinetCompartment {
        let p = parameters::evaluate(doc).ok();
        let mut keys: Vec<_> = self
            .shelves
            .iter()
            .filter(|s| !s.adjustable)
            .map(|s| {
                (
                    s.key + 1,
                    p.as_ref()
                        .and_then(|p| value(&s.underside, doc, p).ok())
                        .unwrap_or_default(),
                )
            })
            .collect();
        keys.sort_by(|a, b| b.1.total_cmp(&a.1));
        keys.push((0, 0.));
        let current = self.selected_bay.unwrap_or(0);
        let mut selected = self.row(0, 0);
        let mut picked = None;
        for (bay, _) in keys {
            let label = if bay == 0 {
                text("Base opening").to_owned()
            } else {
                localized_format!("Above shelf {bay}", "Über Boden {bay}")
            };
            if self.columns > 1 {
                ui.small(&label);
            }
            ui.push_id(bay, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let step = (ui.available_width() + 2.) / f32::from(self.columns);
                    let mut column = 0;
                    while column < self.columns {
                        let row = self.row(bay, column);
                        let active = current == row.key();
                        if active {
                            selected = row;
                        }
                        let end = column + row.span;
                        let name = match (self.columns, row.span) {
                            (1, _) => label.clone(),
                            (_, 1) => end.to_string(),
                            _ => format!("{}–{end}", column + 1),
                        };
                        let button = egui::Button::selectable(active, name)
                            .truncate()
                            .min_size(egui::vec2((step * f32::from(row.span) - 2.).floor(), 24.));
                        if ui.add(button).clicked() {
                            picked = Some(row);
                        }
                        column = end;
                    }
                });
            });
        }
        picked.unwrap_or(selected)
    }

    fn span_controls(&self, ui: &mut egui::Ui, row: &mut CabinetCompartment) {
        if self.columns == 1 {
            return;
        }
        let end = row.column + row.span;
        let free = end < self.columns && !self.row(row.bay, end).enabled();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(free, egui::Button::new(text("Join next")))
                .on_disabled_hover_text(if end < self.columns {
                    text("Clear the next opening before joining.")
                } else {
                    text("This opening reaches the last column.")
                })
                .clicked()
            {
                row.span += 1;
            }
            if ui
                .add_enabled(
                    row.span > 1 && !row.pins,
                    egui::Button::new(text("Separate last")),
                )
                .on_disabled_hover_text(if row.pins {
                    text("Turn off pin rows before separating a full-width opening.")
                } else {
                    text("This opening spans one column.")
                })
                .clicked()
            {
                row.span -= 1;
                if row.span == 1 {
                    row.keep_dividers = false;
                }
            }
        });
        if row.span > 1 {
            let can_keep = row.drawers == 0 && row.rail_drop_mm == 0 && !row.pins;
            ui.add_enabled(
                can_keep,
                egui::Checkbox::new(&mut row.keep_dividers, text("Keep dividers behind doors")),
            )
            .on_disabled_hover_text(text("A wide drawer or rail needs an open span."));
        }
        if row.span < self.columns || row.keep_dividers {
            ui.small(text(
                "Join all columns without dividers for adjustable shelves or pin rows.",
            ));
        }
    }
}

fn door_controls(ui: &mut egui::Ui, row: &mut CabinetCompartment) {
    ui.label(text("Doors"));
    ui.horizontal_wrapped(|ui| {
        for (n, title) in [(0, "None"), (1, "Single"), (2, "Double")] {
            if ui
                .selectable_value(&mut row.doors, n, text(title))
                .changed()
            {
                if n != 2 {
                    row.lip = CabinetLip::None;
                    row.left_percent = 50.;
                }
                if n != 1 {
                    row.right_hinge = false;
                }
                if n == 0 {
                    row.hinge = CabinetHinge::Swing;
                }
            }
        }
    });
    if row.doors == 0 {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(text("Hinge"));
        ui.selectable_value(&mut row.hinge, CabinetHinge::Swing, text("Swing-out"));
        ui.selectable_value(&mut row.hinge, CabinetHinge::Piano, text("Piano"));
        ui.selectable_value(&mut row.hinge, CabinetHinge::Barrel, text("Barrel"));
    });
    if row.doors == 1 {
        ui.checkbox(&mut row.right_hinge, text("Hinges on right"));
        return;
    }
    NumericField::new(text("Left door width"), "%")
        .help(text("The right door takes the remaining width."))
        .value(ui, &mut row.left_percent, 1.0..=99.);
    ui.horizontal_wrapped(|ui| {
        for (label, percent) in [("1:2", 100. / 3.), ("1:1", 50.), ("2:1", 200. / 3.)] {
            ui.selectable_value(&mut row.left_percent, percent, label);
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(text("Meeting lip"));
        for (side, title) in [
            (CabinetLip::None, "None"),
            (CabinetLip::Left, "Left"),
            (CabinetLip::Right, "Right"),
        ] {
            ui.selectable_value(&mut row.lip, side, text(title));
        }
    });
}

fn contents(ui: &mut egui::Ui, row: &mut CabinetCompartment, columns: u8) {
    ui.add_enabled_ui(!row.keep_dividers, |ui| {
        NumericField::new(text("Drawers"), "count").value(ui, &mut row.drawers, 0..=12);
        let mut rail = row.rail_drop_mm > 0;
        if ui.checkbox(&mut rail, text("Clothes rail")).changed() {
            row.rail_drop_mm = if rail { 80 } else { 0 };
        }
        if rail {
            NumericField::new(text("Rail below opening top"), "mm").value(
                ui,
                &mut row.rail_drop_mm,
                1..=u16::MAX,
            );
        }
        if row.drawers > 0 && rail {
            ui.small(text("Drawers sit below the hanging space."));
        }
        ui.add_enabled(
            row.span == columns || row.pins,
            egui::Checkbox::new(&mut row.pins, text("System 32 hole rows")),
        );
    });
}

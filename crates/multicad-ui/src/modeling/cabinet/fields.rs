//! Explicit Cabinet controls. Each row keeps its canonical shelf slot while
//! the shared typed definition drives Preview, Apply and the viewport guide.
use super::*;
use crate::modeling::{
    diagram::{DiagramLink, Key},
    joinery_fields::DowelFields,
    joint::TenonFields,
};
use multicad_core::{
    model::{CabinetJoinery, CabinetOptions, CabinetPins, CabinetShelf, ShelfSupport},
    parameters::{self, EvaluatedParameters},
};

#[derive(Clone, Debug)]
struct ShelfFields {
    key: u32,
    underside: DimensionField,
    rear_setback: Option<DimensionField>,
    depth: DimensionField,
    stock: Option<EntityId>,
    adjustable: bool,
    level: u32,
}
impl ShelfFields {
    fn show_depth(
        &mut self,
        ui: &mut egui::Ui,
        link: &mut DiagramLink,
        d: &Document,
        parameters: Option<&EvaluatedParameters>,
        available_depth: Option<f64>,
        front_min: Option<f64>,
    ) -> bool {
        // Preserve the actual rear gap on the first depth edit of an older row.
        let mm = |f: &DimensionField| value(f, d, parameters?).ok();
        let legacy_gap = available_depth
            .zip(mm(&self.depth))
            .map(|(a, b)| (a - b).max(0.));
        let mut initial = field(legacy_gap.unwrap_or_default(), "mm");
        let depth_changed = link.field(
            ui,
            super::visual::shelf_keys(self.key).1,
            &mut self.depth,
            "depth",
            "Shelf depth",
            "Shortening the shelf moves the front edge back. The rear stays in place.",
        );
        let gap = self.rear_setback.as_mut().unwrap_or(&mut initial);
        let gap_changed = gap.show(
            ui,
            crate::localization::text("Rear setback"),
            crate::localization::text(
                "Gap to the inside back. Increasing it moves the shelf forward.",
            ),
        );
        if let (Some(a), Some(min), Some(depth), Some(rear)) =
            (available_depth, front_min, mm(&self.depth), mm(gap))
        {
            let front = a + min - depth - rear;
            if rear < 0. || front < min - 1e-6 || depth <= 0. {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    format!("Depth and rear setback must fit within {a:.2} mm."),
                );
            } else {
                ui.small(format!("Front gap {front:.2} mm · rear gap {rear:.2} mm"));
            }
        }
        if depth_changed || gap_changed {
            self.rear_setback.get_or_insert(initial);
            return true;
        }

        false
    }
}

#[derive(Clone, Debug)]
struct PinFields {
    diameter: DimensionField,
    depth: DimensionField,
    start: DimensionField,
    end: DimensionField,
    front: DimensionField,
    rear: DimensionField,
}
impl PinFields {
    fn of(p: &CabinetPins) -> Result<Self, String> {
        Ok(Self {
            diameter: of(&p.diameter, "mm")?,
            depth: of(&p.depth, "mm")?,
            start: of(&p.start, "mm")?,
            end: of(&p.end_clearance, "mm")?,
            front: of(&p.front_inset, "mm")?,
            rear: of(&p.rear_inset, "mm")?,
        })
    }
    fn spec(&self, d: &Document) -> Result<CabinetPins, String> {
        Ok(CabinetPins {
            diameter: self.diameter.resolve(d)?,
            depth: self.depth.resolve(d)?,
            start: self.start.resolve(d)?,
            end_clearance: self.end.resolve(d)?,
            front_inset: self.front.resolve(d)?,
            rear_inset: self.rear.resolve(d)?,
        })
    }
    fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = self.diameter.show(
            ui,
            crate::localization::text("Pin diameter"),
            crate::localization::text("The shelf underside rests one radius above a hole center"),
        );
        changed |= self.depth.show(
            ui,
            crate::localization::text("Pin receiving depth"),
            crate::localization::text("Blind drilling into each cabinet side"),
        );
        changed |= self.start.show(
            ui,
            crate::localization::text("First hole above bottom"),
            crate::localization::text("Hole center measured from the bottom panel top"),
        );
        changed |= self.end.show(
            ui,
            crate::localization::text("Top hole clearance"),
            crate::localization::text("From the top panel underside to the final hole center"),
        );
        changed |= self.front.show(
            ui,
            crate::localization::text("Front support row"),
            crate::localization::text("From each adjustable shelf's front edge"),
        );
        changed |= self.rear.show(
            ui,
            crate::localization::text("Rear support row"),
            crate::localization::text("From each adjustable shelf's rear edge"),
        );
        changed
    }
}
#[derive(Clone, Debug)]
pub(super) struct CabinetFields {
    pub(super) toe: DimensionField,
    pub(super) front_plinth: bool,
    pub(super) rear_plinth: bool,
    pub(super) stock: Option<EntityId>,
    shelves: Vec<ShelfFields>,
    compartments: Vec<model::CabinetCompartment>,
    pub(super) selected_bay: Option<u32>,
    domino: bool,
    dowels: DowelFields,
    tenon: TenonFields,
    pins: PinFields,
}
pub(super) fn value(
    field: &DimensionField,
    d: &Document,
    p: &EvaluatedParameters,
) -> Result<f64, String> {
    field
        .resolve(d)?
        .value_in(multicad_core::parameters::Unit::Millimeter, Some(p))
}
impl CabinetFields {
    fn show_compartments(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        p: Option<&EvaluatedParameters>,
    ) -> bool {
        let mut changed = false;
        let mut keys: Vec<_> = self
            .shelves
            .iter()
            .filter(|s| !s.adjustable)
            .map(|s| {
                let z = p
                    .and_then(|p| value(&s.underside, doc, p).ok())
                    .unwrap_or_default();
                (s.key + 1, z)
            })
            .collect();
        keys.sort_by(|a, b| a.1.total_cmp(&b.1));
        keys.insert(0, (0, 0.));
        let mut selected = self.selected_bay.unwrap_or(0);
        if !keys.iter().any(|(k, _)| *k == selected) {
            selected = 0;
        }
        let panel =
            egui::CollapsingHeader::new(crate::localization::text("Compartments")).show(ui, |ui| {
                ui.small("Select an opening to highlight it in both views.");
                for (key, _) in keys {
                    let label = model::bay_label(key);
                    if ui.selectable_label(selected == key, label).clicked() {
                        selected = key;
                    }
                }
                ui.separator();
                let mut row = self
                    .compartments
                    .iter()
                    .find(|r| r.bay == selected)
                    .copied()
                    .unwrap_or(model::CabinetCompartment {
                        bay: selected,
                        ..Default::default()
                    });
                ui.push_id(("opening", selected), |ui| {
                    ui.label("Doors");
                    ui.horizontal_wrapped(|ui| {
                        for (n, title) in [(0, "None"), (1, "Single"), (2, "Double")] {
                            changed |= ui.selectable_value(&mut row.doors, n, title).changed();
                        }
                    });
                    if row.doors == 1 {
                        changed |= ui
                            .checkbox(&mut row.right_hinge, "Hinges on right")
                            .changed();
                    }
                    changed |= crate::numeric_field::NumericField::new("Drawers", "count")
                        .value(ui, &mut row.drawers, 0..=12)
                        .input
                        .changed();
                    if row.drawers > 0 {
                        ui.small("Drawers fit below adjustable shelves and behind doors.");
                    }
                    changed |= ui.checkbox(&mut row.pins, "System 32 hole rows").changed();
                    ui.small("Adjustable shelves include their support rows automatically.");
                    if row.enabled() && ui.button("Clear opening").clicked() {
                        row = model::CabinetCompartment::default();
                        changed = true;
                    }
                });
                if changed {
                    self.compartments.retain(|r| r.bay != selected);
                    if row.enabled() {
                        self.compartments.push(row);
                    }
                    self.compartments.sort_by_key(|r| r.bay);
                }
            });
        self.selected_bay = panel.body_returned.map(|_| selected);
        changed
    }

    pub(super) fn move_shelf(
        &mut self,
        document: &Document,
        handle: cabinet_edit::ShelfHandle,
        delta: f64,
    ) -> Result<bool, String> {
        let Some(row) = self.shelves.iter_mut().find(|row| row.key == handle.key) else {
            return Ok(false);
        };
        if let Some(start) = handle.level {
            let target = (f64::from(start) + delta / model::SYSTEM32_PITCH_MM)
                .round()
                .max(0.) as u32;
            if row.level == target {
                return Ok(false);
            }
            row.level = target;
        } else {
            let target = ((handle.height + delta) * 1000.).round() / 1000.;
            let p = parameters::evaluate(document).map_err(|e| e.to_string())?;
            if (value(&row.underside, document, &p)? - target).abs() < 0.0005 {
                return Ok(false);
            }
            row.underside.set_exact_literal(target, "mm");
        }
        Ok(true)
    }

    pub(super) fn new(stock: Option<EntityId>, thickness: f64) -> Self {
        Self {
            toe: field(100., "mm"),
            front_plinth: false,
            rear_plinth: false,
            stock,
            compartments: vec![],
            selected_bay: None,
            shelves: vec![ShelfFields {
                key: 0,
                underside: field(360., "mm"),
                depth: field(500., "mm"),
                rear_setback: Some(field(0., "mm")),
                stock: None,
                adjustable: false,
                level: 0,
            }],
            domino: false,
            dowels: DowelFields::fitted(thickness),
            tenon: TenonFields::default(),
            pins: PinFields::of(&CabinetPins::default()).expect("literal pin settings"),
        }
    }
    pub(super) fn of(c: &CabinetOptions) -> Result<Self, String> {
        let mut out = Self::new(Some(c.shelf_stock), 18.);
        out.toe = of(&c.toe_clearance, "mm")?;
        out.front_plinth = c.front_plinth;
        out.rear_plinth = c.rear_plinth;
        out.compartments = c.compartments.clone();
        out.shelves = c
            .shelves
            .iter()
            .map(|s| {
                Ok(ShelfFields {
                    key: s.key,
                    underside: of(&s.underside, "mm")?,
                    depth: of(&s.depth, "mm")?,
                    rear_setback: s.rear_setback.as_ref().map(|g| of(g, "mm")).transpose()?,
                    stock: s.stock,
                    adjustable: matches!(s.support, ShelfSupport::System32 { .. }),
                    level: match s.support {
                        ShelfSupport::System32 { level } => level,
                        _ => 0,
                    },
                })
            })
            .collect::<Result<_, String>>()?;
        match &c.joinery {
            CabinetJoinery::Dowels(spec) => out.dowels = DowelFields::of(spec)?,
            CabinetJoinery::Domino(spec) => {
                out.domino = true;
                out.tenon = TenonFields::of(spec)?;
            }
        }
        out.pins = PinFields::of(&c.pins)?;
        Ok(out)
    }
    pub(super) fn spec(&self, d: &Document) -> Result<CabinetOptions, String> {
        Ok(CabinetOptions {
            toe_clearance: self.toe.resolve(d)?,
            front_plinth: self.front_plinth,
            upper_rail_height: None,
            rear_plinth: self.rear_plinth,
            shelf_stock: self.stock.ok_or("Choose the default shelf stock")?,
            compartments: self.compartments.clone(),
            shelves: self
                .shelves
                .iter()
                .map(|s| {
                    Ok(CabinetShelf {
                        key: s.key,
                        underside: s.underside.resolve(d)?,
                        depth: s.depth.resolve(d)?,
                        rear_setback: s.rear_setback.as_ref().map(|g| g.resolve(d)).transpose()?,
                        stock: s.stock,
                        support: if s.adjustable {
                            ShelfSupport::System32 { level: s.level }
                        } else {
                            ShelfSupport::Fixed
                        },
                    })
                })
                .collect::<Result<_, String>>()?,
            joinery: if self.domino {
                CabinetJoinery::Domino(Box::new(self.tenon.spec(d)?))
            } else {
                CabinetJoinery::Dowels(Box::new(self.dowels.spec(d)?))
            },
            pins: self.pins.spec(d)?,
        })
    }
    fn next_position(
        &self,
        d: &Document,
        p: &EvaluatedParameters,
        stocks: &[(EntityId, String, f64)],
        body_t: f64,
        height: f64,
    ) -> Result<f64, String> {
        let c = self.spec(d)?;
        let thickness = stocks
            .iter()
            .find(|(id, ..)| *id == c.shelf_stock)
            .map(|(_, _, t)| *t)
            .ok_or("Choose default shelf stock")?;
        let mut occupied = vec![];
        for shelf in &c.shelves {
            let z = c
                .underside_mm(shelf, p, body_t)
                .map_err(|e| e.to_string())?;
            let t = stocks
                .iter()
                .find(|(id, ..)| *id == shelf.stock.unwrap_or(c.shelf_stock))
                .map(|(_, _, t)| *t)
                .ok_or("A shelf stock is missing")?;
            occupied.push((z, z + t));
        }
        occupied.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cursor = value(&self.toe, d, p)? + body_t;
        let ceiling = height - body_t;
        let mut largest = (0., 0.);
        for (lo, hi) in occupied.into_iter().chain([(ceiling, ceiling)]) {
            if lo - cursor > largest.1 - largest.0 {
                largest = (cursor, lo);
            }
            cursor = cursor.max(hi);
        }
        if largest.1 - largest.0 < thickness + 10. {
            return Err(
                "No free gap for another shelf; change the height or existing positions".into(),
            );
        }
        Ok((largest.0 + largest.1 - thickness) / 2.)
    }
    /// Shelf rows for the diagram: underside heights resolve exactly as the
    /// rows below display them (System 32 rows from their grid level).
    pub(super) fn shelf_marks(
        &self,
        d: &Document,
        body_t: Option<f64>,
    ) -> Vec<super::visual::Shelf> {
        let parameters = parameters::evaluate(d).ok();
        let value_of = |f: &DimensionField| parameters.as_ref().and_then(|p| value(f, d, p).ok());
        let first = (|| {
            Some(
                value_of(&self.toe)?
                    + body_t?
                    + value_of(&self.pins.start)?
                    + value_of(&self.pins.diameter)? / 2.,
            )
        })();
        self.shelves
            .iter()
            .map(|s| super::visual::Shelf {
                slot: s.key,
                underside: if s.adjustable {
                    first.map(|f| f + s.level as f64 * model::SYSTEM32_PITCH_MM)
                } else {
                    value_of(&s.underside)
                },
                depth: value_of(&s.depth),
                rear_setback: s.rear_setback.as_ref().and_then(value_of),
                adjustable: s.adjustable,
            })
            .collect()
    }
    /// Linked shelf fields in display order, for validation targeting.
    pub(super) fn linked_fields(&self) -> Vec<(Key, &DimensionField)> {
        let mut out = vec![(super::visual::TOE, &self.toe)];
        for s in &self.shelves {
            let (underside, depth) = super::visual::shelf_keys(s.key);
            if !s.adjustable {
                out.push((underside, &s.underside));
            }
            out.push((depth, &s.depth));
        }
        out
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        d: &Document,
        stocks: &[(EntityId, String, f64)],
        body_t: Option<f64>,
        height: Option<f64>,
        available_depth: Option<f64>,
        front_min: Option<f64>,
        link: &mut DiagramLink,
    ) -> bool {
        let mut changed = false;
        ui.strong(crate::localization::text("Individual shelves"));
        ui.small(crate::localization::text(
            "Drag a shelf in Front to change its height. System 32 shelves snap to hole levels.",
        ));
        ui.label(crate::localization::text("Default shelf material / stock"));
        changed |= stock_combo(ui, "default-shelf-stock", stocks, &mut self.stock, false).0;
        ui.small(crate::localization::text(
            "New shelves inherit this stock. Explicit overrides keep their material and thickness.",
        ));
        let parameters = parameters::evaluate(d).ok();
        let stock_name = |id: Option<EntityId>| {
            id.and_then(|id| stocks.iter().find(|(s, ..)| *s == id))
                .map(|(_, n, t)| format!("{n} · {t} mm"))
                .unwrap_or_else(|| "Choose stock".into())
        };
        let defaults = stock_name(self.stock);
        let grid = parameters.as_ref().and_then(|p| {
            Some((
                value(&self.toe, d, p).ok()?
                    + body_t?
                    + value(&self.pins.start, d, p).ok()?
                    + value(&self.pins.diameter, d, p).ok()? / 2.,
                value(&self.pins.end, d, p).ok()?,
            ))
        });
        let mut remove = None;
        for shelf in &mut self.shelves {
            ui.push_id(shelf.key, |ui| {
                let title = format!(
                    "Shelf {} · {}",
                    shelf.key + 1,
                    if shelf.adjustable {
                        "System 32"
                    } else {
                        "Fixed"
                    }
                );
                let (underside_key, depth_key) = super::visual::shelf_keys(shelf.key);
                let reveal = link.reveals(&[underside_key, depth_key]);
                egui::CollapsingHeader::new(title)
                    .default_open(true)
                    .open(reveal.then_some(true))
                    .show(ui, |ui| {
                        let locked=self.compartments.iter().any(|r|r.bay==shelf.key+1);
                        let previous = shelf.adjustable;
                        let effective = if shelf.adjustable {
                            grid.map(|(first, _)| {
                                first + shelf.level as f64 * model::SYSTEM32_PITCH_MM
                            })
                        } else {
                            parameters
                                .as_ref()
                                .and_then(|p| value(&shelf.underside, d, p).ok())
                        };
                        ui.label(crate::localization::text("Support"));
                        ui.horizontal_wrapped(|ui| {
                            changed |= ui
                                .radio_value(
                                    &mut shelf.adjustable,
                                    false,
                                    crate::localization::text("Fixed"),
                                )
                                .changed();
                            ui.add_enabled_ui(!locked, |ui| {
                                changed |= ui.radio_value(
                                    &mut shelf.adjustable, true,
                                    crate::localization::text("System 32 adjustable"),
                                ).changed();
                            });
                        });
                        if previous != shelf.adjustable {
                            if shelf.adjustable {
                                if let (Some(z), Some((first, _))) = (effective, grid) {
                                    shelf.level =
                                        ((z - first) / model::SYSTEM32_PITCH_MM).round().max(0.)
                                            as u32;
                                }
                            } else if let Some(z) = effective {
                                shelf.underside = field(z, "mm");
                            }
                        }
                        if shelf.adjustable {
                            changed |= crate::numeric_field::NumericField::new(
                                crate::localization::text("Support level"),
                                "count",
                            )
                            .value(ui, &mut shelf.level, 0..=1_000_000)
                            .input
                            .changed();
                            if let Some((first, _)) = grid {
                                ui.small(crate::localization::localized_format!(
                                    "Underside from floor: {} · 32 mm pitch",
                                    "Unterseite ab Boden: {} · 32-mm-Raster",
                                    cabinet_edit::format_mm(
                                        first + shelf.level as f64 * model::SYSTEM32_PITCH_MM
                                    )
                                ));
                            }
                        } else {
                            changed |= link.field(
                                ui,
                                super::visual::shelf_keys(shelf.key).0,
                                &mut shelf.underside,
                                "underside",
                                "Underside from floor",
                                "Local floor datum to this shelf underside",
                            );
                        }
                        changed |= shelf.show_depth(
                            ui,
                            link,
                            d,
                            parameters.as_ref(),
                            available_depth,
                            front_min,
                        );
                        ui.label(crate::localization::text("Shelf material / stock"));
                        controls::inspector_combo(ui, "shelf-stock")
                            .selected_text(shelf.stock.map_or_else(
                                || format!("Default · {defaults}"),
                                |id| stock_name(Some(id)),
                            ))
                            .show_ui(ui, |ui| {
                                changed |= ui
                                    .selectable_value(
                                        &mut shelf.stock,
                                        None,
                                        format!("Default · {defaults}"),
                                    )
                                    .changed();
                                for (id, name, t) in stocks {
                                    changed |= ui
                                        .selectable_value(
                                            &mut shelf.stock,
                                            Some(*id),
                                            format!("{name} · {t} mm"),
                                        )
                                        .changed();
                                }
                            });
                        if locked {ui.small("Clear the opening above this divider before changing support or removing it.");}
                        if ui
                            .add_enabled(!locked,egui::Button::new(crate::localization::text("Remove shelf")).small())
                            .clicked()
                        {
                            remove = Some(shelf.key);
                        }
                    });
            });
        }
        if let Some(key) = remove {
            self.shelves.retain(|s| s.key != key);
            changed = true;
        }
        let new_position = match (parameters.as_ref(), body_t, height) {
            (Some(p), Some(t), Some(h)) => self.next_position(d, p, stocks, t, h),
            _ => Err("Enter valid cabinet dimensions and stock first".into()),
        };
        let can_add = self.shelves.len() < model::MAX_SHELVES
            && new_position.is_ok()
            && available_depth.is_some_and(|d| d > 0.);
        if ui
            .add_enabled(
                can_add,
                egui::Button::new(crate::localization::text("Add shelf")),
            )
            .on_disabled_hover_text(new_position.as_ref().err().map_or(
                "The cabinet has reached its shelf limit or has no usable depth",
                String::as_str,
            ))
            .clicked()
        {
            let key = (0..model::MAX_SHELVES as u32)
                .find(|k| !self.shelves.iter().any(|s| s.key == *k))
                .expect("free shelf slot");
            self.shelves.push(ShelfFields {
                key,
                rear_setback: Some(field(0., "mm")),
                underside: field(new_position.expect("enabled valid gap"), "mm"),
                depth: field(
                    available_depth.expect("enabled valid depth").min(500.),
                    "mm",
                ),
                stock: None,
                adjustable: false,
                level: 0,
            });
            changed = true;
        }
        ui.separator();
        changed |= self.show_compartments(ui, d, parameters.as_ref());
        ui.strong(crate::localization::text("Fixed connections"));
        ui.small(crate::localization::text("Side, top or rail, bottom and fixed-shelf connections. The back retains its inset or overlay construction."));
        ui.horizontal(|ui| {
            changed |= ui
                .radio_value(&mut self.domino, false, crate::localization::text("Dowels"))
                .changed();
            changed |= ui
                .radio_value(&mut self.domino, true, crate::localization::text("Domino"))
                .changed();
        });
        egui::CollapsingHeader::new(crate::localization::text("Connection sizes and spacing"))
            .show(ui, |ui| {
                if self.domino {
                    changed |= self.tenon.show(ui);
                } else {
                    changed |= self.dowels.show(ui);
                }
            });
        if self.shelves.iter().any(|s| s.adjustable) || self.compartments.iter().any(|r| r.pins) {
            egui::CollapsingHeader::new(crate::localization::text(
                "System 32 support rows · 32 mm pitch",
            ))
            .show(ui, |ui| {
                changed |= self.pins.show(ui);
            });
        }
        changed
    }
}

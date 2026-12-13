//! Shear and combined loads on an explicitly selected rigid interface. Loads come from
//! the force study. Strengths and effective weld dimensions are user inputs.
use super::*;
mod library;
mod row;
use simulation::{ConnectionCheck, ConnectionDemand, ConnectionKind};

#[derive(Default, PartialEq, Eq)]
enum Method {
    #[default]
    None,
    Screws,
    Library,
    Weld,
}

#[derive(Default)]
pub(super) struct Editor {
    pub(super) link: Option<[OccurrencePath; 2]>,
    method: Method,
    axis: usize,
    count: String,
    length: String,
    throat: String,
    rating: String,
    row: row::RowEditor,
    picker: library::Picker,
    pub(super) invalid: bool,
}

fn positive(s: &str) -> Option<f64> {
    nonnegative(s).filter(|v| *v > 0.)
}

fn nonnegative(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
}

fn matches_link(a: &[OccurrencePath; 2], b: &[OccurrencePath; 2]) -> bool {
    a == b || (a[0] == b[1] && a[1] == b[0])
}

impl Editor {
    pub(super) fn load(&mut self, link: [OccurrencePath; 2], study: &ForceStudy) {
        *self = Self {
            link: Some(link.clone()),
            count: "1".into(),
            ..Default::default()
        };
        if let Some(check) = study
            .connections
            .iter()
            .find(|c| matches_link(&c.link, &link))
        {
            self.axis = check.axis;
            match &check.kind {
                ConnectionKind::Library { install } => {
                    self.method = Method::Library;
                    self.picker = library::Picker::load(check, *install, link != check.link);
                }
                ConnectionKind::Screws {
                    count,
                    shear_each_n,
                    row,
                } => {
                    self.row = row.map(Into::into).unwrap_or_default();
                    self.method = Method::Screws;
                    self.count = count.to_string();
                    self.rating = shear_each_n.map(|v| v.to_string()).unwrap_or_default();
                }
                ConnectionKind::Weld {
                    length_mm,
                    throat_mm,
                    shear_mpa,
                } => {
                    self.method = Method::Weld;
                    self.length = length_mm.to_string();
                    self.throat = throat_mm.to_string();
                    self.rating = shear_mpa.map(|v| v.to_string()).unwrap_or_default();
                }
            }
        }
    }

    fn fields(&mut self, ui: &mut egui::Ui) -> Result<Option<ConnectionKind>, &'static str> {
        let mut switched = false;
        ui.horizontal_wrapped(|ui| {
            for (method, label) in [
                (Method::None, "No check"),
                (Method::Screws, "Screws"),
                (Method::Weld, "Weld joint"),
                (Method::Library, "Library screw"),
            ] {
                switched |= ui
                    .selectable_value(&mut self.method, method, text(label))
                    .changed();
            }
        });
        if switched {
            self.rating.clear();
        }
        let screws = self.method == Method::Screws;
        if self.method == Method::Library {
            return Ok(None);
        }
        if self.method == Method::None {
            ui.label(text("Choose screws or a weld to check this link."));
            return Ok(None);
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(text(if screws { "Screw axis" } else { "Joint normal" }));
            for (axis, name) in ["X", "Y", "Z"].into_iter().enumerate() {
                ui.selectable_value(&mut self.axis, axis, name);
            }
        });
        if screws {
            NumericField::new(text("Screw count"), "count").show(ui, &mut self.count);
        } else {
            ui.columns(2, |cols| {
                NumericField::new(text("Effective length"), "mm")
                    .show(&mut cols[0], &mut self.length);
                NumericField::new(text("Throat"), "mm").show(&mut cols[1], &mut self.throat);
            });
        }
        let (label, unit) = if screws {
            ("Shear limit per screw", "N")
        } else {
            ("Weld shear limit", "MPa")
        };
        NumericField::new(text(label), unit)
            .hint(if screws && self.row.enabled {
                text("Required")
            } else {
                text("Optional")
            })
            .show(ui, &mut self.rating);
        let row = if screws {
            self.row.show(ui, self.axis)?
        } else {
            None
        };
        let limit = if self.rating.trim().is_empty() {
            None
        } else {
            Some(positive(&self.rating).ok_or("Enter a positive shear limit or clear the field.")?)
        };
        if row.is_some() && limit.is_none() {
            return Err("Enter a shear limit for the combined screw check.");
        }
        Ok(Some(if screws {
            ConnectionKind::Screws {
                count: self
                    .count
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
                    .ok_or("Enter a positive whole number of screws.")?,
                shear_each_n: limit,
                row,
            }
        } else {
            let error = "Enter a positive effective length and throat.";
            ConnectionKind::Weld {
                length_mm: positive(&self.length).ok_or(error)?,
                throat_mm: positive(&self.throat).ok_or(error)?,
                shear_mpa: limit,
            }
        }))
    }
}

impl Workspace {
    pub(super) fn disconnect(&mut self, index: usize) {
        let link = self.study.rigid_links.remove(index);
        self.study
            .connections
            .retain(|c| !matches_link(&link, &c.link));
        if self.connection.link.as_ref() == Some(&link) {
            self.connection = Default::default();
        }
    }

    pub(super) fn connection_controls(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        scene: &Scene,
    ) {
        let links = &self.study.rigid_links;
        let Some(first) = links.first() else {
            ui.label(text(
                "Select a part, choose Connect rigidly, then select the second part.",
            ));
            return;
        };
        controls::form_section(ui, text("Connection loads"), None);
        let previous = self
            .connection
            .link
            .as_ref()
            .filter(|pair| links.contains(pair));
        let configured = self
            .study
            .connections
            .first()
            .and_then(|check| links.iter().find(|l| matches_link(l, &check.link)));
        let mut chosen = previous.or(configured).unwrap_or(first).clone();
        let label = |p: &OccurrencePath| self.names.get(p).map_or("—", String::as_str);
        let caption = |[a, b]: &[OccurrencePath; 2]| format!("{} ↔ {}", label(a), label(b));
        controls::inspector_combo(ui, "checked-interface")
            .selected_text(caption(&chosen))
            .show_ui(ui, |ui| {
                for pair in links {
                    ui.selectable_value(&mut chosen, pair.clone(), caption(pair));
                }
            });
        if previous != Some(&chosen) {
            self.connection.load(chosen.clone(), &self.study);
        }
        let key = chosen.each_ref().map(|p| (p.root, &p.members));
        let input = ui
            .push_id(key, |ui| {
                let manual = self.connection.fields(ui)?;
                if self.connection.method != Method::Library {
                    return Ok(manual);
                }
                let mut picker = std::mem::take(&mut self.connection.picker);
                let result = picker.show(ui, session, scene, &chosen, self);
                self.connection.picker = picker;
                let (axis, install) = result?;
                self.connection.axis = axis;
                Ok(Some(ConnectionKind::Library { install }))
            })
            .inner;
        let editor = &mut self.connection;
        editor.invalid = input.is_err();
        let current = self
            .study
            .connections
            .iter()
            .position(|c| matches_link(&c.link, &chosen));
        let kind = match input {
            Err(message) => {
                ui.colored_label(ui.visuals().error_fg_color, text(message));
                return;
            }
            Ok(None) => {
                if let Some(i) = current {
                    self.study.connections.remove(i);
                }
                return;
            }
            Ok(Some(kind)) => kind,
        };
        let mut markers = current
            .map(|i| self.study.connections[i].markers.clone())
            .unwrap_or_default();
        if matches!(kind, ConnectionKind::Library { .. }) {
            markers = editor.picker.screw.iter().cloned().collect();
        } else {
            controls::inspector_combo(ui, "connection-parts")
                .selected_text(format!("{} · {}", text("Color parts"), markers.len()))
                .show_ui(ui, |ui| {
                    ui.weak(text("Select the screw or weld geometry for this check."));
                    let used: BTreeSet<_> = self
                        .study
                        .connections
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| Some(*i) != current)
                        .flat_map(|(_, check)| &check.markers)
                        .collect();
                    for (path, name) in &self.names {
                        let mut marked = markers.contains(path);
                        if ui
                            .add_enabled(
                                !used.contains(path),
                                egui::Checkbox::new(&mut marked, name),
                            )
                            .on_disabled_hover_text(text(
                                "Assign each part to only one connection for coloring.",
                            ))
                            .changed()
                        {
                            if marked {
                                markers.insert(path.clone());
                            } else {
                                markers.remove(path);
                            }
                        }
                    }
                });
        }
        let check = ConnectionCheck {
            markers,
            link: chosen,
            axis: editor.axis,
            kind,
        };
        let index = if let Some(i) = current {
            self.study.connections[i] = check;
            i
        } else {
            self.study.connections.push(check);
            self.study.connections.len() - 1
        };
        self.update(session, scene);
        match self.preview.connections.get(index) {
            Some(Ok(demand)) => results(ui, demand),
            Some(Err(message)) => {
                ui.colored_label(ui.visuals().warn_fg_color, text(message));
            }
            None => (),
        }
    }

    pub(super) fn hardware_colors(&self) -> BTreeMap<&OccurrencePath, [u8; 4]> {
        let mut colors = BTreeMap::new();
        let current = self.last.as_ref() == Some(&self.study);
        if matches!(self.view, View::Connections | View::Adjust) {
            for (i, check) in self.study.connections.iter().enumerate() {
                let invalid = self.connection.invalid
                    && self
                        .connection
                        .link
                        .as_ref()
                        .is_some_and(|link| matches_link(link, &check.link));
                let ratio = self
                    .preview
                    .connections
                    .get(i)
                    .filter(|_| !invalid && current)
                    .and_then(|d| d.as_ref().ok())
                    .and_then(|d| {
                        d.catalog
                            .and_then(|r| r.ratio)
                            .or_else(|| d.screw.map(|s| s.combined))
                            .or(d.utilization)
                    });
                let tint = color(ratio);
                colors.extend(check.markers.iter().map(|p| (p, tint)));
            }
        }
        colors
    }
}

pub(super) fn color(ratio: Option<f64>) -> [u8; 4] {
    match ratio {
        Some(u) if u > 1. => [255, 54, 65, 255],
        Some(u) => scale::ramp(simulation::DisplacementPalette::Viridis, 0.53 + 0.47 * u),
        None => [126, 131, 144, 255],
    }
}

pub(super) fn legend(ui: &mut egui::Ui) {
    ui.label(text("Connection utilization"));
    ui.horizontal_wrapped(|ui| {
        for (ratio, label) in [
            (Some(0.), "0%"),
            (Some(1.), "100%"),
            (Some(1.01), ">100%"),
            (None, text("No ratio")),
        ] {
            let [r, g, b, _] = color(ratio);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(11.), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, 2., egui::Color32::from_rgb(r, g, b));
                ui.small(label);
            });
        }
    });
}

fn results(ui: &mut egui::Ui, d: &ConnectionDemand) {
    if let Some(comparison) = d.catalog {
        return library::results(ui, d, comparison);
    }
    if let Some(screw) = d.screw {
        controls::form_section(ui, text("Combined loads per screw"), None);
        let (caption, color) = if screw.combined > 1. {
            ("Combined limit exceeded", ui.visuals().error_fg_color)
        } else {
            ("Within entered limits", ui.visuals().strong_text_color())
        };
        ui.colored_label(
            color,
            format!("{} · {:.1}%", text(caption), screw.combined * 100.),
        );
        let axial_checks = [
            ("Pullout", screw.pullout),
            ("Head pull-through", screw.head),
            ("Tension", screw.tensile),
        ];
        let (weakest, axial) = axial_checks
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        let shear = d.utilization.unwrap_or_default();
        let rows = [
            ("Shear", d.per_screw_n.unwrap_or_default(), "N", shear),
            (weakest, screw.tension_n, "N", axial),
            ("Bending", screw.bending_nm, "N·m", screw.bending),
        ];
        for (label, amount, unit, ratio) in rows {
            ui.columns(3, |cols| {
                cols[0].label(text(label));
                cols[1].strong(format!("{} {unit}", number(amount)));
                cols[2].label(format!("{:.1}%", ratio * 100.));
            });
        }
        ui.weak(text("Linear sum of shear, weakest axial limit and bending. Equal sharing in one centered row."));
        ui.collapsing(text("All axial checks"), |ui| {
            ui.label(format!(
                "{} · {} N·m",
                text("Moment at joint"),
                number(d.moment_nm)
            ));
            ui.label(format!(
                "{} · {} N",
                text("Normal force"),
                number(d.normal_n)
            ));
            for (name, ratio) in axial_checks {
                ui.label(format!("{} · {:.1}%", text(name), ratio * 100.));
            }
        });
        ui.weak(text("Screening only. Replace example limits and verify contact and interaction for your joint."));
        return;
    }
    controls::form_section(ui, text("Direct shear"), None);
    let value = |ui: &mut egui::Ui, label: &str, f: f64, unit: &str| {
        ui.horizontal_wrapped(|ui| {
            ui.label(text(label));
            ui.strong(format!("{} {unit}", number(f)));
        });
    };
    value(ui, "Total shear", d.shear_n, "N");
    if let Some(force) = d.per_screw_n {
        value(ui, "Per screw", force, "N");
    }
    if let Some(force) = d.line_n_mm {
        value(ui, "Per weld length", force, "N/mm");
    }
    if let Some(stress) = d.stress_mpa {
        value(ui, "Average throat shear", stress, "MPa");
    }
    if let Some(ratio) = d.utilization {
        let (caption, color) = if ratio > 1. {
            ("Shear limit exceeded", ui.visuals().error_fg_color)
        } else {
            ("Of entered shear limit", ui.visuals().strong_text_color())
        };
        ui.colored_label(color, format!("{} · {:.1}%", text(caption), ratio * 100.));
    } else {
        ui.weak(text("No shear limit entered."));
    }
    value(ui, "Normal force", d.normal_n, "N");
    value(ui, "Moment at joint", d.moment_nm, "N·m");
    ui.weak(text("Equal direct shear only. The comparison excludes moment, axial force, bearing and pullout."));
    ui.weak(text(
        "Example limits are illustrative. Use verified values for your connection.",
    ));
    if d.normal_n > 1e-6 || d.moment_nm > 1e-6 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            text("Additional loading needs a separate check."),
        );
    }
}

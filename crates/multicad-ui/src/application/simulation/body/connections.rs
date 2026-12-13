//! Direct shear on an explicitly selected rigid interface. Loads come from
//! the force study. Strengths and effective weld dimensions are user inputs.
use super::*;
use simulation::{ConnectionCheck, ConnectionDemand, ConnectionKind};

#[derive(Default, PartialEq, Eq)]
enum Method {
    #[default]
    None,
    Screws,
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
    pub(super) invalid: bool,
}

fn positive(s: &str) -> Option<f64> {
    s.trim()
        .replace(',', ".")
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v > 0.)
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
                ConnectionKind::Screws {
                    count,
                    shear_each_n,
                } => {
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
            .hint(text("Optional"))
            .show(ui, &mut self.rating);
        let limit = if self.rating.trim().is_empty() {
            None
        } else {
            Some(positive(&self.rating).ok_or("Enter a positive shear limit or clear the field.")?)
        };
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

    pub(super) fn connection_controls(&mut self, ui: &mut egui::Ui, scene: &Scene) {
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
        let editor = &mut self.connection;
        let key = chosen.each_ref().map(|p| (p.root, &p.members));
        let input = ui.push_id(key, |ui| editor.fields(ui)).inner;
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
        let check = ConnectionCheck {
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
        if let Some(Ok(report)) = &self.result
            && let Some(info) = scene.assembly_evaluation()
        {
            let bounds: BTreeMap<_, _> = info.leaves.iter().map(|l| (&l.path, l)).collect();
            let check = &self.study.connections[index];
            match report.connection_demand(&self.study, check, |p| {
                scene.native_leaf_bounds(bounds.get(p)?)
            }) {
                Ok(demand) => results(ui, &demand),
                Err(message) => {
                    ui.colored_label(ui.visuals().warn_fg_color, text(&message));
                }
            }
        }
    }
}

fn results(ui: &mut egui::Ui, d: &ConnectionDemand) {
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

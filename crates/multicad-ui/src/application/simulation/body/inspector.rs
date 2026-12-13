use super::*;

fn scope_name(scope: &ForceScope) -> &str {
    if scope.id.is_none() {
        text("Project assembly")
    } else {
        &scope.name
    }
}

fn slider(
    ui: &mut egui::Ui,
    label: &str,
    unit: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
) {
    let caption = NumericField::new(text(label), unit).value(
        ui,
        value,
        if unit == "N" { -1e9..=1e9 } else { 0.001..=1e9 },
    );
    ui.scope(|ui| {
        ui.spacing_mut().slider_width = controls::inspector_width(ui);
        ui.add(
            egui::Slider::new(value, range)
                .show_value(false)
                .clamping(egui::SliderClamping::Edits),
        )
        .labelled_by(caption.label.id);
    });
}

impl Workspace {
    pub(super) fn open_study(
        &mut self,
        saved: Option<(&multicad_core::document::Entity, ForceStudy)>,
    ) {
        self.title = saved
            .as_ref()
            .map(|(e, _)| e.name.clone())
            .unwrap_or_default();
        self.saved = saved.map(|(e, s)| (e.id, s));
        self.study = self
            .saved
            .as_ref()
            .map(|(_, s)| s.clone())
            .unwrap_or_default();
        self.hide_loads = false;
        self.reset_selection();
        self.custom = self.study.acceleration_m_s2 != ForceStudy::default().acceleration_m_s2;
        self.notice = None;
    }

    fn choose_study(&mut self, ui: &mut egui::Ui, doc: &Document) {
        let saved = self.saved.as_ref().map(|(id, _)| *id);
        let mut next = saved;
        let new = text("New force study");
        controls::inspector_combo(ui, "study-picker")
            .selected_text(saved.and_then(|id| doc.get(id)).map_or(new, |e| &e.name))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut next, None, new);
                for entity in doc
                    .entities()
                    .filter(|e| simulation::force_study(e).is_some())
                {
                    ui.selectable_value(&mut next, Some(entity.id), &entity.name);
                }
            });
        if next != saved {
            self.open_study(
                next.and_then(|id| doc.get(id))
                    .and_then(|e| simulation::force_study(e).map(|study| (e, study))),
            );
        }
        let mut id = self.study.scope;
        ui.label(text("Assembly or group"));
        controls::inspector_combo(ui, "study-scope")
            .selected_text(
                self.scopes
                    .iter()
                    .find(|s| s.id == id)
                    .map_or(text("Choose a scope"), scope_name),
            )
            .show_ui(ui, |ui| {
                for scope in &self.scopes {
                    ui.push_id(scope.id, |ui| {
                        ui.selectable_value(&mut id, scope.id, scope_name(scope));
                    });
                }
            });
        if id != self.study.scope {
            self.study.scope = id;
            self.reset_selection();
            if let Some(paths) = self.paths() {
                self.study.fixed.retain(|p| paths.contains(p));
                self.study.inputs.retain(|p, _| paths.contains(p));
                self.study
                    .rigid_links
                    .retain(|[a, b]| paths.contains(a) && paths.contains(b));
                self.study
                    .connections
                    .retain(|c| c.link.iter().all(|p| paths.contains(p)));
                for check in &mut self.study.connections {
                    check.markers.retain(|p| paths.contains(p));
                }
                self.study.one_part.retain(|id| {
                    self.scopes.iter().any(|s| {
                        s.id.unwrap_or(doc.id()) == *id && s.paths.iter().all(|p| paths.contains(p))
                    })
                });
            }
        }
        ui.collapsing(text("Assembly behavior"), |ui| {
            ui.weak(text(
                "Checked assemblies move as one part. Others use separate parts.",
            ));
            let Some(paths) = self.paths() else { return };
            for scope in self
                .scopes
                .iter()
                .filter(|s| s.paths.len() > 1 && s.paths.iter().all(|p| paths.contains(p)))
            {
                let id = scope.id.unwrap_or(doc.id());
                let mut merged = self.study.one_part.contains(&id);
                if ui
                    .push_id(id, |ui| ui.checkbox(&mut merged, scope_name(scope)))
                    .inner
                    .changed()
                {
                    if merged {
                        self.study.one_part.insert(id);
                    } else {
                        self.study.one_part.remove(&id);
                    }
                }
            }
        });
    }

    fn adjustments(&mut self, ui: &mut egui::Ui) {
        controls::form_section(ui, text("Acceleration"), None);
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut self.custom, false, text("Earth gravity"));
            ui.radio_value(&mut self.custom, true, text("Custom acceleration"));
        });
        if self.custom {
            for ((axis, value), invalid) in ["Acceleration X", "Acceleration Y", "Acceleration Z"]
                .into_iter()
                .zip(&mut self.study.acceleration_m_s2)
                .zip(&mut self.malformed)
            {
                let caption = NumericField::new(text(axis), "m/s²").draft_value(ui, value, invalid);
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = controls::inspector_width(ui);
                    if ui
                        .add(
                            egui::Slider::new(value, -50. ..=50.)
                                .show_value(false)
                                .clamping(egui::SliderClamping::Edits),
                        )
                        .labelled_by(caption.label.id)
                        .changed()
                    {
                        *invalid = None;
                    }
                });
            }
        } else {
            self.study.acceleration_m_s2 = [0., 0., -GRAVITY_M_S2];
            self.malformed = Default::default();
            ui.weak(format!("−{GRAVITY_M_S2} m/s² · Z"));
        }

        if self.study.inputs.is_empty() {
            ui.label(text(
                "Select a part and mark it adjustable to change its load.",
            ));
        }
        let mut select = None;
        for (i, (p, input)) in self.study.inputs.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                ui.separator();
                let label = self.names.get(p).map_or("—", String::as_str);
                if ui
                    .add(egui::Button::selectable(self.selected.contains(p), label).truncate())
                    .on_hover_text(label)
                    .clicked()
                {
                    select = Some(p.clone());
                }
                let load = self
                    .result
                    .as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .and_then(|r| r.body.loads.iter().find(|r| &r.path == p))
                    .and_then(|r| r.load.as_ref().ok());
                ui.horizontal(|ui| {
                    if ui
                        .selectable_label(
                            input.mass_kg.is_none() && input.density_kg_m3.is_none(),
                            text("Material"),
                        )
                        .clicked()
                    {
                        input.mass_kg = None;
                        input.density_kg_m3 = None;
                    }
                    if ui
                        .selectable_label(input.mass_kg.is_some(), text("Mass"))
                        .clicked()
                    {
                        input.mass_kg = Some(load.map_or(1., |v| v.mass_kg));
                        input.density_kg_m3 = None;
                    }
                    if ui
                        .selectable_label(input.density_kg_m3.is_some(), text("Density"))
                        .clicked()
                    {
                        input.density_kg_m3 = Some(load.map_or(500., |v| v.density_kg_m3));
                        input.mass_kg = None;
                    }
                });
                if let Some(mass) = &mut input.mass_kg {
                    slider(ui, "Mass", "kg", mass, 0.001..=200.);
                }
                if let Some(d) = &mut input.density_kg_m3 {
                    slider(ui, "Density", "kg/m³", d, 1. ..=10000.);
                }
                for (axis, value) in ["Force X", "Force Y", "Force Z"]
                    .into_iter()
                    .zip(&mut input.force_n)
                {
                    let limit = if self.study.connections.is_empty() {
                        1000.
                    } else {
                        10000.
                    };
                    slider(ui, axis, "N", value, -limit..=limit);
                }
            });
        }
        if let Some(p) = select {
            self.select(Some(p), false);
        }
    }
    pub(in crate::application::simulation) fn controls(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        feed: &SceneFeed,
        can_edit: bool,
    ) {
        let Some(scene) = current(session, feed) else {
            return;
        };
        let Some(info) = scene.assembly_evaluation() else {
            return;
        };
        if self.connecting {
            ui.strong(text("Select a second part to create a rigid connection."));
        }
        self.choose_study(ui, session.document());
        if matches!(self.view, View::Adjust | View::Table) {
            self.adjustments(ui);
        } else if self.view == View::Deformation {
            NumericField::new(text("Reference modulus"), "MPa")
                .help(text(
                    "Used only when the project material has no elastic modulus.",
                ))
                .value(ui, &mut self.study.fallback_modulus_mpa, 0.001..=1e9);
        }
        self.update(session, scene);
        if self.view == View::Deformation {
            let previous = self.study.displacement_scale;
            self.scale_editor
                .show(ui, &mut self.study.displacement_scale, self.preview.max);
            if previous != self.study.displacement_scale {
                self.preview.recolor(self.study.displacement_scale);
                if let Some(last) = &mut self.last {
                    last.displacement_scale = self.study.displacement_scale;
                }
                ui.ctx().request_repaint();
            }
            let selected = self.single().cloned();
            self.preview
                .legend(ui, selected.as_ref(), &mut self.hide_loads);
        } else if self.view == View::Connections {
            self.connection_controls(ui, session, scene);
        } else if self.view == View::Balance {
            if let Some(report) = &self.preview.balance {
                balance::inspector(ui, report, &mut self.study.support_edge);
            } else if self.malformed.iter().any(Option::is_some) {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    text("Enter valid acceleration values."),
                );
            }
        }
        if matches!(self.view, View::Connections | View::Adjust)
            && self.study.connections.iter().any(|c| !c.markers.is_empty())
        {
            connections::legend(ui);
        }
        match &self.result {
            Some(Ok(r)) => {
                if let Some(path) = self.single()
                    && let Some(row) = r.body.loads.iter().find(|r| &r.path == path)
                {
                    controls::form_section(ui, &self.names[path], None);
                    match &row.load {
                        Ok(load) => {
                            ui.label(format!(
                                "{} kg · {} N",
                                number(load.mass_kg),
                                vector(load.force_n)
                            ));
                        }
                        Err(error) => {
                            ui.colored_label(ui.visuals().warn_fg_color, text(error));
                        }
                    }
                }
                if !r.unsupported.is_empty() {
                    ui.weak(format!(
                        "{} {}",
                        r.unsupported.len(),
                        text("parts have no path to a fixed support.")
                    ));
                }
            }
            Some(Err(e)) => {
                ui.colored_label(ui.visuals().error_fg_color, text(e));
            }
            None => {}
        }
        ui.separator();
        if self.view != View::Connections {
            if !self.study.fixed.is_empty()
                && controls::inspector_action(ui, text("Clear fixed parts"), true).clicked()
            {
                self.study.fixed.clear();
            }
            let mut remove = None;
            for (i, [a, b]) in self.study.rigid_links.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui
                        .small_button("×")
                        .on_hover_text(text("Disconnect"))
                        .clicked()
                    {
                        remove = Some(i);
                    }
                    let name = |p| self.names.get(p).map_or("—", String::as_str);
                    ui.label(format!("{} ↔ {}", name(a), name(b)));
                });
            }
            if let Some(i) = remove {
                self.disconnect(i);
            }
        }
        ui.add(
            controls::inspector_text_edit(&mut self.title)
                .hint_text(text("Study name"))
                .desired_width(ui.available_width()),
        );
        let valid = self.result.as_ref().is_some_and(Result::is_ok)
            && self.scale_editor.valid()
            && !self.connection.invalid;
        if controls::inspector_action(
            ui,
            text(if self.saved.is_some() {
                "Update study"
            } else {
                "Save study"
            }),
            can_edit && valid,
        )
        .clicked()
        {
            if self.title.trim().is_empty() {
                self.title = format!(
                    "{} {}",
                    text("Force study"),
                    1 + session
                        .document()
                        .entities()
                        .filter(|e| simulation::force_study(e).is_some())
                        .count()
                );
            }
            match simulation::save_force_study(
                session,
                info,
                &self.study,
                &self.title,
                self.saved.as_ref().map(|(id, _)| *id),
            ) {
                Ok(id) => {
                    self.saved = Some((id, self.study.clone()));
                    self.notice = Some(text("Study saved").into());
                }
                Err(e) => self.notice = Some(e),
            }
        }
        if let Some(msg) = &self.notice {
            ui.label(text(msg));
        }
    }
}

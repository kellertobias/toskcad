//! Camera controls and saved viewpoints.
use super::*;
use multicad_precision::PortableMath as _;

impl Studio {
    pub(super) fn dirty(&self) -> bool {
        self.initial
            .as_ref()
            .is_some_and(|(name, config)| name != &self.name || config != &self.config)
    }
    pub(in crate::application) fn pending(&self) -> bool {
        self.dirty() || self.draft.is_some()
    }

    pub(super) fn saved_views(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
    ) -> Result<(), String> {
        let doc = session.document();
        let mut selected = self.selected;
        let dirty = self.dirty();
        ui.add_enabled_ui(!dirty && self.draft.is_none(), |ui| {
            egui::ComboBox::from_id_salt("saved-camera")
                .width(ui.available_width())
                .selected_text(
                    selected
                        .and_then(|id| doc.get(id))
                        .map_or(text("New camera"), |e| e.name.as_str()),
                )
                .show_ui(ui, |ui| {
                    for e in model::render_scenes(doc) {
                        ui.selectable_value(&mut selected, Some(e.id), &e.name);
                    }
                });
        });
        if let Some(id) = selected
            && selected != self.selected
        {
            self.select(doc, id)?;
        }
        let label = ui.label(text("Scene name"));
        ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .hint_text(text("Scene name"))
                .desired_width(f32::INFINITY),
        )
        .labelled_by(label.id);
        let mut save = false;
        let mut new = false;
        ui.columns(2, |cols| {
            save = cols[0]
                .add_enabled(
                    (self.selected.is_none() || dirty) && self.draft.is_none(),
                    egui::Button::new(text(
                        if self.config.studio.other_cameras.is_empty()
                            && self.config.studio.finishes.is_empty()
                        {
                            "Save camera"
                        } else {
                            "Save scene"
                        },
                    ))
                    .min_size(egui::vec2(cols[0].available_width(), 28.)),
                )
                .clicked();
            new = cols[1]
                .add_enabled(
                    self.selected.is_some() && self.draft.is_none(),
                    egui::Button::new(text("Save as new"))
                        .min_size(egui::vec2(cols[1].available_width(), 28.)),
                )
                .clicked();
        });
        if dirty && ui.button(text("Discard scene edits")).clicked() {
            let (name, config) = self.initial.clone().unwrap();
            self.config = config;
            self.name = name;
            self.light = 0;
            self.error = None;
            self.pick = Pick::Part;
        }
        if save || new {
            let original = self.selected;
            if new {
                self.selected = None;
                if model::render_scenes(doc).any(|e| e.name == self.name) {
                    self.name = camera_name(doc);
                }
            }
            if model::render_scenes(doc)
                .any(|e| Some(e.id) != self.selected && e.name == self.name.trim())
            {
                self.selected = original;
                return Err(text("Choose a different camera name").into());
            }
            if let Err(e) = self.save(session) {
                self.selected = original;
                return Err(e);
            }
        }
        Ok(())
    }

    pub(super) fn camera(&mut self, ui: &mut egui::Ui, scene: Option<&Scene>) {
        self.camera_list(ui);
        ui.horizontal(|ui| {
            if ui.button(text("Place camera")).clicked() {
                self.pick = Pick::Eye;
            }
            if ui.button(text("Aim camera")).clicked() {
                self.pick = Pick::Target;
            }
            if ui
                .add_enabled(scene.is_some(), egui::Button::new(text("Fit")))
                .clicked()
                && let Some(s) = scene
            {
                self.fit(s);
            }
        });
        let camera = &mut self.config.camera;
        let perspective = matches!(camera.projection, Projection::Perspective { .. });
        ui.horizontal(|ui| {
            if ui
                .selectable_label(perspective, text("Perspective"))
                .clicked()
                && !perspective
            {
                camera.projection = Projection::Perspective { fov_deg: 40. };
            }
            if ui
                .selectable_label(!perspective, text("Orthographic"))
                .clicked()
                && perspective
            {
                camera.projection = Projection::Orthographic {
                    height_mm: self.size,
                };
            }
        });
        ui.horizontal(|ui| match &mut camera.projection {
            Projection::Perspective { fov_deg } => {
                ui.label(text("Field of view"));
                ui.add(egui::DragValue::new(fov_deg).range(1.0..=170.).suffix("°"));
            }
            Projection::Orthographic { height_mm } => {
                ui.label(text("Frame height"));
                ui.add(
                    egui::DragValue::new(height_mm)
                        .range(0.001..=1e9)
                        .suffix(" mm"),
                );
            }
        });
        if matches!(camera.projection, Projection::Perspective { .. }) {
            let focus = &mut self.config.studio.focus;
            let mut enabled = focus.is_some();
            if ui.checkbox(&mut enabled, text("Depth of field")).changed() {
                let distance_mm = (0..3)
                    .map(|i| (camera.eye_mm[i] - camera.target_mm[i]).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    .clamp(0.001, 1e9);
                *focus = enabled.then_some(model::RenderFocus {
                    distance_mm,
                    aperture_mm: (distance_mm / 30.).clamp(0.001, 1e6),
                });
            }
            if let Some(f) = focus {
                for (name, value, max) in [
                    ("Focus distance", &mut f.distance_mm, 1e9),
                    ("Aperture", &mut f.aperture_mm, 1e6),
                ] {
                    ui.horizontal(|ui| {
                        let label = ui.label(text(name));
                        ui.add(
                            egui::DragValue::new(value)
                                .range(0.001..=max)
                                .speed(0.1)
                                .suffix(" mm"),
                        )
                        .labelled_by(label.id);
                    });
                }
            }
        }
        panels::xyz(ui, "Camera position (mm)", &mut camera.eye_mm, 1.);
        panels::xyz(ui, "Aim point (mm)", &mut camera.target_mm, 1.);
        ui.separator();

        ui.checkbox(&mut self.config.exclude_aids, text("Hide print aids"));
        if !self.config.parts.is_empty() && ui.button(text("Include all visible parts")).clicked() {
            self.config.parts.clear();
        }
    }
}

pub(super) fn camera_name(doc: &Document) -> String {
    for i in 1.. {
        let name = format!("{} {i}", text("Camera"));
        if !model::render_scenes(doc).any(|e| e.name == name) {
            return name;
        }
    }
    unreachable!()
}

pub(super) fn orbit(camera: &mut RenderCamera, delta: egui::Vec2, scroll: f32) {
    let [x, y, z]: [f64; 3] = std::array::from_fn(|i| camera.eye_mm[i] - camera.target_mm[i]);
    let radius = (x * x + y * y + z * z).sqrt().max(0.01);
    let factor = (-f64::from(scroll) * 0.002).clamp(-1., 1.).portable_exp();
    let radius_new = match &mut camera.projection {
        Projection::Perspective { .. } => (radius * factor).clamp(0.01, 1e9),
        Projection::Orthographic { height_mm } => {
            *height_mm = (*height_mm * factor).clamp(0.001, 1e9);
            radius
        }
    };
    let (s, c) = (y.portable_atan2(x) - f64::from(delta.x) * 0.008).portable_sin_cos();
    let (v, h) = ((z / radius).clamp(-1., 1.).portable_asin() + f64::from(delta.y) * 0.008)
        .clamp(-1.56, 1.56)
        .portable_sin_cos();
    camera.eye_mm =
        std::array::from_fn(|i| camera.target_mm[i] + radius_new * [c * h, s * h, v][i]);
}

impl Studio {
    fn camera_list(&mut self, ui: &mut egui::Ui) {
        let options = &mut self.config.studio;
        let mut switch = None;
        ui.horizontal(|ui| {
            ui.strong(text("Cameras"));
            if ui
                .add_enabled(
                    options.other_cameras.len() < 63,
                    egui::Button::new(text("Add camera")),
                )
                .clicked()
            {
                if options.camera_name.is_empty() {
                    options.camera_name = text("Main camera").to_owned();
                }
                let name = (1..)
                    .map(|i| format!("{} {i}", text("View")))
                    .find(|n| {
                        n != &options.camera_name
                            && !options.other_cameras.iter().any(|c| &c.name == n)
                    })
                    .unwrap();
                switch = Some(options.other_cameras.len());
                options.other_cameras.push(model::NamedCamera {
                    name,
                    camera: self.config.camera,
                    focus: options.focus,
                });
            }
        });
        if options.other_cameras.is_empty() {
            return;
        }
        let mut order: Vec<_> = options
            .other_cameras
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.as_str(), Some(i)))
            .collect();
        order.push((&options.camera_name, None));
        order.sort_by_key(|row| row.0);
        egui::ScrollArea::vertical()
            .id_salt("camera-list")
            .max_height(90.)
            .show(ui, |ui| {
                for (name, i) in order {
                    if ui.selectable_label(i.is_none(), name).clicked() {
                        switch = i
                    }
                }
            });
        if let Some(i) = switch {
            let other = &mut options.other_cameras[i];
            std::mem::swap(&mut other.camera, &mut self.config.camera);
            std::mem::swap(&mut other.name, &mut options.camera_name);
            std::mem::swap(&mut other.focus, &mut options.focus);
            self.pick = Pick::Part;
        }
        let label = ui.label(text("Camera name"));
        ui.add(controls::inspector_text_edit(&mut options.camera_name))
            .labelled_by(label.id);
    }

    pub(super) fn background(&mut self, ui: &mut egui::Ui) {
        use model::RenderBackground::*;
        let background = &mut self.config.studio.background;
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(matches!(background, Solid), text("Solid"))
                .clicked()
            {
                *background = Solid;
            }
            if ui
                .selectable_label(matches!(background, Gradient { .. }), text("Gradient"))
                .clicked()
                && !matches!(background, Gradient { .. })
            {
                *background = Gradient {
                    bottom_rgb: [92, 110, 134],
                };
            }
            if ui
                .selectable_label(matches!(background, Studio { .. }), text("Studio"))
                .clicked()
                && !matches!(background, Studio { .. })
            {
                *background = Studio {
                    floor_rgb: [155, 161, 170],
                };
            }
        });
        ui.label(text(match background {
            Solid => "Color",
            Gradient { .. } => "Top color",
            Studio { .. } => "Wall color",
        }));
        crate::materials::edit_color(ui, &mut self.config.background_rgb);
        match background {
            Gradient { bottom_rgb } => {
                ui.label(text("Bottom color"));
                ui.push_id("bottom", |ui| crate::materials::edit_color(ui, bottom_rgb));
            }
            Studio { floor_rgb } => {
                ui.label(text("Floor color"));
                ui.push_id("floor", |ui| crate::materials::edit_color(ui, floor_rgb));
            }
            Solid => {}
        }
    }
}

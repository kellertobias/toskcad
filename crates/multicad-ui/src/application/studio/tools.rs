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
        ui.add(
            egui::TextEdit::singleline(&mut self.name)
                .hint_text(text("Camera name"))
                .desired_width(f32::INFINITY),
        );
        let mut save = false;
        let mut new = false;
        ui.columns(2, |cols| {
            save = cols[0]
                .add_enabled(
                    (self.selected.is_none() || dirty) && self.draft.is_none(),
                    egui::Button::new(text("Save camera"))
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
        panels::xyz(ui, "Camera position (mm)", &mut camera.eye_mm, 1.);
        panels::xyz(ui, "Aim point (mm)", &mut camera.target_mm, 1.);
        ui.separator();
        ui.label(text("Background"));
        crate::materials::edit_color(ui, &mut self.config.background_rgb);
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

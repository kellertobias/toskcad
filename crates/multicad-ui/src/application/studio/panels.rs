use super::*;
use crate::numeric_field::NumericField;
use multicad_core::commands::SessionStamp;

pub(super) fn xyz(ui: &mut egui::Ui, label: &'static str, v: &mut [f64; 3], speed: f64) {
    let caption = ui.label(text(label));
    ui.push_id(label, |ui| {
        ui.columns(3, |cols| {
            for ((ui, value), axis) in cols.iter_mut().zip(v).zip(["X", "Y", "Z"]) {
                let size = egui::vec2(controls::inspector_width(ui), 24.);
                let response = ui.add_sized(
                    size,
                    egui::DragValue::new(value)
                        .speed(speed)
                        .prefix(format!("{axis} "))
                        .range(-1e9..=1e9),
                );
                response
                    .labelled_by(caption.id)
                    .on_hover_text(format!("{} · {axis}", text(label)));
            }
        });
    });
}

fn next_name(lights: &[RenderLight], base: &str) -> String {
    let mut name = base.to_owned();
    let mut n = 2;
    while lights.iter().any(|light| light.name() == name) {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

impl Studio {
    pub(super) fn lights(&mut self, ui: &mut egui::Ui) {
        let lights = &mut self.config.lights;
        let room = lights.len() < model::MAX_RENDER_LIGHTS;
        let size = self.size.max(1.);
        ui.strong(text("Add light"));
        ui.columns(2, |cols| {
            if controls::inspector_action(&mut cols[0], text("Add sun"), room).clicked() {
                self.light = lights.len();
                self.pick = Pick::Part;
                lights.push(RenderLight::Sun {
                    name: next_name(lights, text("Sun")),
                    direction: [0.6, -0.5, -1.],
                    strength_w_m2: 2.,
                    color_rgb: [255; 3],
                });
            }
            if controls::inspector_action(&mut cols[1], text("Add point light"), room).clicked() {
                self.light = lights.len();
                self.pick = Pick::Part;
                // Start above and in front of the subject. Scaling power with
                // distance squared keeps both small parts and rooms readable.
                let target = self.config.camera.target_mm;
                lights.push(RenderLight::Point {
                    name: next_name(lights, text("Point light")),
                    position_mm: std::array::from_fn(|i| target[i] + size * [-0.45, -0.5, 0.7][i]),
                    power_w: (40. * (size / 1000.).powi(2)).clamp(0.001, 1e9),
                    color_rgb: [255; 3],
                });
            }
        });
        if lights.is_empty() {
            ui.small(text(
                "Add a sun for even lighting or a point light for a local highlight.",
            ));
            return;
        }
        self.light = self.light.min(lights.len() - 1);
        let before = self.light;
        egui::ScrollArea::vertical()
            .id_salt("lights-list")
            .max_height(110.)
            .show(ui, |ui| {
                for (i, light) in lights.iter().enumerate() {
                    let kind = match light {
                        RenderLight::Sun { .. } => text("Sun"),
                        RenderLight::Point { .. } => text("Point light"),
                    };
                    let row = if light.name() == kind {
                        kind.to_owned()
                    } else {
                        format!("{} · {kind}", light.name())
                    };
                    ui.selectable_value(&mut self.light, i, row);
                }
            });
        if before != self.light {
            self.pick = Pick::Part;
        }
        ui.push_id(("studio-light", self.light), |ui| {
            let light = &mut lights[self.light];
            ui.strong(text(match light {
                RenderLight::Sun { .. } => "Sun",
                RenderLight::Point { .. } => "Point light",
            }));
            let (name, color) = match light {
                RenderLight::Sun {
                    name, color_rgb, ..
                }
                | RenderLight::Point {
                    name, color_rgb, ..
                } => (name, color_rgb),
            };
            let label = ui.label(text("Name"));
            ui.add(
                controls::inspector_text_edit(name)
                    .desired_width(controls::inspector_width(ui))
                    .char_limit(256),
            )
            .labelled_by(label.id);
            ui.label(text("Color"));
            crate::materials::edit_color(ui, color);
            let action = match light {
                RenderLight::Sun {
                    direction,
                    strength_w_m2,
                    ..
                } => {
                    NumericField::new(text("Strength"), "W/m²").value(ui, strength_w_m2, 0. ..=1e6);
                    xyz(ui, "Direction", direction, 0.01);
                    "Aim sun"
                }
                RenderLight::Point {
                    position_mm,
                    power_w,
                    ..
                } => {
                    NumericField::new(text("Power"), "W").value(ui, power_w, 0. ..=1e9);
                    xyz(ui, "Position (mm)", position_mm, size / 500.);
                    "Place light"
                }
            };
            let picking = self.pick == Pick::Light;
            if controls::inspector_action(
                ui,
                text(if picking { "Cancel placement" } else { action }),
                true,
            )
            .clicked()
            {
                self.pick = if picking { Pick::Part } else { Pick::Light };
            }
            if self.pick == Pick::Light {
                ui.small(text("Click a point in the preview."));
            }
        });
        ui.separator();
        if controls::inspector_action(ui, text("Remove light"), true).clicked() {
            lights.remove(self.light);
            self.light = self.light.min(lights.len().saturating_sub(1));
            self.pick = Pick::Part;
        }
    }

    pub(super) fn surface(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        scene: Option<&Scene>,
    ) -> Result<(), String> {
        let doc = session.document();
        if let Some((id, _)) = self.draft {
            self.part = Some(id);
        }
        let name = self
            .part
            .and_then(|id| doc.get(id))
            .map_or(text("Choose a part"), |p| p.name.as_str());
        let label = ui.label(text("Part"));
        ui.add_enabled_ui(self.draft.is_none(), |ui| {
            controls::inspector_combo(ui, "studio-part")
                .selected_text(name)
                .show_ui(ui, |ui| {
                    let mut parts: Vec<_> = doc
                        .entities()
                        .filter(|e| {
                            matches!(e.data, EntityData::Part { .. })
                                && (self.config.parts.is_empty()
                                    || self.config.parts.contains(&e.id))
                                && (!self.config.exclude_aids
                                    || model::aid_feature(doc, e.id).is_none())
                        })
                        .collect();
                    parts.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
                    for part in parts {
                        if ui
                            .selectable_value(&mut self.part, Some(part.id), &part.name)
                            .clicked()
                        {
                            self.face = None;
                            self.pick = Pick::Part;
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
        let Some(part) = self.part else {
            ui.small(text("Choose a part here or click it in the preview."));
            return Ok(());
        };
        // Resolving manufacturing metadata scans the catalog. Only repeat
        // that lookup after the selection or the source revision changes.
        let key = ui.make_persistent_id("studio-original-surface");
        let stamp = session.stamp();
        let cached = ui.data(|d| d.get_temp::<(SessionStamp, EntityId, Appearance)>(key));
        let saved = match cached {
            Some((rev, id, a)) if rev == stamp && id == part => a,
            _ => {
                let a = materials::resolve(doc, part)
                    .map_err(|e| e.to_string())?
                    .appearance;
                ui.data_mut(|d| d.insert_temp(key, (stamp, part, a.clone())));
                a
            }
        };
        if let Some(scene) = scene {
            self.face_list(ui, doc, scene, part);
        }
        let saved = self
            .face
            .as_ref()
            .and_then(|(owner, face)| {
                self.config
                    .studio
                    .finishes
                    .iter()
                    .find(|f| f.matches(*owner, face))
            })
            .map_or(saved, |f| f.appearance.clone());
        let mut current = self
            .draft
            .as_ref()
            .map_or_else(|| saved.clone(), |(_, a)| a.clone());
        self.library(ui, doc, &mut current);
        ui.push_id(("studio-surface", part), |ui| {
            ui.label(text("Color"));
            let [r, g, b, alpha] = current.color_rgba;
            let mut rgb = [r, g, b];
            crate::materials::edit_color(ui, &mut rgb);
            let mut opacity = f64::from(alpha) / 255.;
            for (name, value) in [
                ("Opacity", &mut opacity),
                ("Roughness", &mut current.roughness),
                ("Metallic", &mut current.metallic),
            ] {
                let label = ui.label(text(name));
                ui.spacing_mut().slider_width = (controls::inspector_width(ui) - 65.).max(40.);
                ui.add(egui::Slider::new(value, 0. ..=1.).max_decimals(3))
                    .labelled_by(label.id);
            }
            current.color_rgba = [rgb[0], rgb[1], rgb[2], (opacity * 255.).round() as u8];
        });
        self.draft = (current != saved).then(|| (part, current.clone()));
        ui.small(text(if self.face.is_some() {
            "Save scene to keep face finishes."
        } else {
            "Changes apply to every occurrence of this part."
        }));
        let dirty = self.draft.is_some();
        let apply = ui.columns(2, |cols| {
            let apply = controls::inspector_action(&mut cols[0], text("Apply"), dirty).clicked();
            if controls::inspector_action(&mut cols[1], text("Revert"), dirty).clicked() {
                self.draft = None;
            }
            apply
        });
        self.save_finish(ui, session, &current)?;
        if apply {
            if let Some((owner, intent)) = &self.face {
                finishes::set_face(&mut self.config, *owner, intent, current);
                self.draft = None;
                return Ok(());
            }
            let edit = materials::prepare_render_appearance(
                session,
                session.revision(),
                Actor::local(Channel::Ui),
                part,
                &current,
            )
            .map_err(|e| e.to_string())?;
            session.commit(edit).map_err(|e| e.to_string())?;
            self.draft = None;
        }
        Ok(())
    }
}

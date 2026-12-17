//! Reusable appearance presets and scene-local face overrides.
use super::*;
use multicad_core::{
    materials::LibraryDefinition,
    references::{self, GeometryIntent, Resolution, TopologyKind},
};

fn presets(doc: &Document) -> Vec<(String, Appearance)> {
    let mut list = Vec::new();
    for (name, color_rgba, roughness, metallic) in [
        ("Matte white", [237, 237, 232, 255], 0.88, 0.),
        ("Glossy black", [26, 27, 32, 255], 0.15, 0.),
        ("Satin blue", [34, 112, 185, 255], 0.38, 0.),
        ("Brick red", [175, 62, 47, 255], 0.7, 0.),
        ("Steel", [156, 165, 171, 255], 0.32, 0.93),
        ("Polished brass", [221, 172, 78, 255], 0.14, 1.),
        ("Aluminium", [211, 217, 221, 255], 0.48, 0.94),
        ("Copper", [199, 112, 74, 255], 0.24, 1.),
        ("Clear glass", [192, 229, 242, 65], 0.08, 0.),
        ("Frosted glass", [215, 232, 242, 160], 0.73, 0.),
        ("Warm oak", [173, 124, 77, 255], 0.55, 0.),
        ("Rubber", [34, 34, 32, 255], 0.94, 0.),
    ] {
        list.push((
            text(name).to_owned(),
            Appearance {
                color_rgba,
                roughness,
                metallic,
            },
        ));
    }
    for e in doc.entities() {
        if let Ok(Some(LibraryDefinition::Appearance(a))) = materials::read(e) {
            list.push((e.name.clone(), a));
        }
    }
    list
}

pub(super) fn set_face(
    config: &mut RenderScene,
    owner: EntityId,
    intent: &GeometryIntent,
    appearance: Appearance,
) {
    let finishes = &mut config.studio.finishes;
    if let Some(f) = finishes.iter_mut().find(|f| f.matches(owner, intent)) {
        f.appearance = appearance;
    } else {
        finishes.push(model::FaceFinish {
            owner,
            intent: intent.clone(),
            appearance,
        });
    }
}

impl Studio {
    pub(super) fn face_list(
        &mut self,
        ui: &mut egui::Ui,
        doc: &Document,
        scene: &Scene,
        part: EntityId,
    ) {
        let Some(owner) = self.face.as_ref().map(|(id, _)| *id).or_else(|| {
            scene
                .instances()
                .iter()
                .find(|i| part_id(doc, i.id) == Some(part))
                .map(|i| i.id)
        }) else {
            return;
        };
        let Some(snapshot) = scene.topology_snapshot(owner) else {
            return;
        };
        let active = self.face.as_ref().and_then(|(_, intent)| {
            match references::resolve(intent, &snapshot, snapshot.revision) {
                Resolution::Resolved { key, .. } => Some(key),
                _ => None,
            }
        });
        let name = |n: u32| format!("{} {}", text("Face"), n + 1);
        ui.add_enabled_ui(self.draft.is_none(), |ui| {
            controls::inspector_combo(ui, "render-face")
                .selected_text(
                    active.map_or_else(|| text("Whole part").to_owned(), |k| name(k.ordinal)),
                )
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(self.face.is_none(), text("Whole part"))
                        .clicked()
                    {
                        self.face = None;
                    }
                    for e in snapshot
                        .elements
                        .iter()
                        .filter(|e| e.key.kind == TopologyKind::Face)
                    {
                        if ui
                            .selectable_label(active == Some(e.key), name(e.key.ordinal))
                            .clicked()
                        {
                            match GeometryIntent::capture(&snapshot, e.key) {
                                Ok(intent) => self.face = Some((owner, intent)),
                                Err(error) => self.error = Some(error),
                            }
                        }
                    }
                });
        });
    }

    pub(super) fn library(&mut self, ui: &mut egui::Ui, doc: &Document, current: &mut Appearance) {
        ui.label(text("Render materials"));
        let list = presets(doc);
        egui::ScrollArea::vertical()
            .id_salt("render-library")
            .max_height(105.)
            .show(ui, |ui| {
                for (name, a) in list {
                    ui.horizontal(|ui| {
                        let [r, g, b, _] = a.color_rgba;
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(16., 16.), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, 3., Color32::from_rgb(r, g, b));
                        if ui.selectable_label(*current == a, name).clicked() {
                            *current = a;
                        }
                    });
                }
            });
    }

    pub(super) fn save_finish(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        current: &Appearance,
    ) -> Result<(), String> {
        ui.add(controls::inspector_text_edit(&mut self.preset_name).hint_text(text("Finish name")));
        let name = self.preset_name.trim();
        if controls::inspector_action(ui, text("Save finish"), !name.is_empty()).clicked() {
            let entity = LibraryDefinition::Appearance(current.clone())
                .entity(EntityId::new(), name)
                .map_err(|e| e.to_string())?;
            let edit = materials::prepare_library(
                session,
                session.revision(),
                Actor::local(Channel::Ui),
                &[entity],
            )
            .map_err(|e| e.to_string())?;
            session.commit(edit).map_err(|e| e.to_string())?;
            self.preset_name.clear();
        }
        Ok(())
    }
}

use super::*;
use crate::{architecture_navigation::Category, modeling::ModelingTool};
use multicad_core::{
    equipment::{Category as EquipmentCategory, Kind},
    plants::PlantKind,
};

pub(super) struct EquipmentCatalog {
    category: EquipmentCategory,
    search: String,
}

impl Default for EquipmentCatalog {
    fn default() -> Self {
        Self {
            category: EquipmentCategory::Appliances,
            search: String::new(),
        }
    }
}

impl Application {
    pub(super) fn show_equipment_catalog(&mut self, ctx: &egui::Context) {
        let Some(mut catalog) = self.current_mut().equipment_catalog.take() else {
            return;
        };
        let mut selected = None;
        let entries = &self.library.entries;
        let thumbnails = &mut self.library.textures;
        let modal = controls::modal(ctx, "equipment-catalog", "Equipment catalog", |ui| {
            ui.add(
                egui::TextEdit::singleline(&mut catalog.search)
                    .hint_text(crate::localization::text("Search equipment"))
                    .desired_width(ui.available_width())
                    .id(egui::Id::new("equipment-catalog-query")),
            );
            ui.horizontal_wrapped(|ui| {
                for category in EquipmentCategory::ALL {
                    if ui
                        .selectable_value(
                            &mut catalog.category,
                            category,
                            crate::localization::text(category.label()),
                        )
                        .changed()
                    {
                        catalog.search.clear();
                    }
                }
            });
            let query = catalog.search.trim().to_lowercase();
            egui::ScrollArea::vertical()
                .id_salt((
                    "equipment-catalog-results",
                    catalog.category.label(),
                    &query,
                ))
                .max_height((ctx.content_rect().height() - 230.).clamp(128., 390.))
                .show(ui, |ui| {
                    let mut found = false;
                    for kind in Kind::ALL {
                        let preset = kind.preset();
                        let label = crate::localization::text(
                            crate::architecture_navigation::equipment_label(kind),
                        );
                        let included = if query.is_empty() {
                            preset.category == catalog.category
                        } else {
                            label.to_lowercase().contains(&query)
                                || preset.name.to_lowercase().contains(&query)
                                || kind.search_terms().contains(&query)
                        };
                        if !included {
                            continue;
                        }
                        found = true;
                        let preview = entries
                            .iter()
                            .find(|entry| {
                                entry.origin == crate::library::LibraryOrigin::Bundled
                                    && entry.name == preset.name
                            })
                            .and_then(|entry| entry.preview.as_ref());
                        ui.horizontal(|ui| {
                            if let Some(preview) = preview {
                                let thumbnail = ui.scope(|ui| {
                                    thumbnails.show(ui, Some(preview), egui::vec2(78., 52.), label);
                                });
                                if thumbnail.response.interact(egui::Sense::click()).clicked() {
                                    selected = Some(kind);
                                }
                            }
                            if ui
                                .add_sized([ui.available_width(), 52.], egui::Button::new(label))
                                .clicked()
                            {
                                selected = Some(kind);
                            }
                        });
                    }
                    if !found {
                        ui.label(crate::localization::text("No matching equipment"));
                    }
                });
            ui.separator();
            ui.button(crate::localization::text("Cancel")).clicked()
        });
        if let Some(kind) = selected {
            self.execute(Command::EquipmentPreset(kind), &[], Channel::Ui);
        } else if !modal.inner && !modal.should_close() {
            self.current_mut().equipment_catalog = Some(catalog);
        }
    }

    pub(super) fn show_planting_catalog(&mut self, ctx: &egui::Context) {
        if !std::mem::take(&mut self.current_mut().planting_catalog) {
            return;
        }
        let mut selected = None;
        let modal = controls::modal(ctx, "planting-catalog", "Planting catalog", |ui| {
            for (kind, label) in [
                (PlantKind::Tree, "Generic tree"),
                (PlantKind::Shrub, "Generic shrub"),
            ] {
                if ui
                    .add_sized(
                        [ui.available_width(), 52.],
                        egui::Button::new(crate::localization::text(label)),
                    )
                    .clicked()
                {
                    selected = Some(kind);
                }
            }
            ui.separator();
            ui.button(crate::localization::text("Cancel")).clicked()
        });
        if let Some(kind) = selected {
            self.execute(Command::PlantPreset(kind), &[], Channel::Ui);
        } else if !modal.inner && !modal.should_close() {
            self.current_mut().planting_catalog = true;
        }
    }

    pub(super) fn active_architecture_category(&self) -> Option<Category> {
        (self.mode == Mode::Model
            && self
                .registry
                .workspace(self.mode)
                .tabs
                .get(self.tab)
                .is_some_and(|tab| tab.title == "Architecture"))
        .then_some(self.current().architecture_category)
        .flatten()
    }
    pub(super) fn architecture_category_tabs(
        &self,
        ui: &mut egui::Ui,
        category: Category,
        colors: TabColors,
    ) -> Option<Command> {
        let mut action = controls::tab_with_icon(
            ui,
            Some(Icon::Back),
            crate::localization::text("Architecture"),
            false,
            colors,
        )
        .on_hover_text(crate::localization::text(
            "Return to Architecture tools and the full Model tab row",
        ))
        .clicked()
        .then_some(Command::ArchitectureParent);
        for entry in Category::ALL {
            let selected = entry == category;
            if controls::tab_with_icon(
                ui,
                Some(entry.icon()),
                crate::localization::text(entry.label()),
                selected,
                colors,
            )
            .clicked()
                && !selected
            {
                action = Some(Command::ArchitectureCategory(entry));
            }
        }
        action
    }

    pub(super) fn cycle_architecture_category(&mut self, category: Category, forward: bool) {
        let command = category
            .adjacent(forward)
            .map_or(Command::ArchitectureParent, Command::ArchitectureCategory);
        self.execute(command, &[], Channel::Ui);
    }

    pub(super) fn navigate_architecture(
        &mut self,
        category: Option<Category>,
    ) -> Result<(), String> {
        if self.welcome || self.mode != Mode::Model {
            return Err("Open Model before browsing Architecture tools".into());
        }
        let tab = self
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
            .ok_or("Architecture is unavailable")?;
        self.tab = tab;
        self.current_mut().architecture_category = category;
        self.cancel_pending_view_restore();
        let label = crate::localization::text(category.map_or("Architecture", Category::label));
        let template = if self.current().sketch.model_interaction_active() {
            "{tool} tools · the current operation remains open in the Inspector"
        } else {
            "{tool} tools · choose a tool to begin"
        };
        self.message = crate::localization::message(template, &[("tool", label)]);
        Ok(())
    }
    pub(super) fn route_architecture_tool(
        &mut self,
        tool: ModelingTool,
        preset: Option<multicad_core::equipment::Kind>,
    ) {
        let category = if let Some(kind) = preset {
            Some(
                self.current()
                    .architecture_category
                    .filter(|category| category.contains(kind))
                    .unwrap_or_else(|| Category::for_equipment(kind)),
            )
        } else {
            match tool {
                ModelingTool::Cabinet | ModelingTool::Panel | ModelingTool::WoodBox => {
                    if self.registry.workspace(Mode::Model).tabs[self.tab].title != "Architecture" {
                        return;
                    }
                    Some(Category::Furniture)
                }
                ModelingTool::Plant | ModelingTool::Fence => Some(Category::Landscaping),
                tool if tool.is_architecture() => None,
                _ => return,
            }
        };
        if let Some(tab) = self
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
        {
            self.tab = tab;
            self.current_mut().architecture_category = category;
        }
    }
}

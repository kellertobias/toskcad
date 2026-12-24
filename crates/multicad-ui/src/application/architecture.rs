use super::*;
use crate::{
    architecture_navigation::Category,
    library::{PROJECT_CARD_GAP, PreviewTextures, project_card_frame, project_card_preview},
    modeling::ModelingTool,
};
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

fn category_label(category: EquipmentCategory) -> &'static str {
    crate::localization::text(match category {
        EquipmentCategory::Sanitary => "Bath & kitchen",
        _ => category.label(),
    })
}

fn equipment_card(
    ui: &mut egui::Ui,
    thumbnails: &mut PreviewTextures,
    preview: Option<&multicad_core::project_file::info::PreviewImage>,
    kind: Kind,
    label: &str,
    thumbnail: egui::Vec2,
    caption: (std::sync::Arc<egui::Galley>, f32),
) -> bool {
    let frame = project_card_frame()
        .show(ui, |ui| {
            ui.set_width(thumbnail.x);
            ui.spacing_mut().item_spacing.y = 5.;
            if let Some(preview) = preview {
                thumbnails.show_framed(ui, Some(preview), thumbnail, label);
            } else {
                let (rect, _) = ui.allocate_exact_size(thumbnail, egui::Sense::hover());
                if ui.is_rect_visible(rect) {
                    ui.painter().rect_filled(rect, 0, crate::theme::PANEL);
                    crate::icons::paint_glyph(
                        ui,
                        crate::architecture_navigation::equipment_artwork(kind),
                        rect.center(),
                        ui.visuals().text_color(),
                        rect.height() * 0.66,
                    );
                }
            }
            let (galley, height) = caption;
            let (rect, _) =
                ui.allocate_exact_size(egui::vec2(thumbnail.x, height), egui::Sense::hover());
            ui.painter()
                .galley(rect.left_top(), galley, ui.visuals().text_color());
        })
        .response;
    let response = ui.interact(
        frame.rect,
        ui.make_persistent_id("equipment-card"),
        egui::Sense::click(),
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_stroke(
            response.rect,
            5,
            egui::Stroke::new(1., egui::Color32::from_rgb(103, 150, 207)),
            egui::StrokeKind::Inside,
        );
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.clicked()
}

impl Application {
    pub(super) fn show_equipment_catalog(&mut self, ctx: &egui::Context) {
        let Some(mut catalog) = self.current_mut().equipment_catalog.take() else {
            return;
        };
        let mut selected = None;
        let entries = &self.library.entries;
        let thumbnails = &mut self.library.textures;
        let width = (ctx.content_rect().width() * 0.62).clamp(240., 800.);
        let modal = controls::modal_with_width(
            ctx,
            "equipment-catalog",
            "Equipment catalog",
            width,
            |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut catalog.search)
                        .hint_text(crate::localization::text("Search equipment"))
                        .desired_width(ui.available_width())
                        .id(egui::Id::new("equipment-catalog-query")),
                );
                let searching = !catalog.search.trim().is_empty();
                ui.horizontal_wrapped(|ui| {
                    for category in EquipmentCategory::ALL {
                        if ui
                            .selectable_label(
                                !searching && category == catalog.category,
                                category_label(category),
                            )
                            .clicked()
                        {
                            catalog.category = category;
                            catalog.search.clear();
                        }
                    }
                });
                let query = catalog.search.trim().to_lowercase();
                let presets: Vec<_> = Kind::ALL
                    .into_iter()
                    .filter_map(|kind| {
                        let preset = kind.preset();
                        let label = crate::localization::text(match preset.category {
                            EquipmentCategory::Furniture | EquipmentCategory::Lifts => preset.name,
                            _ => crate::architecture_navigation::equipment_label(kind),
                        });
                        let included = if query.is_empty() {
                            preset.category == catalog.category
                        } else {
                            let terms = format!(
                                "{label} {} {} {} {} {}",
                                preset.name,
                                crate::architecture_navigation::equipment_label(kind),
                                category_label(preset.category),
                                crate::localization::text(preset.category.label()),
                                kind.search_terms(),
                            )
                            .to_lowercase();
                            query.split_whitespace().all(|word| terms.contains(word))
                        };
                        included.then_some((kind, preset.name, label))
                    })
                    .collect();
                egui::ScrollArea::vertical()
                    .id_salt((
                        "equipment-catalog-results",
                        catalog.category.label(),
                        &query,
                    ))
                    .max_height((ctx.content_rect().height() - 230.).clamp(128., 390.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if presets.is_empty() {
                            ui.label(crate::localization::text("No matching equipment"));
                            return;
                        }
                        let gap = PROJECT_CARD_GAP;
                        let width = ui.available_width();
                        let columns = (((width + gap) / (168. + gap)).floor() as usize).max(1);
                        let thumbnail = project_card_preview(
                            (width - gap * (columns - 1) as f32) / columns as f32,
                        );
                        ui.spacing_mut().item_spacing = egui::Vec2::splat(gap);
                        for row in presets.chunks(columns) {
                            let captions: Vec<_> = row
                                .iter()
                                .map(|&(_, _, label)| {
                                    ui.painter().layout(
                                        label.into(),
                                        egui::TextStyle::Button.resolve(ui.style()),
                                        ui.visuals().text_color(),
                                        thumbnail.x,
                                    )
                                })
                                .collect();
                            let height = captions
                                .iter()
                                .map(|galley| galley.size().y)
                                .fold(0., f32::max);
                            ui.horizontal(|ui| {
                                for (&(kind, name, label), caption) in row.iter().zip(captions) {
                                    let preview = entries
                                        .iter()
                                        .find(|entry| {
                                            entry.origin == crate::library::LibraryOrigin::Bundled
                                                && entry.name == name
                                        })
                                        .and_then(|entry| entry.preview.as_ref());
                                    let card = ui.scope_builder(
                                        egui::UiBuilder::new()
                                            .id_salt(name)
                                            .layout(egui::Layout::top_down(egui::Align::Min)),
                                        |ui| {
                                            equipment_card(
                                                ui,
                                                thumbnails,
                                                preview,
                                                kind,
                                                label,
                                                thumbnail,
                                                (caption, height),
                                            )
                                        },
                                    );
                                    if card.inner {
                                        selected = Some(kind);
                                    }
                                }
                            });
                        }
                    });
                ui.separator();
                ui.button(crate::localization::text("Cancel")).clicked()
            },
        );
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

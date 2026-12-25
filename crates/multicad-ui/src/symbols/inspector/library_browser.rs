//! Scrollable grid for bundled, listed, loaded, and embedded definitions.
use super::{
    Catalogue, Form, Next, SymbolAction, definition_input_summary, focus_button, summary_details,
    transition,
};
use crate::{
    egui,
    icons::{self, Icon},
    library::{
        CatalogueStatus,
        facets::{CatalogFilters, SearchQuery},
    },
};
use multicad_core::{commands::Session, document::EntityId, symbols};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum LibraryItem {
    Loaded(usize),
    Embedded(usize),
    Installed(usize),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Category {
    #[default]
    All,
    Projects,
    Symbols,
    Hardware,
}
impl Category {
    const ALL: [Self; 4] = [Self::All, Self::Projects, Self::Symbols, Self::Hardware];

    fn label(self) -> &'static str {
        crate::localization::text(match self {
            Self::All => "All categories",
            Self::Projects => "Projects",
            Self::Symbols => "Symbols",
            Self::Hardware => "Hardware",
        })
    }
}

#[derive(Default)]
pub(in crate::symbols) struct LibraryBrowser {
    selected: Option<LibraryItem>,
    focused_search: bool,
    filter: String,
    category: Category,
    tag: Option<String>,
    facets: Option<CatalogFilters>,
    results: Vec<LibraryItem>,
    scroll_to_top: bool,
    revision: u64,
}

impl LibraryBrowser {
    pub(in crate::symbols) fn hardware() -> Self {
        Self {
            category: Category::Hardware,
            ..Self::default()
        }
    }

    pub(in crate::symbols) fn hardware_only(&self) -> bool {
        self.category == Category::Hardware
    }

    pub(in crate::symbols) fn reset_catalogue(&mut self) {
        self.selected = None;
        self.facets = None;
        self.scroll_to_top = true;
        self.bump_revision();
    }

    pub(in crate::symbols) fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn update_results(&mut self, catalogue: &Catalogue<'_>, query: &SearchQuery) {
        let facets = catalogue.installed.facets();
        if self.facets.as_ref() == Some(facets) {
            return;
        }
        self.bump_revision();
        self.results.clear();
        self.results
            .extend(
                catalogue
                    .library_search
                    .iter()
                    .enumerate()
                    .filter_map(|(index, search)| {
                        search
                            .matches(query, facets)
                            .then_some(LibraryItem::Loaded(index))
                    }),
            );
        self.results
            .extend(
                catalogue
                    .embedded
                    .iter()
                    .enumerate()
                    .filter_map(|(index, (id, _))| {
                        catalogue.embedded_search[id]
                            .matches(query, facets)
                            .then_some(LibraryItem::Embedded(index))
                    }),
            );
        self.results.extend(
            catalogue
                .installed
                .matching(query)
                .map(LibraryItem::Installed),
        );
        let selected_tag = self.tag.as_ref().map(|tag| tag.to_lowercase());
        self.results.retain(|&item| {
            (self.category == Category::All || self.category == catalogue.category(item))
                && selected_tag.as_ref().is_none_or(|tag| {
                    catalogue
                        .tags(item)
                        .iter()
                        .any(|entry_tag| entry_tag.to_lowercase() == *tag)
                })
        });
        self.facets = Some(facets.clone());
        self.selected = self
            .results
            .iter()
            .copied()
            .find(|item| catalogue.tile(*item, query).unavailable.is_none())
            .or_else(|| self.results.first().copied());
        self.scroll_to_top = true;
    }
}

pub(in crate::symbols) struct LibraryFeedback<'a> {
    pub enabled: bool,
    pub can_place_project: bool,
    pub form_error: Option<&'a str>,
    pub catalogue: CatalogueStatus<'a>,
}

enum LibraryAction {
    PlaceLoaded(usize),
    Import(usize),
    PlaceEmbedded(EntityId),
    Update(EntityId),
    Request(SymbolAction),
}

impl LibraryAction {
    fn choose(
        self,
        catalogue: &Catalogue<'_>,
        action: &mut Option<SymbolAction>,
        next: &mut Option<Next>,
    ) {
        *next = match self {
            Self::PlaceLoaded(index) => Some(Next::PlaceLibrary(Box::new(
                catalogue.library[index].clone(),
            ))),
            Self::Import(index) => Some(Next::Import(Box::new(catalogue.library[index].clone()))),
            Self::PlaceEmbedded(id) => Some(Next::Place(id)),
            Self::Update(id) => Some(Next::Update(id)),
            Self::Request(request) => {
                *action = Some(request);
                None
            }
        };
    }
}

struct LibraryTile<'a> {
    name: &'a str,
    source: &'static str,
    unavailable: Option<&'a str>,
    primary: (&'static str, LibraryAction),
    secondary: Option<(&'static str, LibraryAction)>,
}

impl Catalogue<'_> {
    fn category(&self, item: LibraryItem) -> Category {
        match item {
            LibraryItem::Loaded(index) if self.library_search[index].has_hardware() => {
                Category::Hardware
            }
            LibraryItem::Embedded(index)
                if self.embedded_search[&self.embedded[index].0].has_hardware() =>
            {
                Category::Hardware
            }
            LibraryItem::Installed(index) => {
                let entry = self.installed.entry(index);
                if !entry.mechanical_parts.is_empty() {
                    Category::Hardware
                } else if entry.symbol_definitions > 0 {
                    Category::Symbols
                } else {
                    Category::Projects
                }
            }
            _ => Category::Symbols,
        }
    }

    fn tags(&self, item: LibraryItem) -> &[String] {
        match item {
            LibraryItem::Installed(index) => &self.installed.entry(index).tags,
            _ => &[],
        }
    }

    fn tile_id(&self, item: LibraryItem) -> egui::Id {
        match item {
            LibraryItem::Loaded(index) => egui::Id::new(("loaded", self.library_pins[index].0)),
            LibraryItem::Embedded(index) => egui::Id::new(("embedded", self.embedded[index].0)),
            LibraryItem::Installed(index) => {
                egui::Id::new(("installed", self.installed.entry(index).id))
            }
        }
    }

    fn tile(&self, item: LibraryItem, query: &SearchQuery) -> LibraryTile<'_> {
        match item {
            LibraryItem::Loaded(index) => {
                let definition = &self.library[index];
                let pin = self.library_pins[index];
                let mut has_revision = false;
                let embedded = self.embedded.iter().any(|(id, existing)| {
                    if existing.symbol != definition.symbol {
                        return false;
                    }
                    has_revision = true;
                    self.embedded_pins.get(id) == Some(&pin)
                });
                let unavailable = if crate::symbols::architecture::role(definition).is_some() {
                    Some(
                        "Architectural construction needs a path and level. Import explicitly, then Draw wall or Draw fence.",
                    )
                } else if has_revision && !embedded {
                    Some(
                        "Another revision is embedded. Compare and update its pin before placing this revision.",
                    )
                } else {
                    None
                };
                LibraryTile {
                    name: &definition.name,
                    source: "Loaded definition",
                    unavailable,
                    primary: ("Place", LibraryAction::PlaceLoaded(index)),
                    secondary: (!embedded)
                        .then_some(("Import definition", LibraryAction::Import(index))),
                }
            }
            LibraryItem::Embedded(index) => {
                let (id, definition) = &self.embedded[index];
                let primary = match crate::symbols::architecture::role(definition) {
                    Some(role) => (
                        match role {
                            symbols::architecture::ArchitectureRole::Wall => "Draw wall",
                            symbols::architecture::ArchitectureRole::Fence => "Draw fence",
                        },
                        LibraryAction::Request(SymbolAction::DrawConstruction {
                            definition: *id,
                            role,
                        }),
                    ),
                    None => ("Place", LibraryAction::PlaceEmbedded(*id)),
                };
                LibraryTile {
                    name: &definition.name,
                    source: "In this project",
                    unavailable: None,
                    primary,
                    secondary: Some(("Compare update", LibraryAction::Update(*id))),
                }
            }
            LibraryItem::Installed(index) => {
                let entry = self.installed.entry(index);
                let exact = self.installed.facets().active() || query.has_structured_nominal();
                let place = if exact {
                    (
                        "Choose matching definition",
                        SymbolAction::OpenInstalled(entry.path.clone()),
                    )
                } else {
                    (
                        "Place",
                        SymbolAction::OpenInstalledForPlace(entry.path.clone()),
                    )
                };
                LibraryTile {
                    name: &entry.name,
                    source: match entry.origin {
                        crate::library::LibraryOrigin::Bundled => "Included with ToskCAD",
                        crate::library::LibraryOrigin::ListedOriginal => "Listed project",
                    },
                    unavailable: entry.problem.as_deref().or_else(|| (entry.symbol_definitions == 0)
                        .then_some("No reusable definitions. Open this file and use Create symbol before placing it here.")),
                    primary: (place.0, LibraryAction::Request(place.1)),
                    secondary: (!exact).then(|| (
                        "Load definitions",
                        LibraryAction::Request(SymbolAction::OpenInstalled(entry.path.clone())),
                    )),
                }
            }
        }
    }

    fn show_details(
        &self,
        ui: &mut egui::Ui,
        item: LibraryItem,
        query: &SearchQuery,
    ) -> Option<SymbolAction> {
        let tile = self.tile(item, query);
        ui.strong(tile.name);
        if let Some(problem) = tile.unavailable {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(problem),
            );
        }
        match item {
            LibraryItem::Installed(index) => {
                let entry = self.installed.entry(index);
                if !entry.description.is_empty() {
                    ui.label(&entry.description);
                }
                let path = entry.path.to_string_lossy();
                ui.add(egui::Label::new(egui::RichText::new(path.as_ref()).weak()).truncate())
                    .on_hover_text(path);
                self.installed.show_details(ui, index, query);
            }
            LibraryItem::Loaded(index) => {
                summary_details(ui, &self.library[index]);
                crate::symbols::installed::show_cards(
                    ui,
                    &self.library_search[index],
                    query,
                    self.installed.facets(),
                );
            }
            LibraryItem::Embedded(index) => {
                let (id, definition) = &self.embedded[index];
                if focus_button(ui.small_button(crate::localization::text("Save definition…"))) {
                    return Some(SymbolAction::SaveDefinition(*id));
                }
                summary_details(ui, definition);
                crate::symbols::installed::show_cards(
                    ui,
                    &self.embedded_search[id],
                    query,
                    self.installed.facets(),
                );
            }
        }
        None
    }
}

fn library_tile(
    ui: &mut egui::Ui,
    catalogue: &mut Catalogue<'_>,
    item: LibraryItem,
    query: &SearchQuery,
    width: f32,
    selected: &mut Option<LibraryItem>,
) -> Option<LibraryAction> {
    use crate::library::{project_card_frame, project_card_preview};
    let preview = project_card_preview(width);
    let mut choice = None;
    let card = project_card_frame().show(ui, |ui| {
        ui.set_width(preview.x);
        ui.spacing_mut().item_spacing.y = 3.;
        match item {
            LibraryItem::Installed(index) => catalogue.installed.show_preview(ui, index, preview),
            _ => crate::library::paint_preview_placeholder(
                ui,
                preview,
                crate::localization::text("Symbol definition"),
            ),
        }
        let tile = catalogue.tile(item, query);
        let title = ui.add(
            egui::Label::new(egui::RichText::new(tile.name).strong())
                .truncate()
                .sense(egui::Sense::click()),
        );
        let title = if let Some(reason) = tile.unavailable {
            title.on_hover_text(crate::localization::feedback(reason))
        } else {
            title
        };
        if title.clicked() || title.has_focus() {
            *selected = Some(item);
        }
        let tags = catalogue.tags(item);
        let source = crate::localization::text(tile.source);
        let context = if tags.is_empty() {
            source.to_owned()
        } else {
            format!("{source} · {}", tags.join(", "))
        };
        ui.add(egui::Label::new(egui::RichText::new(&context).small().weak()).truncate())
            .on_hover_text(context);
        let summary = match item {
            LibraryItem::Loaded(index) => definition_input_summary(&catalogue.library[index]),
            LibraryItem::Embedded(index) => definition_input_summary(&catalogue.embedded[index].1),
            LibraryItem::Installed(index) => {
                let entry = catalogue.installed.entry(index);
                if tile.unavailable.is_some() {
                    crate::localization::text("Unavailable").into()
                } else if entry.symbol_definitions == 1 {
                    crate::localization::text("1 reusable definition").into()
                } else {
                    crate::localization::localized_format!(
                        "{} reusable definitions",
                        "{} wiederverwendbare Definitionen",
                        entry.symbol_definitions
                    )
                }
            }
        };
        ui.add(egui::Label::new(egui::RichText::new(summary).small()).truncate());
        ui.horizontal(|ui| {
            let place = ui.add_enabled(
                tile.unavailable.is_none(),
                egui::Button::new(crate::localization::text(tile.primary.0)),
            );
            if focus_button(place) {
                choice = Some(tile.primary.1);
            }
            if let Some((label, action)) = tile.secondary
                && focus_button(ui.add_enabled(
                    tile.unavailable.is_none() || matches!(item, LibraryItem::Loaded(_)),
                    egui::Button::new(crate::localization::text(label)),
                ))
            {
                choice = Some(action);
            }
        });
    });
    if *selected == Some(item) {
        ui.painter().rect_stroke(
            card.response.rect,
            5,
            egui::Stroke::new(1., egui::Color32::from_rgb(103, 150, 207)),
            egui::StrokeKind::Inside,
        );
    }
    choice
}

pub(in crate::symbols) fn show_library(
    form: &mut Form,
    browser: &mut LibraryBrowser,
    ui: &mut egui::Ui,
    session: &Session,
    mut catalogue: Catalogue<'_>,
    feedback: LibraryFeedback<'_>,
) -> (Option<SymbolAction>, Option<String>, bool) {
    use crate::library::{
        PROJECT_CARD_GAP, PROJECT_CARD_PADDING, project_card_columns, project_card_preview,
    };
    let close = ui
        .horizontal(|ui| {
            ui.heading(crate::localization::text("Library"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                icons::compact_button(ui, Icon::Close, "Close").clicked()
            })
            .inner
        })
        .inner;
    if close {
        return (None, None, true);
    }
    let mut action = None;
    let mut next = None;
    let enabled = feedback.enabled;
    let control_size = egui::vec2(144., 30.);
    let content_height = ui
        .text_style_height(&egui::TextStyle::Button)
        .max(ui.spacing().icon_width);
    ui.spacing_mut().button_padding.y = ((control_size.y - content_height) / 2.).max(0.);
    ui.spacing_mut().interact_size.y = control_size.y;
    let search_id = ui.make_persistent_id("library-search");
    ui.add_enabled_ui(enabled, |ui| {
        let search = ui.add(
            crate::controls::inspector_text_edit(&mut form.filter)
                .id(search_id)
                .margin(egui::Margin::symmetric(10, 4))
                .hint_text(crate::localization::text(
                    "Search by name, tag, size, or M3",
                ))
                .desired_width(f32::INFINITY)
                .min_size(egui::vec2(0., 36.)),
        );
        ui.ctx().accesskit_node_builder(search.id, |node| {
            node.set_role(egui::accesskit::Role::SearchInput);
            node.set_label(crate::localization::text("Search Library"));
        });
        if !browser.focused_search {
            search.request_focus();
            browser.focused_search = true;
        }
    });
    let previous = (browser.category, browser.tag.clone());
    if browser
        .tag
        .as_ref()
        .is_some_and(|tag| !catalogue.installed.tags().contains(tag))
    {
        browser.tag = None;
    }
    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("library-category")
                .width(control_size.x.min(ui.available_width()))
                .selected_text(browser.category.label())
                .show_ui(ui, |ui| {
                    for category in Category::ALL {
                        ui.selectable_value(&mut browser.category, category, category.label());
                    }
                });
            if !catalogue.installed.tags().is_empty() {
                let label = browser
                    .tag
                    .as_deref()
                    .unwrap_or_else(|| crate::localization::text("All tags"));
                egui::ComboBox::from_id_salt("library-tag")
                    .width(control_size.x.min(ui.available_width()))
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut browser.tag,
                            None,
                            crate::localization::text("All tags"),
                        );
                        for tag in catalogue.installed.tags() {
                            ui.selectable_value(&mut browser.tag, Some(tag.clone()), tag);
                        }
                    });
            }
            if ui
                .button(crate::localization::text("Open library file…"))
                .clicked()
            {
                action = Some(SymbolAction::ImportLibrary);
            }
            if !browser.hardware_only() {
                for (title, help, command) in [
                    (
                        "Place project",
                        "Place a pinned project reference.",
                        SymbolAction::PlaceProject,
                    ),
                    (
                        "Include file",
                        "Copy the contents into an editable group.",
                        SymbolAction::IncludeFile,
                    ),
                ] {
                    if ui
                        .add_enabled(
                            feedback.can_place_project,
                            egui::Button::new(crate::localization::text(title)),
                        )
                        .on_hover_text(crate::localization::text(help))
                        .clicked()
                    {
                        action = Some(command);
                    }
                }
            }
        })
    });
    if previous != (browser.category, browser.tag.clone()) {
        browser.reset_catalogue();
    }
    if browser.filter != form.filter {
        browser.filter.clone_from(&form.filter);
        browser.reset_catalogue();
    }
    let mut query = SearchQuery::new(&form.filter);
    browser.update_results(&catalogue, &query);
    if let Some(failure) = feedback.form_error {
        ui.colored_label(
            egui::Color32::LIGHT_RED,
            crate::localization::feedback(failure),
        );
    }
    match feedback.catalogue {
        CatalogueStatus::Current if browser.results.is_empty() => {
            let catalogue_is_empty = catalogue.library.is_empty()
                && catalogue.embedded.is_empty()
                && catalogue.installed.is_empty();
            ui.strong(crate::localization::text(if catalogue_is_empty {
                "No Library items are available."
            } else {
                "No Library items match."
            }));
            let filters_active = browser.category != Category::All
                || browser.tag.is_some()
                || catalogue.installed.facets().active();
            let (clear, reset) = ui
                .add_enabled_ui(enabled, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let clear = !form.filter.is_empty()
                            && ui
                                .button(crate::localization::text("Clear search"))
                                .clicked();
                        let reset = filters_active
                            && ui
                                .button(crate::localization::text("Reset filters"))
                                .clicked();
                        (clear, reset)
                    })
                    .inner
                })
                .inner;
            if clear || reset {
                if clear {
                    form.filter.clear();
                    browser.filter.clear();
                    query = SearchQuery::new("");
                }
                if reset {
                    browser.category = Category::All;
                    browser.tag = None;
                    catalogue.installed.clear_filters();
                }
                browser.reset_catalogue();
                browser.update_results(&catalogue, &query);
                ui.memory_mut(|memory| memory.request_focus(search_id));
                ui.ctx().request_repaint();
            }
        }
        CatalogueStatus::Current => {}
        CatalogueStatus::Loading => {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(crate::localization::text("Loading Library catalogue…"));
            });
        }
        CatalogueStatus::Failed { reason, can_retry } => {
            ui.strong(crate::localization::text(
                "Library catalogue could not load",
            ));
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(reason),
            );
            if can_retry
                && ui
                    .button(crate::localization::text("Retry catalogue load"))
                    .clicked()
            {
                action = Some(SymbolAction::RetryLibraryCatalogue);
            }
        }
    }
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt("library-catalogue")
        .max_height((ui.available_height() - 48.).max(35.))
        .auto_shrink([false, false]);
    if std::mem::take(&mut browser.scroll_to_top) {
        scroll = scroll.vertical_scroll_offset(0.);
    }
    scroll.show(ui, |ui| {
        ui.add_enabled_ui(enabled, |ui| {
            catalogue.installed.show_filters(ui);
            browser.update_results(&catalogue, &query);
            if browser.results.is_empty() {
                return;
            }

            let selected_before = browser.selected;
            let (columns, width) = project_card_columns(ui.available_width());
            let text_height = ui.text_style_height(&egui::TextStyle::Body)
                + 2. * ui.text_style_height(&egui::TextStyle::Small);
            let row_height = project_card_preview(width).y
                + 2. * PROJECT_CARD_PADDING
                + text_height
                + ui.spacing().interact_size.y
                + 16.;
            let pitch = row_height + PROJECT_CARD_GAP;
            let rows = browser.results.len().div_ceil(columns);
            let grid_top = ui.cursor().top();
            let visible = ui.clip_rect();
            let first = (((visible.min.y - grid_top) / pitch).floor() as usize).min(rows);
            let end = (((visible.max.y - grid_top) / pitch).ceil() as usize).min(rows);
            let grid_size =
                egui::vec2(ui.available_width(), rows as f32 * pitch - PROJECT_CARD_GAP);
            let (_, grid) = ui.allocate_space(grid_size);
            if first < end {
                {
                    let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(grid));
                    ui.spacing_mut().item_spacing = egui::Vec2::splat(PROJECT_CARD_GAP);
                    ui.add_space(first as f32 * pitch);
                    for row in first..end {
                        let start = row * columns;
                        let items =
                            &browser.results[start..(start + columns).min(browser.results.len())];
                        ui.allocate_ui_with_layout(
                            egui::vec2(grid.width(), row_height),
                            egui::Layout::left_to_right(egui::Align::Min),
                            |ui| {
                                for &item in items {
                                    ui.scope_builder(
                                        egui::UiBuilder::new()
                                            .id_salt(catalogue.tile_id(item))
                                            .layout(egui::Layout::top_down(egui::Align::Min)),
                                        |ui| {
                                            if let Some(choice) = library_tile(
                                                ui,
                                                &mut catalogue,
                                                item,
                                                &query,
                                                width,
                                                &mut browser.selected,
                                            ) {
                                                choice.choose(&catalogue, &mut action, &mut next);
                                            }
                                        },
                                    );
                                }
                            },
                        );
                    }
                }
            }

            if let Some(item) = browser.selected
                && browser.results.len() <= columns
                && ui.cursor().top() <= ui.clip_rect().bottom()
            {
                ui.separator();
                action = catalogue.show_details(ui, item, &query).or(action.take());
            }
            if browser.selected != selected_before {
                browser.bump_revision();
            }
        });
    });

    ui.separator();
    ui.horizontal(|ui| {
        let tile = browser.selected.map(|item| catalogue.tile(item, &query));
        let label = match tile.as_ref().map(|tile| tile.primary.0) {
            Some("Choose matching definition") => "Choose matching definition",
            Some("Draw wall" | "Draw fence") => "Draw selected",
            _ => "Place selected",
        };
        let place = ui.add_enabled(
            enabled && tile.as_ref().is_some_and(|tile| tile.unavailable.is_none()),
            egui::Button::new(crate::localization::text(label))
                .fill(ui.visuals().selection.bg_fill)
                .min_size(control_size),
        );
        if let (Some(tile), Some(item)) = (tile, browser.selected) {
            let details = ui.add(
                egui::Button::new(crate::localization::text("Details")).min_size(control_size),
            );
            egui::Popup::from_toggle_button_response(&details)
                .align(egui::RectAlign::TOP_START)
                .show(|ui| {
                    ui.set_width(320.);
                    egui::ScrollArea::vertical()
                        .max_height(260.)
                        .show(ui, |ui| {
                            action = catalogue.show_details(ui, item, &query).or(action.take());
                        });
                });
            ui.add(egui::Label::new(tile.name).truncate());
            if place.clicked() {
                tile.primary.1.choose(&catalogue, &mut action, &mut next);
            }
        }
    });
    let error = next.and_then(|next| transition(form, session.document(), next).err());
    (action, error, false)
}

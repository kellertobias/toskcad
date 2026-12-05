//! Cached project-wide drawing navigation; selection never edits source.
use super::*;
use multicad_core::commands::SessionStamp;
#[cfg(test)]
mod tests;

struct SheetEntry {
    id: EntityId,
    /// The saved sheet, for its views and their shown parts.
    page: Page,
}
struct BookEntry {
    id: EntityId,
    name: String,
    pages: Vec<SheetEntry>,
    error: Option<String>,
}
#[derive(Default)]
pub(super) struct State {
    catalog: Option<(SessionStamp, Vec<BookEntry>)>,
}
pub(super) enum Action {
    Select {
        book: EntityId,
        page: Option<EntityId>,
    },
    New,
    /// Select a view on a sheet and open its inspector.
    View {
        book: EntityId,
        page: EntityId,
        view: EntityId,
    },
    /// Toggle one part of the selected sheet's view.
    Part {
        view: EntityId,
        part: EntityId,
        shown: bool,
    },
}
/// One tree row: an icon, then a selectable label at `depth`.
fn row(
    ui: &mut egui::Ui,
    depth: usize,
    icon: Icon,
    selected: bool,
    enabled: bool,
    label: &str,
) -> egui::Response {
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * 14.);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16., 16.), egui::Sense::hover());
        crate::icons::paint_sized(ui, icon, rect.center(), ui.visuals().text_color(), 14.);
        // Reserve the same frame margin in every state. The idle border
        // remains transparent while keeping its width in the layout.
        if !selected {
            let idle = &mut ui.visuals_mut().widgets.inactive;
            idle.weak_bg_fill = egui::Color32::TRANSPARENT;
            idle.bg_stroke.color = egui::Color32::TRANSPARENT;
        }
        let response = ui.add_enabled(
            enabled,
            egui::Button::selectable(selected, label)
                .frame_when_inactive(true)
                .wrap()
                .min_size(egui::vec2(ui.available_width(), 26.)),
        );
        if response.has_focus() {
            ui.painter().rect_stroke(
                response.rect.shrink(2.),
                3,
                egui::Stroke::new(1., ui.visuals().selection.stroke.color),
                egui::StrokeKind::Inside,
            );
        }
        response.on_hover_text(label)
    })
    .inner
}
pub(super) fn new_book_name(session: &Session) -> String {
    let names: std::collections::BTreeSet<_> = drawings::books(session.document())
        .filter_map(|id| session.document().get(id).map(|e| e.name.as_str()))
        .collect();
    let mut number = 1;
    loop {
        let name = format!("Drawing {number}");
        if !names.contains(name.as_str()) {
            return name;
        }
        number += 1;
    }
}
impl DrawingEditor {
    pub(super) fn navigation_ready(&self) -> bool {
        !self.dirty()
            && self.sheet_measure.is_none()
            && self.placement.is_none()
            && self.view_placement.is_none()
            && self.section_pick.is_none()
            && !self.schedules.chooser
            && !self.schedules.placing()
    }
    pub fn selected_page(&self) -> Option<multicad_core::exchange::PageRef> {
        Some(multicad_core::exchange::PageRef {
            book: self.book?,
            page: self.selected?,
        })
    }
    pub fn pdf_source_ready(&self) -> bool {
        self.navigation_ready() && self.selected_page().is_some()
    }
    /// Resolve the same saved sheet that `sync` will display without changing the selection.
    pub(crate) fn pdf_entry(
        &self,
        session: &Session,
    ) -> Result<multicad_core::exchange::PageRef, String> {
        use multicad_core::exchange::PageRef;

        let document = session.document();
        let saved_book = self.book.filter(|id| document.get(*id).is_some());
        if self.dirty() && self.book.is_some() && saved_book.is_none() {
            return Err(
                "The drawing source was removed. Discard the retained page draft to continue"
                    .into(),
            );
        }
        let book = saved_book
            .or_else(|| drawings::books(document).next())
            .ok_or("Create a drawing before exporting PDF.")?;
        let selection = saved_book.and(self.selected);
        fn resolve(
            book: EntityId,
            selection: Option<EntityId>,
            dirty: bool,
            mut pages: impl Iterator<Item = EntityId>,
        ) -> Result<PageRef, String> {
            const STALE_SHEET: &str = "The selected drawing sheet was removed. Discard the retained page draft to continue.";
            let first = pages.next().ok_or(if dirty && selection.is_some() {
                STALE_SHEET
            } else {
                "Add a sheet before exporting PDF."
            })?;
            let page = match selection {
                Some(selected) if first == selected || pages.any(|page| page == selected) => {
                    selected
                }
                Some(_) if dirty => {
                    return Err(STALE_SHEET.into());
                }
                _ => first,
            };
            Ok(PageRef { book, page })
        }
        if let Some((stamp, entries)) = &self.sidebar.catalog
            && session.validate_stamp(stamp).is_ok()
            && let Some(entry) = entries.iter().find(|entry| entry.id == book)
        {
            if let Some(error) = &entry.error {
                return Err(error.clone());
            }
            return resolve(
                book,
                selection,
                self.dirty(),
                entry.pages.iter().map(|page| page.id),
            );
        }
        let source = drawings::read(document, book).map_err(|error| error.to_string())?;
        resolve(
            book,
            selection,
            self.dirty(),
            source.pages.iter().map(|page| page.id),
        )
    }
    pub fn take_pdf_request(&mut self) -> Option<multicad_core::exchange::PageRef> {
        self.pdf_requested.take()
    }
    pub(super) fn select_sheet(
        &mut self,
        session: &Session,
        book: EntityId,
        page: Option<EntityId>,
    ) -> Result<(), String> {
        if self.book == Some(book) && self.selected == page {
            return Ok(());
        }
        if !self.navigation_ready() {
            return Err("Apply/discard page edits or finish/cancel the current sheet placement before switching sheets".into());
        }
        let source = drawings::read(session.document(), book).map_err(|e| e.to_string())?;
        if let Some(page) = page
            && !source.pages.iter().any(|p| p.id == page)
        {
            return Err("That sheet no longer belongs to the selected drawing".into());
        }
        self.feed.clear(); // Retains completed page cache; drops obsolete replies.
        self.book = Some(book);
        self.selected = page;
        self.revision = None;
        self.draft = None;
        self.original = None;
        self.preview_input = None;
        self.selected_view = None;
        self.selected_annotation = None;
        self.section_pick = None;
        self.last_paper = None;
        self.error = None;
        self.schedules = Default::default();
        self.sync(session)?;
        Ok(())
    }
    pub(super) fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        pdf: &Result<multicad_core::exchange::PageRef, String>,
    ) -> Option<Action> {
        if self
            .sidebar
            .catalog
            .as_ref()
            .is_none_or(|(stamp, _)| session.validate_stamp(stamp).is_err())
        {
            let mut books: Vec<_> = drawings::books(session.document())
                .map(|id| {
                    let name = session
                        .document()
                        .get(id)
                        .map_or("Drawing", |e| e.name.as_str())
                        .to_owned();
                    match drawings::read(session.document(), id) {
                        Ok(book) => BookEntry {
                            id,
                            name,
                            pages: book
                                .pages
                                .into_iter()
                                .map(|p| SheetEntry { id: p.id, page: p })
                                .collect(),
                            error: None,
                        },
                        Err(error) => BookEntry {
                            id,
                            name,
                            pages: vec![],
                            error: Some(error.to_string()),
                        },
                    }
                })
                .collect();
            books.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
            self.sidebar.catalog = Some((session.stamp(), books));
        }
        let mut action = None;
        let ready = self.navigation_ready();
        let mut pdf_requested = None;
        let books = &self.sidebar.catalog.as_ref().expect("current catalog").1;
        let document = session.document();
        egui::Panel::left("drawing-sidebar")
            .default_size(224.).min_size(190.).max_size(340.).resizable(true)
            .frame(egui::Frame::new().fill(crate::theme::PANEL).inner_margin(12))
            .show(ui, |ui| {
                ui.spacing_mut().button_padding = egui::vec2(12., 6.);
                ui.style_mut().override_text_valign = Some(egui::Align::Center);
                ui.strong(crate::localization::text("Drawings"));
                ui.small(crate::localization::localized_format!("{} drawings · {} sheets", "{} Zeichnungen · {} Blätter", books.len(), books.iter().map(|b| b.pages.len()).sum::<usize>()));
                ui.add_space(6.);
                let pdf_button = ui.add_enabled_ui(pdf.is_ok(), |ui| crate::icons::labeled_button_sized(
                    ui, Icon::Export, crate::localization::text("Export as PDF"), egui::vec2(ui.available_width(), 34.)
                )).inner;
                match pdf {
                    Ok(page) if pdf_button.clicked() => pdf_requested = Some(page.clone()),
                    Err(reason) => {
                        let reason = crate::localization::feedback(reason);
                        ui.ctx().accesskit_node_builder(pdf_button.id, |node| node.set_description(reason.clone()));
                        pdf_button.on_disabled_hover_text(&reason);
                        ui.label(reason);
                    }
                    Ok(_) => {}
                }
                // With no drawing yet, the sheet area's New drawing is the one entry.
                if !books.is_empty() && ui.add_enabled_ui(ready, |ui| crate::icons::labeled_button_sized(
                    ui, Icon::New, crate::localization::text("New drawing"), egui::vec2(ui.available_width(), 34.)
                )).inner.on_disabled_hover_text(crate::localization::text("Apply/discard page edits or finish/cancel the current placement first")).clicked() {
                    action = Some(Action::New);
                }
                ui.separator();
                if !ready { ui.small(crate::localization::text("Apply/discard edits or finish/cancel the active placement before switching sheets.")); }
                egui::ScrollArea::vertical().id_salt("drawing-sheet-list").auto_shrink([false, false]).show(ui, |ui| {
                    if books.is_empty() { ui.label(crate::localization::text("No drawings yet.")); }
                    for book in books {
                        let current_book = self.book == Some(book.id);
                        if row(ui, 0, Icon::Page, current_book && self.selected.is_none(), ready || current_book, &book.name).clicked() && book.error.is_none() {
                            action = Some(Action::Select { book:book.id, page:if current_book {self.selected} else {book.pages.first().map(|p| p.id)} });
                        }
                        if let Some(error) = &book.error { ui.colored_label(egui::Color32::LIGHT_YELLOW, crate::localization::feedback(error)); }
                        if book.pages.is_empty() && book.error.is_none() { ui.small(crate::localization::text("No sheets · select this drawing, then Add page.")); }
                        for sheet in &book.pages {
                            let current = current_book && self.selected == Some(sheet.id);
                            // The selected sheet shows its pending draft.
                            let page = if current { self.draft.as_ref().unwrap_or(&sheet.page) } else { &sheet.page };
                            let title = if page.info.title.trim().is_empty() { crate::localization::text("Untitled sheet") } else { page.info.title.as_str() };
                            let label = format!("{} · {title}{}", page.number, if current && !ready { " •" } else { "" });
                            if row(ui, 1, Icon::Grid, current && self.selected_view.is_none(), ready || current, &label).clicked() {
                                action = Some(Action::Select { book:book.id, page:Some(sheet.id) });
                            }
                            for view in &page.views {
                                let selected = current && self.selected_view == Some(view.id);
                                if row(ui, 2, Icon::Orthographic, selected, ready || current, &view.name).clicked() {
                                    action = Some(Action::View { book: book.id, page: sheet.id, view: view.id });
                                }
                                let filter = page.part_filter(view.id);
                                for part in drawings::view_parts(document, view) {
                                    let name = document.get(part).map_or_else(|| crate::localization::text("Missing part"), |e| e.name.as_str());
                                    let mut shown = filter.is_none_or(|f| f.shows(document, part));
                                    ui.horizontal(|ui| {
                                        ui.add_space(3. * 14.);
                                        let (rect, _) = ui.allocate_exact_size(egui::vec2(16., 16.), egui::Sense::hover());
                                        crate::icons::paint_sized(ui, Icon::Box, rect.center(), ui.visuals().text_color(), 13.);
                                        if ui.add_enabled(current && !self.dirty(), egui::Checkbox::new(&mut shown, name))
                                            .on_hover_text(crate::localization::text("Show or hide this part in the view; one undoable edit"))
                                            .on_disabled_hover_text(crate::localization::text("Select this sheet and apply or discard its edits first"))
                                            .changed() {
                                            action = Some(Action::Part { view: view.id, part, shown });
                                        }
                                    });
                                }
                            }
                        }
                        ui.add_space(8.);
                    }
                });
            });
        if pdf_requested.is_some() {
            self.pdf_requested = pdf_requested;
        }
        action
    }
}

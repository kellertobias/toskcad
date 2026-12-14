//! Native, source-neutral catalog and selected-part metadata editor.
mod library;
pub(crate) use library::color::edit as edit_color;
mod part;
pub(crate) mod profile_picker;
mod section_editor;
mod tag_input;
use eframe::egui;
pub use library::LibraryEditor;
pub(crate) use library::NEW_DEFINITIONS;
/// Whether `id` is one of the Materials ribbon's New … commands.
pub(crate) fn is_new_definition(id: &str) -> bool {
    NEW_DEFINITIONS.iter().any(|(tool, ..)| *tool == id)
}
pub(crate) use library::ToolStock;
use multicad_core::{
    commands::Session,
    document::{Document, EntityId},
};
pub use part::PartEditor;

pub(crate) fn has_selected_part(document: &Document, selection: &[EntityId]) -> bool {
    !part::selected_parts(document, selection).is_empty()
}

pub(crate) const PANEL_STOCK_NAME: &str = "Panel stock";

pub(crate) fn is_default_panel_stock_name(name: &str) -> bool {
    name.eq_ignore_ascii_case("New panel stock")
        || name
            .strip_prefix(PANEL_STOCK_NAME)
            .and_then(|suffix| suffix.strip_prefix(' '))
            .is_some_and(|number| {
                matches!(number.as_bytes().first(), Some(b'1'..=b'9'))
                    && number.bytes().all(|digit| digit.is_ascii_digit())
            })
}

#[derive(Default)]
pub struct MaterialsEditor {
    pub library: LibraryEditor,
    pub parts: PartEditor,
}
impl MaterialsEditor {
    pub fn cancel(&mut self) {
        self.library.cancel();
        self.parts = Default::default();
    }
    pub fn pending(&self) -> bool {
        self.library.dirty() || self.parts.dirty()
    }
    pub fn open(&mut self, session: &Session) {
        self.library.open(session);
    }
    pub fn inspector(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        selected: &[EntityId],
        enabled: bool,
    ) {
        self.parts
            .show(ui, session, selected, enabled && !self.library.dirty());
    }
}

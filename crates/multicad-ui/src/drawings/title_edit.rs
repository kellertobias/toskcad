use super::{DrawingEditor, DrawingTool, egui};
use crate::localization::{feedback, text};
use multicad_core::{
    commands::{Channel, Session},
    drawings::TitleField,
    exchange::PageRef,
};

pub(super) fn label(field: TitleField) -> &'static str {
    match field {
        TitleField::Project => "Project",
        TitleField::Title => "Title",
        TitleField::Author => "Author",
        TitleField::Checker => "Checker",
        TitleField::Revision => "Revision",
        TitleField::Number => "Page number",
    }
}

pub(super) struct TitleEdit {
    page: PageRef,
    revision: u64,
    field: TitleField,
    value: String,
    focus: bool,
    error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TitleCellTarget {
    pub field: TitleField,
    pub hit: egui::Rect,
    pub value: egui::Rect,
    pub viewport: egui::Rect,
    pub font_size: f32,
}

impl DrawingEditor {
    pub(crate) fn title_edit_open(&self) -> bool {
        self.title_edit.is_some()
    }

    pub(super) fn open_title_edit(&mut self, session: &Session, field: TitleField) {
        let (Some(page), Some(draft)) = (self.selected_page(), &self.draft) else {
            return;
        };
        self.title_edit = Some(TitleEdit {
            page,
            revision: session.revision(),
            field,
            value: field.value(draft).to_owned(),
            focus: true,
            error: None,
        });
    }

    pub(super) fn show_title_edit(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        cells: [Option<TitleCellTarget>; 6],
        footer: Option<egui::Rect>,
    ) {
        let Some(mut edit) = self.title_edit.take() else {
            return;
        };
        if self.selected_page().as_ref() != Some(&edit.page) || session.revision() != edit.revision
        {
            self.error = Some("The drawing changed. Open the field again to edit it.".into());
            return;
        }
        let Some(cell) = cells
            .into_iter()
            .flatten()
            .find(|cell| cell.field == edit.field)
        else {
            return;
        };
        let id = ui
            .id()
            .with(("drawing-title-field", edit.page.page, edit.field));
        let input_id = id.with("input");
        let focus_input = edit.focus || ui.memory(|memory| memory.has_focus(input_id));
        let (enter, escape) = title_edit_keys(ui, focus_input);
        let clicked_outside = !edit.focus
            && ui.input(|input| {
                input.pointer.button_clicked(egui::PointerButton::Primary)
                    && input.pointer.interact_pos().is_some_and(|point| {
                        !cell.hit.contains(point)
                            && !footer.is_some_and(|rect| rect.contains(point))
                    })
            });
        if escape || clicked_outside {
            ui.memory_mut(|memory| memory.surrender_focus(input_id));
            ui.ctx().request_repaint();
            return;
        }
        let keep_draft = self.dirty();
        if cell.value.intersect(cell.viewport).is_positive() {
            edit.show_input(ui, cell, input_id, self.sheet_view.palette());
        }
        let (save, cancel) = footer.map_or((false, false), |rect| {
            edit.show_actions(ui, id.with("actions"), rect, keep_draft)
        });
        if cancel {
            ui.memory_mut(|memory| memory.surrender_focus(input_id));
            ui.ctx().request_repaint();
            return;
        }
        if save || enter {
            match self.confirm_title_edit(session, &edit, keep_draft) {
                Ok(()) => {
                    ui.memory_mut(|memory| memory.surrender_focus(input_id));
                    ui.ctx().request_repaint();
                    return;
                }
                Err(error) => {
                    edit.error = Some(error);
                    ui.memory_mut(|memory| memory.request_focus(input_id));
                    ui.ctx().request_repaint();
                }
            }
        }
        self.title_edit = Some(edit);
    }

    fn confirm_title_edit(
        &mut self,
        session: &mut Session,
        edit: &TitleEdit,
        keep_draft: bool,
    ) -> Result<(), String> {
        let draft = self.draft.as_mut().ok_or("Select a page first")?;
        let value = edit.field.value_mut(draft);
        if *value == edit.value {
            return Ok(());
        }
        let previous = std::mem::replace(value, edit.value.clone());
        let result = self.validate_draft().and_then(|()| {
            if keep_draft {
                Ok(())
            } else {
                self.invoke(session, DrawingTool::Apply, Channel::Ui)
            }
        });
        if result.is_err()
            && let Some(draft) = &mut self.draft
        {
            *edit.field.value_mut(draft) = previous;
        }
        result
    }
}

impl TitleEdit {
    fn show_input(
        &mut self,
        ui: &mut egui::Ui,
        cell: TitleCellTarget,
        id: egui::Id,
        palette: super::canvas::Palette,
    ) {
        let mut field = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id.with("field"))
                .max_rect(cell.value)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        field.set_clip_rect(cell.value.intersect(cell.viewport));
        let ink = palette.ink;
        let accent = palette.accent;
        field.painter().rect_filled(cell.value, 0, palette.paper);
        field.painter().rect_stroke(
            cell.value,
            0,
            egui::Stroke::new(1., accent),
            egui::StrokeKind::Inside,
        );
        field.visuals_mut().selection.stroke.color = ink;
        field.visuals_mut().selection.bg_fill = palette.selection;
        let field_label = text(label(self.field));
        let focus = std::mem::take(&mut self.focus);
        let input = match self.field {
            TitleField::Number => egui::TextEdit::singleline(&mut self.value),
            _ => egui::TextEdit::multiline(&mut self.value).return_key(
                egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter),
            ),
        };
        let font_size = cell.font_size.max(6.).min(cell.value.height() * 0.8);
        egui::ScrollArea::vertical()
            .max_height(cell.value.height())
            .min_scrolled_height(0.)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .scroll_source(egui::scroll_area::ScrollSource::NONE)
            .animated(false)
            .show(&mut field, |ui| {
                let response = ui.add(
                    input
                        .id(id)
                        .frame(egui::Frame::NONE)
                        .margin(egui::Margin::ZERO)
                        .font(egui::FontId::monospace(font_size))
                        .text_color(ink)
                        .desired_rows(1)
                        .desired_width(cell.value.width())
                        .min_size(cell.value.size()),
                );
                // The opening double-click belonged to the printed cell.
                // Request focus after egui handles that click for the new widget.
                if focus {
                    response.request_focus();
                }
                let visible = cell.value.intersect(cell.viewport);
                ui.ctx().accesskit_node_builder(id, |node| {
                    node.set_label(field_label);
                    node.set_bounds(egui::accesskit::Rect {
                        x0: visible.left().into(),
                        y0: visible.top().into(),
                        x1: visible.right().into(),
                        y1: visible.bottom().into(),
                    });
                });
            });
    }

    fn show_actions(
        &self,
        ui: &mut egui::Ui,
        id: egui::Id,
        rect: egui::Rect,
        keep_draft: bool,
    ) -> (bool, bool) {
        let mut actions = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(id)
                .max_rect(rect.shrink2(egui::vec2(8., 2.)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        actions.set_clip_rect(rect.intersect(ui.clip_rect()));
        actions.painter().rect_filled(
            rect,
            6,
            egui::Color32::from_rgba_unmultiplied(20, 30, 45, 230),
        );
        let save = actions
            .button(text(if keep_draft {
                "Update draft"
            } else {
                "Save field"
            }))
            .clicked();
        let cancel = actions.button(text("Cancel")).clicked();
        if let Some(error) = &self.error {
            let error = feedback(error);
            actions
                .add(
                    egui::Label::new(
                        egui::RichText::new(&error).color(actions.visuals().error_fg_color),
                    )
                    .truncate(),
                )
                .on_hover_text(error);
        }
        (save, cancel)
    }
}

fn title_edit_keys(ui: &egui::Ui, input_focused: bool) -> (bool, bool) {
    ui.input_mut(|input| {
        let mut enter = false;
        let mut escape = false;
        input.events.retain(|event| match event {
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers,
                ..
            } if input_focused && modifiers.is_none() => {
                enter = true;
                false
            }
            egui::Event::Key {
                key: egui::Key::Escape,
                pressed: true,
                ..
            } => {
                escape = true;
                false
            }
            _ => true,
        });
        (enter, escape)
    })
}

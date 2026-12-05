use super::{DrawingEditor, DrawingTool, egui};
use crate::{controls, localization::text};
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

    pub(super) fn show_title_edit(&mut self, ctx: &egui::Context, session: &mut Session) {
        let Some(mut edit) = self.title_edit.take() else {
            return;
        };
        if self.selected_page().as_ref() != Some(&edit.page) || session.revision() != edit.revision
        {
            self.error = Some("The drawing changed. Open the field again to edit it.".into());
            return;
        }
        let keep_draft = self.dirty();
        let modal = controls::modal(ctx, "drawing-title-field", "Edit title block", |ui| {
            let caption = ui.label(text(label(edit.field)));
            let input = match edit.field {
                TitleField::Number => egui::TextEdit::singleline(&mut edit.value),
                _ => egui::TextEdit::multiline(&mut edit.value).desired_rows(3),
            };
            let response = ui
                .add(input.desired_width(ui.available_width()))
                .labelled_by(caption.id);
            if std::mem::take(&mut edit.focus) {
                response.request_focus();
            }
            if let Some(error) = &edit.error {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    crate::localization::feedback(error),
                );
            }
            ui.horizontal(|ui| {
                let confirm = ui
                    .button(text(if keep_draft {
                        "Update draft"
                    } else {
                        "Save field"
                    }))
                    .clicked();
                (confirm, ui.button(text("Cancel")).clicked())
            })
            .inner
        });
        if modal.inner.1 || modal.should_close() {
            return;
        }
        if modal.inner.0 {
            match self.confirm_title_edit(session, &edit, keep_draft) {
                Ok(()) => return,
                Err(error) => edit.error = Some(error),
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

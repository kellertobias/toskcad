use super::*;
use crate::{
    controls,
    localization::text,
    numeric_field::{Emphasis, NumericField},
};
use drawings::{Orientation, PageSettings, PaperSize, Projection, TitleField};
impl DrawingEditor {
    pub(super) fn inspector_heading(&self) -> &'static str {
        if let Some(measure) = &self.sheet_measure {
            measure.heading()
        } else if self.schedules.chooser {
            DrawingTool::ScheduleTable.label()
        } else if self.placing_sheet_dimension() {
            DrawingTool::DraftDimension.label()
        } else if self.view_placement_active() {
            "Place model view"
        } else if self.selected_view.is_some() {
            "Model view"
        } else if self.draft.is_some() {
            "Sheet settings"
        } else {
            "Drawings"
        }
    }

    pub(super) fn inspector_back_to_sheet(&self, ui: &mut egui::Ui) -> bool {
        ui.add_enabled(
            self.can_clear_view_selection(),
            egui::Button::new(crate::localization::localized_format!(
                "Back to sheet",
                "Zurück zum Blatt"
            )),
        )
        .on_hover_text(text("Edit paper, title block and text notes"))
        .clicked()
    }

    pub(super) fn inspector_status(&self, ui: &mut egui::Ui, session: &Session) {
        // Async errors and progress must not move fields or change their IDs
        // while the user types. Reserve two compact lines and scroll longer diagnostics.
        let (status_rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.), egui::Sense::hover());
        let mut status = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("drawing-inspector-status", self.book, self.selected))
                .max_rect(status_rect),
        );
        status.set_clip_rect(status_rect.intersect(ui.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("drawing-status-scroll")
            .max_height(status_rect.height())
            .min_scrolled_height(0.)
            .show(&mut status, |ui| {
                if let Some(error) = self
                    .draft
                    .as_ref()
                    .and_then(|page| printable_margin_error(&page.settings))
                {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                }
                if let Some(error) = &self.error {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(error),
                    );
                }
                if let Some(notice) = &self.notice {
                    ui.colored_label(egui::Color32::LIGHT_GREEN, notice);
                }
                if let Some(error) = &self.feed.error {
                    ui.colored_label(
                        egui::Color32::LIGHT_RED,
                        crate::localization::feedback(error),
                    );
                }
                if self.feed.pending() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(crate::localization::text("Building this drawing page…"));
                    });
                }
                if !self.view_placement_active() {
                    self.page_edit_feedback(ui, session);
                }
                self.view_status(ui, session);
            });
    }

    pub(super) fn inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        controls::inspector_form_layout(ui);
        if self.sheet_measure.is_some() {
            self.sheet_measure_inspector(ui, session);
            self.page_actions(ui, session);
            return;
        }
        if self.schedules.chooser {
            self.schedule_inspector(ui, session);
            return;
        }
        if self.placing_sheet_dimension() {
            self.draft_placement_inspector(ui);
            self.page_actions(ui, session);
            return;
        }
        self.note_inspector(ui);
        self.draft_placement_inspector(ui);
        if self.view_placement_active() {
            self.view_placement_inspector(ui);
            return;
        }
        if self.selected_view.is_some() {
            self.views_inspector(ui, session);
            return;
        }
        let Some(page) = &mut self.draft else {
            self.fixture_inspector(ui, session);
            return;
        };
        ui.push_id(page.id, |ui| {
            paper_settings(ui, &mut page.settings);
            controls::form_section(ui, "Title block", Some(
                "The title block prints inside the margins. Hiding the logo gives the project field the full width.",
            ));
            ui.checkbox(&mut page.settings.title_block, text("Show title block"));
            ui.add_enabled(
                page.settings.title_block,
                egui::Checkbox::new(&mut page.settings.app_logo, text("Show app logo in title block")),
            );
            controls::form_intro(ui, "Drawing information", Some(
                "Saved text wraps in the title block. Blank values print as —, and the sheet count follows the saved page order.",
            ));
            page_text(ui, title_edit::label(TitleField::Number), &mut page.number, false);
            for field in [
                TitleField::Title,
                TitleField::Author,
                TitleField::Project,
                TitleField::Revision,
                TitleField::Checker,
            ] {
                let value = field.value_mut(page);
                page_text(ui, title_edit::label(field), value, true);
            }
            controls::form_section(ui, "View appearance", Some(
                "Draw faint gray grain lines on wood panels seen face-on, along each panel's grain direction and clipped at holes and cutouts. Display only: panel geometry and cut-list grain are unchanged. Panels with grain Any show none. Saved with this page",
            ));
            ui.checkbox(&mut page.settings.panel_grain, text("Show panel wood grain"));
        });
        let mut remove = None;
        for (index, note) in page.notes.iter_mut().enumerate() {
            ui.separator();
            ui.label(crate::localization::localized_format!(
                "Text note {}",
                "Textnotiz {}",
                index + 1
            ));
            ui.add(
                egui::TextEdit::multiline(&mut note.text)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY),
            );
            ui.horizontal_wrapped(|ui| {
                ui.label(crate::localization::text("X / Y mm"));
                for value in &mut note.position_mm {
                    ui.add(egui::DragValue::new(value).speed(1.));
                }
                if crate::icons::compact_button(
                    ui,
                    Icon::Trash,
                    crate::localization::text("Remove note"),
                )
                .clicked()
                {
                    remove = Some(index);
                }
            });
        }
        if let Some(index) = remove {
            page.notes.remove(index);
        }
        self.schedule_inspector(ui, session);
        self.fixture_inspector(ui, session);
        self.annotations_inspector(ui, session);
        self.pin_dimension_controls(ui, session);
        self.page_actions(ui, session);
    }
}

fn paper_settings(ui: &mut egui::Ui, settings: &mut PageSettings) {
    controls::form_intro(
        ui,
        "Paper and scale",
        Some(
            "Orientation decides which side of the paper is wider. Default scale gives the ratio of paper length to model length.",
        ),
    );
    choice(
        ui,
        "Paper size",
        &mut settings.paper,
        &[
            (PaperSize::A4, "A4"),
            (PaperSize::A3, "A3"),
            (PaperSize::A2, "A2"),
            (PaperSize::A1, "A1"),
            (PaperSize::A0, "A0"),
            (
                PaperSize::Custom {
                    width_mm: 210.,
                    height_mm: 297.,
                },
                "Custom",
            ),
        ],
    );
    if let PaperSize::Custom {
        width_mm,
        height_mm,
    } = &mut settings.paper
    {
        for (label, value) in [("Custom width", width_mm), ("Custom height", height_mm)] {
            NumericField::new(text(label), "mm")
                .id(ui.make_persistent_id(label))
                .error_in_tooltip()
                .value(ui, value, 50. ..=2000.);
        }
    }
    choice(
        ui,
        "Orientation",
        &mut settings.orientation,
        &[
            (Orientation::Portrait, "Portrait"),
            (Orientation::Landscape, "Landscape"),
        ],
    );
    let error = printable_margin_error(settings);
    NumericField::new(text("Printable margin"), "mm")
        .id(ui.make_persistent_id("printable-margin"))
        .error(error.as_deref())
        .error_in_tooltip()
        .emphasis(if error.is_some() {
            Emphasis::Invalid
        } else {
            Emphasis::Normal
        })
        .value(ui, &mut settings.margin_mm, 0. ..=500.);
    ui.strong(text("Default scale (paper : model)"));
    ui.columns(2, |columns| {
        for (ui, (label, value)) in columns.iter_mut().zip([
            ("Paper length", &mut settings.scale.numerator),
            ("Model length", &mut settings.scale.denominator),
        ]) {
            NumericField::new(text(label), "mm")
                .id(ui.make_persistent_id(label))
                .error_in_tooltip()
                .value(ui, value, 1..=100_000);
        }
    });
    choice(
        ui,
        "Projection",
        &mut settings.projection,
        &[
            (Projection::FirstAngle, "First angle"),
            (Projection::ThirdAngle, "Third angle"),
        ],
    );
}

pub(super) fn printable_margin_error(settings: &PageSettings) -> Option<String> {
    let [width, height] = settings.dimensions();
    let limit = (width.min(height) - 20.) / 2.;
    let margin = settings.margin_mm;
    if !margin.is_finite() || margin < 0. {
        Some(text("Enter a nonnegative printable margin").into())
    } else if margin > limit {
        let limit = multicad_core::materials::format_mm(limit);
        Some(crate::localization::localized_format!(
            "Use a margin of {limit} mm or less for this paper.",
            "Für dieses Papier einen Rand von höchstens {limit} mm verwenden."
        ))
    } else {
        None
    }
}

/// Match the variant so selecting an already-active Custom size keeps its dimensions.
fn choice<T: Copy>(ui: &mut egui::Ui, label: &str, value: &mut T, options: &[(T, &str)]) {
    let active = std::mem::discriminant(value);
    let current = options
        .iter()
        .find(|(option, _)| std::mem::discriminant(option) == active)
        .map_or("", |(_, label)| text(label));
    let caption = ui.label(text(label));
    controls::inspector_combo(ui, label)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (option, label) in options {
                let selected = std::mem::discriminant(option) == active;
                if ui.selectable_label(selected, text(label)).clicked() && !selected {
                    *value = *option;
                }
            }
        })
        .response
        .labelled_by(caption.id);
}

pub(super) fn page_text(ui: &mut egui::Ui, label: &str, value: &mut String, multiline: bool) {
    let id = ui.make_persistent_id(label);
    let caption = ui.label(text(label));
    let input = if multiline {
        egui::TextEdit::multiline(value)
            .desired_rows(1)
            .vertical_align(egui::Align::Center)
            .margin(controls::INSPECTOR_TEXT_MARGIN)
    } else {
        controls::inspector_text_edit(value)
    };
    ui.add(
        input
            .id(id)
            .desired_width(controls::inspector_width(ui))
            .min_size(egui::vec2(0., ui.spacing().interact_size.y)),
    )
    .labelled_by(caption.id);
}

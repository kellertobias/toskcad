use super::*;
use crate::localization::{feedback, text};

impl ExportWorkspace {
    pub(crate) fn panel_cut_list_open(&self) -> bool {
        self.schedule.cut_list_open
    }

    pub(crate) fn open_panel_cut_list(
        &mut self,
        s: &Session,
        channel: Channel,
    ) -> Result<(), String> {
        if self.schedule.cut_list_open {
            return Ok(());
        }
        self.schedule.cut_list_open = true;
        self.schedule.error = None;
        if self.schedule_preview(s).is_none() {
            self.schedule.requested = None;
            if self.schedule.jobs.is_empty()
                && let Err(error) = self.request_schedule_preview(s, channel)
            {
                self.schedule.cut_list_open = false;
                return Err(error);
            }
        }
        Ok(())
    }

    pub(crate) fn close_panel_cut_list(&mut self) {
        self.schedule.cut_list_open = false;
    }

    pub(crate) fn show_panel_cut_list(
        &mut self,
        ctx: &egui::Context,
        s: &Session,
        allow_io: bool,
        can_export: bool,
    ) {
        if !self.panel_cut_list_open() {
            return;
        }
        self.tick_schedule(s, allow_io);
        let preview = self.schedule_preview(s);
        let pending = !self.schedule.jobs.is_empty();
        let id = egui::Id::new(("panel-cut-list", s.document().id(), s.revision()));
        let width = (ctx.content_rect().width() - 64.).clamp(240., 1120.);
        let height = (ctx.content_rect().height() - 180.).clamp(64., 420.);
        let modal = egui::Modal::new(id)
            .area(egui::Modal::default_area(id).fade_in(false))
            .backdrop_color(egui::Color32::from_black_alpha(80))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.heading(text("Cut list"));
                if let Some(schedule) = preview {
                    if schedule.rows.is_empty() {
                        ui.label(text(
                            "The cut list is empty. Create a Panel or Paneling layout in Wood.",
                        ));
                    } else {
                        let units = if schedule.columns.iter().any(|column| column == "Cut U × V")
                        {
                            "Dimensions in mm. Edges are shown as seen in the layout preview."
                        } else {
                            "Dimensions in mm"
                        };
                        ui.small(text(units));
                        show_table(ui, schedule, height);
                    }
                } else if pending || self.schedule.error.is_none() {
                    ui.label(text("Building the current schedule…"));
                }
                if let Some(error) = &self.schedule.error {
                    ui.colored_label(egui::Color32::LIGHT_RED, feedback(error));
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let close = ui
                        .add_enabled(allow_io, egui::Button::new(text("Close")))
                        .clicked();
                    let export = ui
                        .add_enabled(
                            allow_io
                                && can_export
                                && preview.is_some_and(|p| !p.rows.is_empty())
                                && !pending,
                            egui::Button::new(text("Export CSV…")),
                        )
                        .clicked();
                    (close, export)
                })
                .inner
            });
        let (close, export) = modal.inner;
        if allow_io && (close || modal.should_close()) {
            self.close_panel_cut_list();
        } else if export {
            self.schedule.save = true;
        }
    }
}

fn show_table(ui: &mut egui::Ui, schedule: &ScheduleReceipt, height: f32) {
    // Put the measurements and edge roles beside the panel and stock in the viewer.
    let mut order: Vec<_> = (0..schedule.columns.len()).collect();
    order.sort_by_key(|&column| match schedule.columns[column].as_str() {
        "Panel" | "Stock" | "T" | "Cut U × V" | "Cover U × V" | "U start" | "U end" | "V start"
        | "V end" => 0,
        _ => 1,
    });
    let widths = order
        .iter()
        .map(|&column| {
            let header = &schedule.columns[column];
            let longest = schedule
                .rows
                .iter()
                .filter_map(|row| row.get(column))
                .map(|cell| localized_cell(header, cell).chars().count())
                .max()
                .unwrap_or_default();
            let chars = longest.max(header_text(header).chars().count());
            (chars as f32 * 7. + 10.).clamp(40., 230.)
        })
        .collect::<Vec<_>>();
    egui::ScrollArea::both()
        .max_height(height)
        .auto_shrink([false, true])
        .show_rows(ui, 21., schedule.rows.len() + 1, |ui, range| {
            ui.set_min_width(
                widths.iter().sum::<f32>()
                    + order.len().saturating_sub(1) as f32 * ui.spacing().item_spacing.x,
            );
            for index in range {
                ui.horizontal(|ui| {
                    for (&column, width) in order.iter().zip(&widths) {
                        let header = &schedule.columns[column];
                        let (value, label) = if index == 0 {
                            let title = header_text(header);
                            (title, egui::RichText::new(title).strong())
                        } else {
                            let cell = schedule.rows[index - 1]
                                .get(column)
                                .map_or("", String::as_str);
                            let value = localized_cell(header, cell);
                            (value, egui::RichText::new(value))
                        };
                        ui.add_sized([*width, 21.], egui::Label::new(label).truncate())
                            .on_hover_text(value);
                    }
                });
            }
        });
}

fn header_text(header: &str) -> &str {
    text(match header {
        "T" => "Thickness",
        "Cut U × V" => "Cut size",
        "Cover U × V" => "Installed cover",
        "U start" => "Left edge",
        "U end" => "Right edge",
        "V start" => "Bottom edge",
        "V end" => "Top edge",
        _ => header,
    })
}

fn localized_cell<'a>(header: &str, cell: &'a str) -> &'a str {
    match header {
        "U start" | "U end" | "V start" | "V end" | "Grain" | "Fits sheet" => text(cell),
        _ => cell,
    }
}

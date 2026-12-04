use super::{Level, Levels, elevation_label};
use crate::{localization, theme};
use eframe::egui::{self, Align, Align2, Color32, FontId, Rect, RichText, Stroke, pos2, vec2};
use multicad_core::document::EntityId;

const LABEL_PITCH: f32 = 23.;
const TICK_WIDTH: f32 = 8.;
const ACTIVE: Color32 = Color32::from_rgb(112, 215, 242);
const NEUTRAL: Color32 = Color32::from_rgb(186, 198, 211);

impl Levels {
    /// Camera-independent elevation scale, shared by every viewport layout.
    pub(crate) fn show_elevation_outline(
        &self,
        ui: &egui::Ui,
        viewport: Rect,
        active: Option<EntityId>,
    ) {
        let visible_height = (viewport.height() - 128.).min(320.);
        if viewport.width() < 235. || visible_height < LABEL_PITCH {
            return;
        }
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .filter_map(|row| {
                let elevation = row.elevation_mm.as_ref().ok().copied()?;
                (row.id.is_some() && elevation.is_finite()).then_some((row, elevation))
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        rows.sort_by(|(a, za), (b, zb)| {
            zb.total_cmp(za)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        let width = (viewport.width() * 0.39).clamp(112., 174.);
        let height = (rows.len() as f32 * LABEL_PITCH)
            .max(visible_height.min(if rows.len() == 1 { LABEL_PITCH } else { 320. }));
        let scroll = height > visible_height;
        let id = ui.id().with(("architecture-elevation", self.stamp.0));
        egui::Area::new(id)
            .order(egui::Order::Foreground)
            .fixed_pos(viewport.left_top() + vec2(12., 44.))
            .constrain(false)
            .movable(false)
            .sense(egui::Sense::hover())
            .show(ui.ctx(), |ui| {
                ui.set_clip_rect(viewport);
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .corner_radius(6)
                    .inner_margin(8)
                    .show(ui, |ui| {
                        ui.set_width(width - 16.);
                        ui.label(RichText::new(localization::text("Elevation")).strong());
                        ui.add_space(3.);
                        if scroll {
                            let follow_active = ui.data_mut(|data| {
                                let previous = data.get_temp::<Option<EntityId>>(id);
                                data.insert_temp(id, active);
                                previous != Some(active)
                            });
                            egui::ScrollArea::vertical()
                                .max_height(visible_height)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    paint_outline(ui, &rows, height, active, follow_active)
                                });
                        } else {
                            paint_outline(ui, &rows, height, active, false);
                        }
                    });
            });
    }
}

fn paint_outline(
    ui: &mut egui::Ui,
    rows: &[(&Level, f64)],
    height: f32,
    active: Option<EntityId>,
    follow_active: bool,
) {
    let (canvas, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let plot = canvas.shrink2(vec2(0., LABEL_PITCH * 0.5));
    let high = rows[0].1;
    let low = rows[rows.len() - 1].1;
    let span = high - low;
    let ticks: Vec<_> = rows
        .iter()
        .map(|(_, elevation)| {
            if span > 0. {
                plot.top() + ((high - elevation) / span) as f32 * plot.height()
            } else {
                plot.center().y
            }
        })
        .collect();
    let mut previous = plot.top() - LABEL_PITCH;
    let mut labels: Vec<_> = ticks
        .iter()
        .map(|&y| {
            previous = y.max(previous + LABEL_PITCH);
            previous
        })
        .collect();
    let mut next = plot.bottom() + LABEL_PITCH;
    for label in labels.iter_mut().rev() {
        *label = label.min(next - LABEL_PITCH);
        next = *label;
    }

    let painter = ui.painter_at(canvas);
    let axis = canvas.left() + 3.;
    painter.line_segment(
        [pos2(axis, ticks[0]), pos2(axis, ticks[ticks.len() - 1])],
        Stroke::new(1., theme::BORDER),
    );
    for selected_pass in [false, true] {
        for ((row, elevation), (&tick, &label)) in rows.iter().zip(ticks.iter().zip(&labels)) {
            let selected = active == row.id;
            if selected != selected_pass {
                continue;
            }
            let color = if selected { ACTIVE } else { NEUTRAL };
            let tail = axis + TICK_WIDTH;
            painter.line_segment(
                [pos2(axis, tick), pos2(tail, tick)],
                Stroke::new(if selected { 2. } else { 1. }, color),
            );
            let start = tail + 10.;
            painter.line_segment(
                [pos2(tail, tick), pos2(start - 3., label)],
                Stroke::new(1., color),
            );

            let value = elevation_label(*elevation);
            let font = FontId::proportional(11.);
            let number = painter.layout_no_wrap(value.clone(), font.clone(), color);
            painter.text(
                pos2(canvas.right(), label),
                Align2::RIGHT_CENTER,
                &value,
                font,
                color,
            );
            let row_rect = Rect::from_min_max(
                pos2(start, label - LABEL_PITCH * 0.5),
                pos2(canvas.right(), label + LABEL_PITCH * 0.5),
            );
            let name_rect = Rect::from_min_max(
                row_rect.min,
                pos2(
                    (canvas.right() - number.size().x - 6.).max(start),
                    row_rect.bottom(),
                ),
            );
            let name = RichText::new(&row.name).size(12.).color(color);
            let name = if selected { name.strong() } else { name };
            let response = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(name_rect)
                        .layout(egui::Layout::left_to_right(Align::Center)),
                    |ui| ui.add(egui::Label::new(name).truncate()),
                )
                .inner;
            let detail = if selected {
                localization::localized_format!(
                    "{} · {value} · Active level",
                    "{} · {value} · Aktive Ebene",
                    row.name
                )
            } else {
                format!("{} · {value}", row.name)
            };
            let accessible = localization::localized_format!("Level {detail}", "Ebene {detail}");
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_label(accessible));
            response.on_hover_text(detail);
            if selected && follow_active {
                ui.scroll_to_rect(row_rect, Some(Align::Center));
            }
        }
    }
}

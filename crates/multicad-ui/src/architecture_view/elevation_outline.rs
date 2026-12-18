use super::{Level, Levels, elevation_label};
use crate::{camera::Camera, localization, theme};
use eframe::egui::{self, Align, Align2, Color32, FontId, Rect, RichText, Stroke, pos2, vec2};
use multicad_core::document::EntityId;

const LABEL_PITCH: f32 = 44.;
const LINE_HEIGHT: f32 = 13.;
const TICK_WIDTH: f32 = 8.;
const ACTIVE: Color32 = Color32::from_rgb(112, 215, 242);
const NEUTRAL: Color32 = Color32::from_rgb(186, 198, 211);

pub(super) fn level_color(selected: bool) -> Color32 {
    if selected { ACTIVE } else { NEUTRAL }
}

impl Level {
    fn wall_height(&self, elevation: f64) -> f64 {
        self.wall_top_mm
            .map(|top| top - elevation)
            .filter(|height| *height > 0.)
            .or(self.height_mm)
            .unwrap_or_default()
    }
}

impl Levels {
    /// A side elevation can show Z directly. Keep each line at its projected
    /// height even when the origin is outside the viewport or the camera rolls.
    pub(crate) fn paint_side_levels(
        &self,
        painter: &egui::Painter,
        camera: Camera,
        rect: Rect,
        active: Option<EntityId>,
    ) -> bool {
        let [right, up, eye] = camera.basis();
        if camera.perspective || eye[2].abs() > 1e-5 {
            return false;
        }
        let painter = painter.with_clip_rect(rect);
        let vertical = vec2(right[2], -up[2]);
        let along = vec2(-vertical.y, vertical.x);
        let mut occupied = Vec::new();
        for selected in [true, false] {
            for row in &self.rows {
                if row.id.is_none() || (row.id == active) != selected {
                    continue;
                }
                let Ok(z) = row.elevation_mm else {
                    continue;
                };
                let center =
                    rect.center() + vertical * ((z as f32 - camera.target[2]) * camera.scale);
                let half = if along.x.abs() > 0.5 {
                    rect.width()
                } else {
                    rect.height()
                } / 2.;
                let mut ends = [center - along * half, center + along * half];
                if !center.is_finite() || !rect.contains(center) {
                    continue;
                }
                let color = level_color(selected);
                let ink = color.gamma_multiply(if selected { 0.72 } else { 0.48 });
                painter.extend(egui::Shape::dashed_line(
                    &ends,
                    Stroke::new(1.25, ink),
                    8.,
                    5.,
                ));
                if ends[0].x + ends[0].y > ends[1].x + ends[1].y {
                    ends.swap(0, 1);
                }
                let text = format!("{} · {}", row.name, elevation_label(z));
                let font = FontId::proportional(10.);
                let galley = painter.layout_no_wrap(text, font, color);
                let size = galley.size() + vec2(10., 4.);
                let origin = ends[0]
                    + if along.x.abs() > 0.5 {
                        vec2(6., -size.y - 1.)
                    } else {
                        vec2(2., 6.)
                    };
                let label = Rect::from_min_size(origin, size);
                if rect.contains_rect(label) && !occupied.iter().any(|r: &Rect| r.intersects(label))
                {
                    painter.rect_filled(label, 3., theme::PANEL.gamma_multiply(0.90));
                    painter.galley(label.min + vec2(5., 2.), galley, color);
                    occupied.push(label);
                }
            }
        }
        true
    }

    /// Camera-independent scale for a single three-dimensional view.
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
        if rows.is_empty() && self.ground_mm.is_none() {
            return;
        }
        rows.sort_by(|(a, za), (b, zb)| {
            zb.total_cmp(za)
                .then_with(|| a.name.cmp(&b.name))
                .then_with(|| a.id.cmp(&b.id))
        });
        let width = (viewport.width() * 0.28).clamp(112., 132.);
        let count = (rows.len() + usize::from(self.ground_mm.is_some())) as f32;
        let height = (count * LABEL_PITCH).max(visible_height.min(104. + 84. * count));
        let scroll = height > visible_height;
        let id = ui.id().with(("architecture-elevation", self.stamp.0));
        egui::Area::new(id)
            .fade_in(false)
            .order(egui::Order::Foreground)
            .fixed_pos(viewport.left_top() + vec2(12., 44.))
            .constrain(false)
            .movable(false)
            .sense(egui::Sense::hover())
            .show(ui.ctx(), |ui| {
                ui.set_clip_rect(viewport);
                let backdrop = ui.painter().add(egui::Shape::Noop);
                let frame = egui::Frame::new()
                    .fill(theme::PANEL.gamma_multiply(0.78))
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
                                    paint_outline(
                                        ui,
                                        &rows,
                                        self.ground_mm,
                                        height,
                                        active,
                                        follow_active,
                                    )
                                });
                        } else {
                            paint_outline(ui, &rows, self.ground_mm, height, active, false);
                        }
                    });
                let clip = frame.response.rect.shrink(1.);
                let painter = ui.painter_at(clip);
                painter.set(
                    backdrop,
                    crate::viewport::elevation_backdrop(
                        viewport,
                        clip,
                        ui.ctx().cumulative_pass_nr(),
                    ),
                );
            });
    }
}

fn paint_outline(
    ui: &mut egui::Ui,
    rows: &[(&Level, f64)],
    ground_mm: Option<f64>,
    height: f32,
    active: Option<EntityId>,
    follow_active: bool,
) {
    let (canvas, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
    let plot = canvas.shrink2(vec2(0., LABEL_PITCH * 0.5));
    let high = rows
        .iter()
        .map(|(row, z)| z + row.wall_height(*z))
        .chain(ground_mm)
        .fold(f64::NEG_INFINITY, f64::max);
    let low = rows
        .iter()
        .map(|(row, z)| z - row.slab_thickness_mm.unwrap_or_default())
        .chain(ground_mm)
        .fold(f64::INFINITY, f64::min);
    let span = high - low;
    let project = |z: f64| {
        if span > 0. {
            plot.top() + ((high - z) / span) as f32 * plot.height()
        } else {
            plot.center().y
        }
    };
    let ticks: Vec<_> = rows.iter().map(|(_, z)| project(*z)).collect();
    let painter = ui.painter_at(canvas);
    let axis = canvas.left() + 3.;
    let scale = plot.height() / span.max(0.001) as f32;
    let depths: Vec<_> = rows
        .iter()
        .map(|(row, _)| (row.slab_thickness_mm.unwrap_or_default() as f32 * scale).max(1.5))
        .collect();
    // Ground participates in label spacing only. It never bounds a wall
    // or acquires a slab, even if a floor sits exactly at grade.
    let mut labels: Vec<_> = ticks
        .iter()
        .zip(&depths)
        .map(|(&tick, &depth)| tick + depth * 0.5)
        .collect();
    let ground = ground_mm.map(|z| {
        let slot = rows.partition_point(|(_, elevation)| *elevation >= z);
        labels.insert(slot, project(z));
        (slot, z)
    });
    let mut previous = plot.top() - LABEL_PITCH;
    for label in &mut labels {
        *label = label.max(previous + LABEL_PITCH);
        previous = *label;
    }
    let mut next = plot.bottom() + LABEL_PITCH;
    for label in labels.iter_mut().rev() {
        *label = label.min(next - LABEL_PITCH);
        next = *label;
    }

    let ground = ground.map(|(slot, z)| (slot, z, labels.remove(slot)));

    // The vertical datum stops at each slab face. Keep the section open at both ends.
    for (pair, depth) in ticks.windows(2).zip(&depths) {
        if pair[0] + depth < pair[1] {
            painter.line_segment(
                [pos2(axis, pair[0] + depth), pos2(axis, pair[1])],
                Stroke::new(1., theme::BORDER),
            );
        }
    }
    for selected_pass in [false, true] {
        for (index, ((row, elevation), (&tick, &label))) in
            rows.iter().zip(ticks.iter().zip(&labels)).enumerate()
        {
            let selected = active == row.id;
            if selected != selected_pass {
                continue;
            }
            let color = level_color(selected);
            let tail = axis + TICK_WIDTH;
            let slab = Rect::from_min_size(pos2(axis, tick), vec2(TICK_WIDTH, depths[index]));
            painter.rect_filled(slab, 0., color.gamma_multiply(0.2));
            painter.line_segment(
                [slab.left_bottom(), slab.right_bottom()],
                Stroke::new(1., color),
            );
            let height = row.wall_height(*elevation);
            let mut top = tick - height as f32 * scale;
            if index > 0 {
                top = top.max(ticks[index - 1] + depths[index - 1]).min(tick);
            }
            painter.line_segment(
                [pos2(axis, tick), pos2(axis, top)],
                Stroke::new(1., color.gamma_multiply(0.7)),
            );
            if index == 0 || top > ticks[index - 1] + depths[index - 1] + 0.01 {
                painter.line_segment(
                    [pos2(axis - 2., top), pos2(tail + 2., top)],
                    Stroke::new(1., color),
                );
            }
            painter.line_segment(
                [pos2(axis, tick), pos2(tail, tick)],
                Stroke::new(if selected { 2. } else { 1. }, color),
            );
            let start = tail + 6.;
            let name_y = label - LINE_HEIGHT * 0.5;
            let value_y = label + LINE_HEIGHT * 0.5;
            painter.line_segment(
                [pos2(tail, slab.center().y), pos2(start - 3., label)],
                Stroke::new(1., color),
            );

            let row_rect = Rect::from_min_max(
                pos2(start, label - LABEL_PITCH * 0.5),
                pos2(canvas.right(), label + LABEL_PITCH * 0.5),
            );
            let name_rect = Rect::from_center_size(
                pos2(row_rect.center().x, name_y),
                vec2(row_rect.width(), LINE_HEIGHT),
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
            let text_painter = painter.with_clip_rect(row_rect);
            let value = elevation_label(*elevation);
            text_painter.text(
                pos2(start, value_y),
                Align2::LEFT_CENTER,
                &value,
                FontId::proportional(11.),
                color,
            );
            let height = elevation_label(height);
            // Where a wall meets the next slab its height would overlap
            // the next floor name. Keep the datum exact and lead to the
            // nearest free line between the two floor labels.
            let above = if index == 0 {
                canvas.top() + 6.
            } else {
                labels[index - 1] + 21.
            };
            let mut wall_y = top.max(above).min(label - 21.);
            if let Some((slot, _, ground_y)) = ground
                && slot == index
                && (wall_y - ground_y).abs() < 21.
            {
                wall_y = if wall_y <= ground_y && ground_y - 21. >= above {
                    ground_y - 21.
                } else {
                    ground_y + 21.
                };
            }
            if (wall_y - top).abs() > 0.5 {
                painter.line_segment(
                    [pos2(axis, top), pos2(start - 3., wall_y)],
                    Stroke::new(1., color.gamma_multiply(0.7)),
                );
            }
            painter.text(
                pos2(start, wall_y),
                Align2::LEFT_CENTER,
                localization::localized_format!("Wall {height}", "Wand {height}"),
                FontId::proportional(10.),
                color,
            );
            let mut detail = format!("{} · {value}", row.name);
            if let Some(thickness) = row.slab_thickness_mm {
                let thickness = elevation_label(thickness);
                detail = localization::localized_format!(
                    "{detail} · Slab thickness {thickness}",
                    "{detail} · Plattendicke {thickness}"
                );
            }
            let accessible_detail = if selected {
                localization::localized_format!(
                    "{detail} · Active level",
                    "{detail} · Aktive Ebene"
                )
            } else {
                detail.clone()
            };
            let accessible = localization::localized_format!(
                "Level {accessible_detail}",
                "Ebene {accessible_detail}"
            );
            ui.ctx()
                .accesskit_node_builder(response.id, |node| node.set_label(accessible));
            response.on_hover_text(localization::localized_format!(
                "{detail} · Wall height {height}",
                "{detail} · Wandhöhe {height}"
            ));
            if selected && follow_active {
                ui.scroll_to_rect(row_rect, Some(Align::Center));
            }
        }
    }
    if let Some((_, z, label)) = ground {
        let y = project(z);
        let green = Color32::from_rgb(157, 213, 147);
        let tail = axis + TICK_WIDTH + 2.;
        painter.line_segment([pos2(axis - 3., y), pos2(tail, y)], Stroke::new(1.5, green));
        for x in [axis, axis + 4., axis + 8.] {
            painter.line_segment([pos2(x, y), pos2(x - 3., y + 4.)], Stroke::new(1., green));
        }
        let start = axis + TICK_WIDTH + 6.;
        painter.line_segment(
            [pos2(tail, y), pos2(start - 2., label)],
            Stroke::new(1., green),
        );
        let name = localization::text("Site ground");
        let value = elevation_label(z);
        for (text, offset, size) in [(name, -0.5, 12.), (value.as_str(), 0.5, 11.)] {
            painter.text(
                pos2(start, label + LINE_HEIGHT * offset),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(size),
                green,
            );
        }
        let area = Rect::from_min_max(
            pos2(start, label - LINE_HEIGHT),
            pos2(canvas.right(), label + LINE_HEIGHT),
        );
        ui.interact(area, ui.id().with("site-ground"), egui::Sense::hover())
            .widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Label,
                    true,
                    format!("{name} · {value}"),
                )
            });
    }
}

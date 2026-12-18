//! View-only Architecture sections use the complete scene, even after a cut.
use super::*;
use crate::{architecture_view::elevation_label, localization::text, theme};

fn axis_range(bounds: [[f64; 3]; 2], axis: usize) -> Option<[f64; 2]> {
    let [low, high] = bounds.map(|p| p[axis]);
    (low < high && low >= -1e7 && high <= 1e7).then_some([low, high])
}

impl SectionView {
    fn slider_range(&self) -> Option<[f64; 2]> {
        axis_range(self.architecture_bounds?, self.axis)
    }

    fn full_extent(&self, range: [f64; 2]) -> f64 {
        if self.flipped { range[0] } else { range[1] }
    }

    pub(super) fn at_full_extent(&self) -> bool {
        self.slider_range()
            .is_some_and(|range| self.offset_mm == self.full_extent(range))
    }

    pub(super) fn reverse_side(&mut self) {
        let full = self.reference.is_none() && self.at_full_extent();
        self.flipped = !self.flipped;
        if full && let Some(range) = self.slider_range() {
            self.offset_mm = self.full_extent(range);
        }
    }

    fn select_axis(&mut self, axis: usize) {
        if self.axis == axis {
            return;
        }
        // Keep the thumb in place across axes with different spans and origins.
        if let Some(bounds) = self.architecture_bounds
            && let Some([low, high]) = axis_range(bounds, axis)
        {
            self.offset_mm = match self.slider_range() {
                Some([a, b]) => egui::remap_clamp(self.offset_mm, a..=b, low..=high),
                None => self.full_extent([low, high]),
            };
        }
        self.axis = axis;
    }

    pub(super) fn axis_buttons(&mut self, ui: &mut egui::Ui) {
        for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
            let available = self
                .architecture_bounds
                .is_none_or(|b| axis_range(b, axis).is_some());
            if ui
                .add_enabled(
                    available,
                    egui::Button::selectable(self.axis == axis, label)
                        .min_size(egui::vec2(26., 24.)),
                )
                .on_hover_text(crate::localization::localized_format!(
                    "Section perpendicular to {label}",
                    "Schnitt senkrecht zu {label}"
                ))
                .clicked()
            {
                self.select_axis(axis);
            }
        }
    }

    fn update_bounds(&mut self, bounds: [[f64; 3]; 2], previous: &mut Option<Self>) -> bool {
        let Some(default_axis) = [2, 0, 1]
            .into_iter()
            .find(|&i| axis_range(bounds, i).is_some())
        else {
            return false;
        };
        if previous.is_none() {
            *previous = Some(std::mem::replace(
                self,
                Self {
                    enabled: true,
                    axis: default_axis,
                    offset_mm: bounds[1][default_axis],
                    ..Self::default()
                },
            ));
        }
        let full = self.at_full_extent();
        self.architecture_bounds = Some(bounds);
        if self.slider_range().is_none() {
            self.select_axis(default_axis);
        }
        let [low, high] = bounds.map(|point| point[self.axis]);
        self.offset_mm = if full {
            self.full_extent([low, high])
        } else {
            self.offset_mm.clamp(low, high)
        };
        self.enabled && self.reference.is_none()
    }

    pub(crate) fn architecture_slider(
        &mut self,
        ui: &egui::Ui,
        bounds: [[f64; 3]; 2],
        previous: &mut Option<Self>,
    ) {
        if !self.update_bounds(bounds, previous) {
            return;
        }
        let rect = ui.available_rect_before_wrap();
        // Clear the compass above and the camera toolbar below.
        let length = (rect.height() - 260.).min(355.);
        if length < 48. || rect.width() < 150. {
            return;
        }
        egui::Area::new(ui.id().with("architecture-section"))
            .fade_in(false)
            .movable(false)
            .sense(egui::Sense::hover())
            .constrain(false)
            .pivot(Align2::RIGHT_CENTER)
            .fixed_pos(rect.right_center() + egui::vec2(-10., 28.))
            .show(ui.ctx(), |ui| {
                ui.set_clip_rect(rect);
                ui.set_width(88.);
                ui.vertical_centered(|ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        self.axis_buttons(ui);
                    });
                    let [low, high] = bounds.map(|p| p[self.axis]);
                    let caption = text(["Cut X", "Cut Y", "Cut height"][self.axis]);
                    let width = ui
                        .spacing()
                        .interact_size
                        .y
                        .max(ui.text_style_height(&egui::TextStyle::Body));
                    let slider = ui
                        .allocate_ui_with_layout(
                            egui::vec2(width + 10., length + 10.),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                egui::Frame::new()
                                    .fill(theme::PANEL.gamma_multiply(0.9))
                                    .corner_radius(14)
                                    .inner_margin(5)
                                    .show(ui, |ui| {
                                        ui.spacing_mut().slider_width = length;
                                        ui.add(
                                            egui::Slider::new(&mut self.offset_mm, low..=high)
                                                .vertical()
                                                .smart_aim(false)
                                                .trailing_fill(true)
                                                .show_value(false),
                                        )
                                    })
                                    .inner
                            },
                        )
                        .inner;
                    let label = egui::Frame::new()
                        .fill(theme::PANEL.gamma_multiply(0.94))
                        .corner_radius(5)
                        .inner_margin(5)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 1.;
                            let name = ui.small(caption);
                            ui.label(
                                egui::RichText::new(elevation_label(if high - low > 1000. {
                                    self.offset_mm.round()
                                } else {
                                    self.offset_mm
                                }))
                                .size(12.)
                                .color(Color32::from_rgb(112, 215, 242)),
                            );
                            name
                        });
                    slider.labelled_by(label.inner.id).on_hover_text(caption);
                    if label
                        .response
                        .interact(egui::Sense::click())
                        .on_hover_text(text("Show full model"))
                        .clicked()
                    {
                        self.offset_mm = self.full_extent([low, high]);
                        ui.ctx().request_repaint();
                    }
                });
            });
    }
}

//! Horizontal, view-only Architecture cut. Always measure the complete input
//! scene so the slider can bring back geometry it has just hidden.
use super::*;
use crate::{architecture_view::elevation_label, localization::text, theme};

impl SectionView {
    fn height_limits(&mut self, bounds: [[f64; 3]; 2], previous: &mut Option<Self>) -> bool {
        let [bottom, top] = bounds.map(|p| p[2]);
        if !(bottom < top && bottom >= -1e7 && top <= 1e7) {
            return false;
        }
        if previous.is_none() {
            *previous = Some(std::mem::replace(
                self,
                Self {
                    enabled: true,
                    axis: 2,
                    offset_mm: top,
                    ..Self::default()
                },
            ));
        }
        let old = self.height_range.replace([bottom, top]);
        if !self.enabled || self.axis != 2 || self.reference.is_some() {
            return false;
        }
        // New storeys and taller previews remain visible at full height.
        if let Some([low, high]) = old {
            if self.offset_mm == high && !self.flipped {
                self.offset_mm = top;
            } else if self.offset_mm == low && self.flipped {
                self.offset_mm = bottom;
            }
        }
        self.offset_mm = self.offset_mm.clamp(bottom, top);
        true
    }

    pub(crate) fn height_slider(
        &mut self,
        ui: &egui::Ui,
        bounds: [[f64; 3]; 2],
        previous: &mut Option<Self>,
    ) {
        if !self.height_limits(bounds, previous) {
            return;
        }
        let rect = ui.available_rect_before_wrap();
        // Clear the compass above and the camera toolbar below.
        let length = (rect.height() - 230.).min(355.);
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
                let [low, high] = bounds.map(|p| p[2]);
                let caption = text("Cut height");
                ui.set_width(88.);
                ui.vertical_centered(|ui| {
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
                        self.offset_mm = if self.flipped { low } else { high };
                        ui.ctx().request_repaint();
                    }
                });
            });
    }
}

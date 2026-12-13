//! View-only clipping. It never creates a manufacturing face or modifies source.
mod reference;
use super::Ray;
use crate::{
    camera::Camera,
    icons::{self, Icon},
};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Stroke};
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionPlane {
    normal: [f64; 3],
    offset_mm: f64,
}
impl SectionPlane {
    /// Retain the half-space normal · world >= offset_mm. Offset is the signed
    /// distance from the origin, independent of the input normal's magnitude.
    pub fn new(normal: [f64; 3], offset_mm: f64) -> Result<Self, String> {
        let length = normal.iter().map(|v| v * v).sum::<f64>().sqrt();
        if !length.is_finite() || length < 1e-12 || !offset_mm.is_finite() || offset_mm.abs() > 1e7
        {
            return Err("Invalid section plane".into());
        }
        Ok(Self {
            normal: normal.map(|v| v / length),
            offset_mm,
        })
    }
    fn signed(self, p: [f64; 3]) -> f64 {
        self.normal
            .into_iter()
            .zip(p)
            .map(|(a, b)| a * b)
            .sum::<f64>()
            - self.offset_mm
    }
    pub fn contains(self, p: [f64; 3]) -> bool {
        self.signed(p) >= 0.
    }
    pub fn clip_segment(self, a: [f64; 3], b: [f64; 3]) -> Option<[[f64; 3]; 2]> {
        let da = self.signed(a);
        let db = self.signed(b);
        if da < 0. && db < 0. {
            return None;
        }
        let mut result = [a, b];
        if (da < 0.) != (db < 0.) {
            let t = da / (da - db);
            result[usize::from(db < 0.)] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
        }
        Some(result)
    }
    pub(super) fn ray_interval(self, ray: Ray) -> Option<(f64, f64)> {
        let origin = self.signed(ray.origin());
        let slope = self
            .normal
            .into_iter()
            .zip(ray.direction())
            .map(|(a, b)| a * b)
            .sum::<f64>();
        if slope.abs() < 1e-12 {
            return (origin >= 0.).then_some((0., f64::INFINITY));
        }
        let crossing = -origin / slope;
        if slope > 0. {
            Some((crossing.max(0.), f64::INFINITY))
        } else {
            (crossing >= 0.).then_some((0., crossing))
        }
    }
    pub(super) fn uniform(self) -> [f32; 4] {
        [
            self.normal[0] as f32,
            self.normal[1] as f32,
            self.normal[2] as f32,
            self.offset_mm as f32,
        ]
    }
}
#[derive(Clone, Default)]
pub struct SectionView {
    reference: Option<reference::Reference>,
    enabled: bool,
    axis: usize,
    offset_mm: f64,
    flipped: bool,
}
impl SectionView {
    pub fn plane(&self) -> Option<SectionPlane> {
        if !self.enabled {
            return None;
        }
        if let Some(reference) = &self.reference {
            return reference.plane(self.flipped);
        }
        let sign = if self.flipped { -1. } else { 1. };
        SectionPlane::new(
            std::array::from_fn(|i| if i == self.axis { sign } else { 0. }),
            self.offset_mm * sign,
        )
        .ok()
    }
    pub fn control(&mut self, ui: &mut egui::Ui, bounds: Option<[[f64; 3]; 2]>) {
        self.popup(ui, bounds, None);
    }
    pub(crate) fn model_control(
        &mut self,
        ui: &mut egui::Ui,
        bounds: Option<[[f64; 3]; 2]>,
        session: &mut multicad_core::commands::Session,
        can_edit: bool,
    ) {
        self.popup(ui, bounds, Some((session, can_edit)));
    }
    fn popup(
        &mut self,
        ui: &mut egui::Ui,
        bounds: Option<[[f64; 3]; 2]>,
        context: Option<(&mut multicad_core::commands::Session, bool)>,
    ) {
        let button = icons::compact_button(
            ui,
            Icon::Section,
            if self.enabled {
                "Section view · active"
            } else {
                "Section view"
            },
        );
        egui::Popup::menu(&button)
            .align(egui::RectAlign::TOP_END)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.strong(crate::localization::text("Section view"));
                ui.checkbox(
                    &mut self.enabled,
                    crate::localization::text("Enable section"),
                )
                .on_hover_text(crate::localization::text(
                    "Clip the display; source geometry and exports stay unchanged",
                ));
                if let Some((session, can_edit)) = context {
                    ui.set_min_width(245.);
                    self.reference_controls(ui, session, can_edit);
                }
                if self.reference.is_none() {
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::text("Normal"));
                        for (axis, label) in ["X", "Y", "Z"].into_iter().enumerate() {
                            ui.selectable_value(
                                &mut self.axis,
                                axis,
                                crate::localization::text(label),
                            )
                            .on_hover_text(
                                crate::localization::localized_format!(
                                    "Section perpendicular to {label}",
                                    "Schnitt senkrecht zu {label}"
                                ),
                            );
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(crate::localization::text("Position · mm"));
                        ui.add(
                            egui::DragValue::new(&mut self.offset_mm)
                                .range(-1e7..=1e7)
                                .speed(0.5),
                        )
                        .on_hover_text(crate::localization::text(
                            "World coordinate of the clipping plane",
                        ));
                    });
                    if ui
                        .add_enabled(
                            bounds.is_some(),
                            egui::Button::new(crate::localization::text("Center in model")),
                        )
                        .on_hover_text(crate::localization::text(
                            "Place the section through the middle of the scene bounds",
                        ))
                        .clicked()
                        && let Some(bounds) = bounds
                    {
                        self.offset_mm = (bounds[0][self.axis] + bounds[1][self.axis]) * 0.5;
                        self.enabled = true;
                    }
                }
                ui.checkbox(
                    &mut self.flipped,
                    crate::localization::text("Reverse visible side"),
                )
                .on_hover_text(crate::localization::text(
                    "Keep the other side of the plane",
                ));
                ui.small(crate::localization::text(
                    "Display cut only · uncapped · no source changes",
                ));
            });
    }
    pub fn overlay(
        &self,
        painter: &egui::Painter,
        camera: Camera,
        rect: Rect,
        bounds: Option<[[f64; 3]; 2]>,
    ) {
        let (Some(_), Some(bounds)) = (self.plane(), bounds) else {
            return;
        };
        if let Some(reference) = &self.reference {
            painter.text(
                rect.left_bottom() + egui::vec2(14., -14.),
                Align2::LEFT_BOTTOM,
                format!("Section · {}", reference.name),
                FontId::proportional(11.),
                Color32::from_rgb(94, 205, 215),
            );
            return;
        }
        let axes: Vec<_> = (0..3).filter(|i| *i != self.axis).collect();
        let corners: [[f64; 3]; 4] = std::array::from_fn(|corner| {
            std::array::from_fn(|i| {
                if i == self.axis {
                    self.offset_mm
                } else {
                    let dimension = usize::from(i == axes[1]);
                    let side = if dimension == 0 {
                        usize::from(corner == 1 || corner == 2)
                    } else {
                        usize::from(corner >= 2)
                    };
                    bounds[side][i]
                }
            })
        });
        let color = Color32::from_rgb(94, 205, 215);
        for i in 0..4 {
            if let Some(segment) = camera.segment(corners[i], corners[(i + 1) % 4], rect) {
                painter.line_segment(segment, Stroke::new(1., color));
            }
        }
        painter.text(
            rect.left_bottom() + egui::vec2(14., -14.),
            Align2::LEFT_BOTTOM,
            format!(
                "Section {} = {:.2} mm · display only",
                ["X", "Y", "Z"][self.axis],
                self.offset_mm
            ),
            FontId::proportional(11.),
            color,
        );
    }
}

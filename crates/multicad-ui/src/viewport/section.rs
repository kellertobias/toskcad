//! View-only clipping. It never creates a manufacturing face or modifies source.
mod height;
mod reference;
use super::{Ray, Scene};
use multicad_core::document::{Document, EntityId};
use std::{collections::BTreeSet, sync::Arc};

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
    pub(super) fn coefficients(self) -> [f64; 4] {
        let [x, y, z] = self.normal;
        [x, y, z, self.offset_mm]
    }
    pub(super) fn signed(self, p: [f64; 3]) -> f64 {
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
#[derive(Clone)]
struct CachedCut {
    source: Arc<Scene>,
    plane: SectionPlane,
    scope: Option<BTreeSet<EntityId>>,
    result: Result<Arc<Scene>, String>,
}

#[derive(Clone, Default)]
pub struct SectionView {
    reference: Option<reference::Reference>,
    scope: Option<BTreeSet<EntityId>>,
    cache: Option<Arc<CachedCut>>,
    enabled: bool,
    axis: usize,
    offset_mm: f64,
    flipped: bool,
    height_range: Option<[f64; 2]>,
}
impl SectionView {
    pub fn plane(&self) -> Option<SectionPlane> {
        // Prepared meshes already include the cut. A second global shader
        // plane would incorrectly clip everything outside the selection.
        if self.cache.is_some() {
            None
        } else {
            self.requested_plane()
        }
    }
    fn requested_plane(&self) -> Option<SectionPlane> {
        if !self.enabled {
            return None;
        }
        if let Some(reference) = &self.reference {
            return reference.plane(self.flipped);
        }
        // Architecture starts at the roof and cuts downwards. At the full
        // extent keep the original scene, including pick and preview data.
        let downward = self.height_range.is_some() && self.axis == 2;
        if let Some([bottom, top]) = self.height_range
            && self.axis == 2
            && ((!self.flipped && self.offset_mm >= top)
                || (self.flipped && self.offset_mm <= bottom))
        {
            return None;
        }
        let sign = if self.flipped != downward { -1. } else { 1. };
        SectionPlane::new(
            std::array::from_fn(|i| if i == self.axis { sign } else { 0. }),
            self.offset_mm * sign,
        )
        .ok()
    }
    pub(crate) fn apply(
        &mut self,
        scene: Option<Arc<Scene>>,
        doc: &Document,
        active: bool,
    ) -> Option<Arc<Scene>> {
        let (Some(source), Some(plane)) =
            (scene.as_ref().filter(|_| active), self.requested_plane())
        else {
            self.cache = None;
            return scene;
        };
        if !self.cache.as_ref().is_some_and(|c| {
            Arc::ptr_eq(&c.source, source) && c.plane == plane && c.scope == self.scope
        }) {
            self.cache = Some(Arc::new(CachedCut {
                source: source.clone(),
                plane,
                scope: self.scope.clone(),
                result: source.sectioned(doc, plane, self.scope.as_ref()),
            }));
        }
        self.cache
            .as_ref()
            .unwrap()
            .result
            .as_ref()
            .ok()
            .cloned()
            .or(scene)
    }
    /// Tools can query an upstream producer while the viewport shows
    /// a later preview. Apply the same scope without altering its references.
    pub(crate) fn pick_scene(
        &self,
        source: Arc<Scene>,
        doc: &Document,
    ) -> Result<Arc<Scene>, String> {
        let Some(cache) = &self.cache else {
            return Ok(source);
        };
        if Arc::ptr_eq(&cache.source, &source) {
            return cache.result.clone();
        }
        source.sectioned(doc, cache.plane, cache.scope.as_ref())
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
        selection: &BTreeSet<EntityId>,
    ) {
        self.popup(ui, bounds, Some((session, can_edit, selection)));
    }
    fn popup(
        &mut self,
        ui: &mut egui::Ui,
        bounds: Option<[[f64; 3]; 2]>,
        context: Option<(
            &mut multicad_core::commands::Session,
            bool,
            &BTreeSet<EntityId>,
        )>,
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
                if let Some((session, can_edit, selection)) = context {
                    ui.set_min_width(245.);
                    self.reference_controls(ui, session, can_edit);
                    ui.separator();
                    ui.label("Cut scope");
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(self.scope.is_none(), "Whole model")
                            .clicked()
                        {
                            self.scope = None;
                        }
                        if ui
                            .add_enabled(
                                !selection.is_empty(),
                                egui::Button::selectable(self.scope.is_some(), "Use selection"),
                            )
                            .on_disabled_hover_text(
                                "Select parts or groups in the model tree first",
                            )
                            .clicked()
                        {
                            self.scope = Some(selection.clone());
                            self.enabled = true;
                        }
                    });
                    if let Some(scope) = &mut self.scope {
                        ui.small(format!("{} selected · includes members", scope.len()));
                        egui::ScrollArea::vertical().max_height(90.).show(ui, |ui| {
                            scope.retain(|id| {
                                let label = if *id == session.document().id() {
                                    session.document().name()
                                } else {
                                    session
                                        .document()
                                        .get(*id)
                                        .map_or("Missing source", |e| e.name.as_str())
                                };
                                let mut keep = true;
                                ui.push_id(id, |ui| ui.checkbox(&mut keep, label));
                                keep
                            });
                        });
                        if ui
                            .add_enabled(!selection.is_empty(), egui::Button::new("Add selection"))
                            .clicked()
                        {
                            scope.extend(selection);
                        }
                    }
                    if let Some(cached) = &self.cache
                        && let Err(error) = &cached.result
                    {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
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
                    "Display cut only · no source changes",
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
        if self.height_range.is_some() && self.reference.is_none() && self.axis == 2 {
            return; // the slider already reports the cut height
        }
        let (Some(plane), Some(bounds)) = (self.requested_plane(), bounds) else {
            return;
        };
        let color = Color32::from_rgb(94, 205, 215);
        if self.reference.as_ref().is_none_or(|r| r.editing) {
            let [x, y, z, d] = plane.coefficients();
            let n = [x, y, z];
            let axis = (0..3)
                .max_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs()))
                .unwrap();
            let corners: [[f64; 3]; 4] = std::array::from_fn(|i| {
                let mut p = [0.; 3];
                p[(axis + 1) % 3] = bounds[usize::from(matches!(i, 1 | 2))][(axis + 1) % 3];
                p[(axis + 2) % 3] = bounds[usize::from(i >= 2)][(axis + 2) % 3];
                p[axis] = (d - multicad_core::sketch::dot(n, p)) / n[axis];
                p
            });
            for i in 0..4 {
                if let Some(s) = camera.segment(corners[i], corners[(i + 1) % 4], rect) {
                    painter.line_segment(s, Stroke::new(1., color));
                }
            }
        }

        let label = match &self.reference {
            Some(reference) => format!("Section · {}", reference.name),
            None => format!(
                "Section {} = {:.2} mm · display only",
                ["X", "Y", "Z"][self.axis],
                self.offset_mm
            ),
        };
        painter.text(
            rect.left_bottom() + egui::vec2(14., -14.),
            Align2::LEFT_BOTTOM,
            label,
            FontId::proportional(11.),
            color,
        );
    }
}

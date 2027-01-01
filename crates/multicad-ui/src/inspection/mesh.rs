//! Mesh distances are transient, revision-bound samples. They never enter the
//! exact-reference query, native worker, or pinned measurement definitions.
use super::{MeasurementInspector, MeasurementViewport, Session, Side, axis_components, egui};
use crate::localization::{localized_format, text};
use multicad_core::{
    document::{EntityData, EntityId},
    model::imports,
};

type Point = [f64; 3];

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub point: Point,
    pub vertex: bool,
}

#[derive(Default)]
pub(super) struct MeshProbe {
    source: Option<(EntityId, u64)>,
    pub available: bool,
    pub only: bool,
    pub enabled: bool,
    pub points: [Option<Sample>; 2],
    pub hover: Option<Sample>,
}

impl MeshProbe {
    pub fn clear(&mut self) {
        self.points = [None, None];
        self.hover = None;
    }

    pub fn result(&self) -> Option<(Point, Point, f64)> {
        let [Some(a), Some(b)] = self.points else {
            return None;
        };
        let distance = (0..3)
            .map(|i| (a.point[i] - b.point[i]).powi(2))
            .sum::<f64>()
            .sqrt();
        Some((a.point, b.point, distance))
    }
}

impl MeasurementInspector {
    pub(super) fn refresh_mesh(&mut self, s: &Session) {
        let d = s.document();
        let key = (d.id(), s.revision());
        if self.mesh.source == Some(key) {
            return;
        }
        let available = imports::mesh_references(d).next().is_some()
            || imports::step_sources(d).next().is_some();
        let only = available
            && !d
                .entities()
                .any(|e| matches!(e.data, EntityData::Part { .. }));
        if only || self.mesh.enabled {
            self.reset();
            self.seam_mode = false;
        }
        self.mesh.source = Some(key);
        self.mesh.only = only;
        self.mesh.available = available;
        self.mesh.enabled = only || (available && self.mesh.enabled);
    }

    pub(super) fn mesh_pointer(&mut self, s: &Session, view: MeasurementViewport<'_>) {
        self.mesh.hover = None;
        let Some(pointer) = view.pointer.filter(|p| view.rect.contains(*p)) else {
            return;
        };
        let Some(scene) = view.scene.filter(|scene| self.scene_current(s, scene)) else {
            return;
        };
        let Some((point, vertex)) =
            scene.pick_mesh_measurement(view.camera, view.rect, pointer, view.section)
        else {
            return;
        };
        let sample = Sample { point, vertex };
        if !view.clicked {
            self.mesh.hover = Some(sample);
            return;
        }
        if self.picking.is_none() {
            self.reset();
        }
        let first = self.picking == Some(Side::A);
        self.mesh.points[usize::from(!first)] = Some(sample);
        self.picking = (first && self.mesh.points[1].is_none()).then_some(Side::B);
    }

    pub(super) fn show_mesh(&mut self, ui: &mut egui::Ui) {
        if self.mesh.only {
            ui.strong(text("Mesh points"));
        }
        ui.small(text(
            "Snap to a vertex or click a triangle. Distances are approximate and cannot be pinned.",
        ));
        ui.horizontal_wrapped(|ui| {
            if ui.button(text("New measurement")).clicked() {
                self.reset();
            }
            if ui.button(text("Close Measure")).clicked() {
                self.close();
            }
        });
        for (i, side, label) in [(0, Side::A, "A"), (1, Side::B, "B")] {
            if let Some(sample) = self.mesh.points[i] {
                let kind = if sample.vertex {
                    text("Mesh vertex")
                } else {
                    text("Triangle surface")
                };
                let caption = localized_format!("Replace {label}", "{label} ersetzen");
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .selectable_label(self.picking == Some(side), caption)
                        .clicked()
                    {
                        self.picking = Some(side);
                    }
                    ui.label(kind);
                });
            }
        }
        if let Some(side) = self.picking {
            ui.label(text(match side {
                Side::A => "Pick point A on the mesh.",
                Side::B => "Pick point B on the mesh.",
            }));
        } else if let Some((a, b, distance)) = self.mesh.result() {
            ui.strong(localized_format!(
                "Distance ≈ {}",
                "Abstand ≈ {}",
                crate::preferences::format_mm(distance)
            ));
            axis_components(ui, std::array::from_fn(|i| b[i] - a[i]));
            ui.small(text("Click geometry to start the next measurement."));
        }
    }
}

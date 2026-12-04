use super::WoodBoxPanel;
use crate::{
    controls, egui,
    localization::{Language, current, localized_format, text},
};
use multicad_core::model::{WoodBoxFace, WoodBoxJoint, WoodBoxSeam};

const JOINTS: [WoodBoxJoint; 3] = [
    WoodBoxJoint::Butt,
    WoodBoxJoint::Mitre,
    WoodBoxJoint::Finger,
];

fn face_label(face: WoodBoxFace) -> &'static str {
    if face == WoodBoxFace::Back && current() == Language::German {
        "Hinten"
    } else {
        text(face.label())
    }
}

fn seam_label(seam: WoodBoxSeam) -> String {
    let [a, b] = seam.faces().map(face_label);
    format!("{a} / {b}")
}

pub(super) fn face_corner_side(face: WoodBoxFace) -> (usize, bool) {
    match face {
        WoodBoxFace::Left => (1, false),
        WoodBoxFace::Right => (1, true),
        WoodBoxFace::Front => (2, false),
        WoodBoxFace::Back => (2, true),
        WoodBoxFace::Bottom => (4, false),
        WoodBoxFace::Top => (4, true),
    }
}

/// Project the outer line shared by both selected faces, including rotation
/// and translation already resolved in the envelope corners.
pub(super) fn seam_endpoints(seam: WoodBoxSeam, corners: &[[f64; 3]; 8]) -> [[f64; 3]; 2] {
    let [(a_axis, a_high), (b_axis, b_high)] = seam.faces().map(face_corner_side);
    let first = (a_axis * usize::from(a_high)) | (b_axis * usize::from(b_high));
    let along = (1 | 2 | 4) ^ (a_axis | b_axis);
    [corners[first], corners[first | along]]
}

impl WoodBoxPanel {
    pub(super) fn show_joinery(&mut self, ui: &mut egui::Ui) -> bool {
        let source = &mut self.source.definition;
        let mut changed = false;
        let label = ui.label(text("Default joint"));
        let default_response = controls::inspector_combo(ui, "wood-box-default-joint")
            .selected_text(text(source.joint.label()))
            .show_ui(ui, |ui| {
                for kind in JOINTS {
                    changed |= ui
                        .selectable_value(&mut source.joint, kind, text(kind.label()))
                        .changed();
                }
            })
            .response
            .labelled_by(label.id);
        if source.joint == WoodBoxJoint::Butt {
            default_response.on_hover_text(text("Sides span full depth and height. Front/back fit between sides; top/bottom fit between vertical faces. Missing faces remove their thickness allowance."));
        }

        let seams: Vec<_> = WoodBoxSeam::ALL
            .into_iter()
            .filter(|&seam| source.seam_joint(seam).is_some())
            .collect();
        self.selected_seam = self.selected_seam.filter(|seam| seams.contains(seam));
        if seams.is_empty() {
            return changed;
        }
        let label = ui.label(text("Seam to edit"));
        controls::inspector_combo(ui, "wood-box-seam-selection")
            .selected_text(
                self.selected_seam
                    .map_or_else(|| text("Choose a seam").to_owned(), seam_label),
            )
            .show_ui(ui, |ui| {
                if self.selected_seam.is_some() {
                    ui.selectable_value(
                        &mut self.selected_seam,
                        None,
                        text("Clear seam selection"),
                    );
                }
                for seam in seams {
                    ui.selectable_value(&mut self.selected_seam, Some(seam), seam_label(seam));
                }
            })
            .response
            .labelled_by(label.id);
        let Some(seam) = self.selected_seam else {
            return changed;
        };

        let previous = source.seam_overrides.get(&seam).copied();
        let mut override_kind = previous;
        let default_label = localized_format!(
            "Box default ({})",
            "Standard ({})",
            text(source.joint.label()),
        );
        let inherit = localized_format!(
            "Use box default ({})",
            "Standard verwenden ({})",
            text(source.joint.label()),
        );
        let label = ui.label(text("Joint at seam"));
        controls::inspector_combo(ui, "wood-box-seam-joint")
            .selected_text(override_kind.map_or(default_label.as_str(), |kind| text(kind.label())))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut override_kind, None, &inherit);
                for kind in JOINTS {
                    ui.selectable_value(&mut override_kind, Some(kind), text(kind.label()));
                }
            })
            .response
            .labelled_by(label.id);
        if override_kind != previous {
            if let Some(kind) = override_kind {
                source.seam_overrides.insert(seam, kind);
            } else {
                source.seam_overrides.remove(&seam);
            }
            changed = true;
        }

        let kind = override_kind.unwrap_or(source.joint);
        let (rect, _) = ui.allocate_exact_size(
            egui::vec2(controls::inspector_width(ui), 56.),
            egui::Sense::hover(),
        );
        super::super::joint::paint_box_seam(&ui.painter_at(rect), rect, kind, ui.style());
        let [a, b] = seam.faces().map(face_label);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("A = {a}"));
            ui.label(format!("B = {b}"));
        });
        changed
    }
}

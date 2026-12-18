//! A roof assembly is created in one operation. Reopening a slope edits only
//! that part, using the same single-plane fields as an existing flat roof.
use super::*;
use crate::localization::text;
use model::RoofShape;

impl ArchitecturePanel {
    fn choose_shape(&mut self, ui: &mut egui::Ui) -> bool {
        let label = |shape| {
            text(match shape {
                RoofShape::Single => "Single slope",
                RoofShape::Gable => "Gable",
                RoofShape::Hip => "Hip",
            })
        };
        let previous = self.roof_shape;
        ui.label(text("Roof shape"));
        controls::inspector_combo(ui, "roof-shape")
            .selected_text(label(previous))
            .show_ui(ui, |ui| {
                for shape in [RoofShape::Single, RoofShape::Gable, RoofShape::Hip] {
                    ui.selectable_value(&mut self.roof_shape, shape, label(shape));
                }
            });
        if previous == self.roof_shape {
            return false;
        }
        // Give a new pitched roof a visible ridge on the first preview.
        if self.roof_shape != RoofShape::Single
            && self.roof_pitch.text.trim().parse::<f64>() == Ok(0.)
        {
            self.roof_pitch.set_literal(30., "deg");
        }
        true
    }

    pub(super) fn show_roof(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        levels: &[(EntityId, String)],
    ) -> bool {
        let new = self.feature.is_none();
        let mut changed = new && self.choose_shape(ui);
        ui.label(text("Level"));
        changed |= Self::level_combo(ui, "roof-level", levels, &mut self.level, None);
        changed |= self.elevation.show(
            ui,
            text("Low edge offset"),
            text("Height of the lowest underside above this level"),
        );
        let single = self.roof_shape == RoofShape::Single;
        changed |= self.roof_pitch.show(
            ui,
            text("Roof pitch"),
            text(if single {
                "Use 0° for a flat roof"
            } else {
                "Choose a pitch above 0° and below 90°."
            }),
        );
        if single {
            changed |= self.roof_direction.show(
                ui,
                text("Uphill direction"),
                text("Angle from +X toward +Y"),
            );
            ui.small(text(
                "0° pitch makes a flat roof. For a slope, 0° rises toward +X and 90° toward +Y.",
            ));
        } else {
            ui.small(text(
                "Draw a rectangle aligned with X and Y. The ridge follows the longer side.",
            ));
        }
        changed |= self.thickness.show(
            ui,
            text("Vertical thickness"),
            text("Measured vertically between roof faces"),
        );
        let materials = document
            .entities()
            .filter(|e| matches!(e.data, EntityData::Material { .. }))
            .map(|e| (e.id, e.name.clone()))
            .collect::<Vec<_>>();
        if materials.is_empty() {
            ui.small(text("Add materials in Project to choose a roof finish."));
        } else {
            ui.label(text(if new { "Base material" } else { "Material" }));
            changed |= Self::level_combo(
                ui,
                "roof-base",
                &materials,
                &mut self.roof_material,
                Some(text("Unassigned")),
            );
            if new {
                ui.label(text("Roof covering"));
                changed |= Self::level_combo(
                    ui,
                    "roof-covering",
                    &materials,
                    &mut self.covering_material,
                    Some(text("None")),
                );
                if self.covering_material.is_some() {
                    changed |= self.covering_thickness.show(
                        ui,
                        text("Covering thickness"),
                        text("Vertical thickness added above the base"),
                    );
                }
            }
        }
        if !single || self.covering_material.is_some() {
            ui.small(text(
                "Each slope and layer becomes a separately editable part.",
            ));
        }
        changed |= self.show_room_outline(ui, document);
        changed |= self.outline.show(ui, document, text("the roof plan"));
        changed
    }
}

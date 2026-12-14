use super::*;
use crate::localization::text;

struct Border {
    label: String,
    surface: EntityId,
    role: String,
}

#[derive(Default)]
pub(super) struct Patch {
    pub active: bool,
    edges: Vec<Border>,
    selected: Option<usize>,
    continuity: model::Continuity,
    join: bool,
}
impl Patch {
    pub fn from_scene(document: &Document, scene: &Scene, selected: Option<EntityId>) -> Self {
        let mut patch = Self::default();
        for entity in model::imports::step_surfaces(document) {
            let Some(topology) = scene.geometry_snapshot(entity.id) else {
                continue;
            };
            let Some(geometry) = scene.producer_geometry(entity.id) else {
                continue;
            };
            for e in topology
                .elements
                .iter()
                .filter(|e| e.key.kind == TopologyKind::Edge && e.boundary.len() == 1)
            {
                let Some(origin) = e.origins.difference(&e.boundary).next() else {
                    continue;
                };
                let Some(p) = geometry
                    .edges()
                    .iter()
                    .find(|edge| edge.index == e.key.ordinal)
                    .and_then(|edge| edge.points_mm.first())
                else {
                    continue;
                };
                if selected == Some(entity.id) && !patch.active {
                    patch.active = true;
                    patch.selected = Some(patch.edges.len());
                }
                patch.edges.push(Border {
                    label: format!(
                        "{} · #{} ({:.1}, {:.1}, {:.1})",
                        entity.name,
                        e.key.ordinal + 1,
                        p[0],
                        p[1],
                        p[2]
                    ),
                    surface: entity.id,
                    role: origin.role.clone(),
                });
            }
        }
        patch
    }
    pub fn switch(&mut self, ui: &mut egui::Ui) -> bool {
        if self.edges.is_empty() {
            return false;
        }
        let before = self.active;
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.active, false, text("Loft"));
            ui.selectable_value(&mut self.active, true, text("Patch"));
        });
        self.active != before
    }
    pub fn command(&self, request: &model::AdvancedRequest) -> Result<AdvancedCommand, String> {
        let edge = self
            .selected
            .and_then(|i| self.edges.get(i))
            .ok_or_else(|| text("Choose a boundary edge").to_string())?;
        Ok(AdvancedCommand::Patch(
            request.feature,
            model::PatchDefinition {
                surface: edge.surface,
                edge: edge.role.clone(),
                continuity: self.continuity,
                body: self.join.then_some(request.body),
            },
        ))
    }
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        use model::Continuity::*;
        let before = (self.selected, self.continuity, self.join);
        ui.small(text(
            "Choose one free edge. Preview follows the complete boundary of the gap.",
        ));
        controls::inspector_combo(ui, "patch-edge")
            .selected_text(self.selected.map_or(text("Choose a boundary edge"), |i| {
                self.edges[i].label.as_str()
            }))
            .show_ui(ui, |ui| {
                for (i, e) in self.edges.iter().enumerate() {
                    ui.selectable_value(&mut self.selected, Some(i), &e.label);
                }
            });
        ui.label(text("Continuity"));
        for (c, label) in [
            (G0, "G0 · Position only"),
            (G1, "G1 · Tangent"),
            (G2, "G2 · Curvature"),
        ] {
            ui.radio_value(&mut self.continuity, c, text(label));
        }
        ui.small(text(
            "G1 and G2 continue the surface across an inner trim. Use G0 for a planar cap.",
        ));
        ui.checkbox(&mut self.join, text("Join as solid"));
        ui.small(text(
            "Join requires a closed shell. Leave this off to inspect a separate surface.",
        ));
        before != (self.selected, self.continuity, self.join)
    }
}

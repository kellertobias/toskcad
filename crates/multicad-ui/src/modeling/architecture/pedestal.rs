use super::{ArchitecturePanel, mm, visual};
use crate::{
    egui,
    localization::text,
    modeling::{
        TerminationViewport,
        diagram::{self, DiagramLink},
        dimension::DimensionField,
        outline::{OutlineEditor, OutlineKey},
        route::{Mode as RouteMode, RoutePanel},
    },
};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    model::{PedestalFootprint, PedestalOptions, SlabDefinition, WallRoute},
    parameters::{EvaluatedParameters, Unit},
    sketch::Frame,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FootprintMode {
    Rectangle,
    Sketch,
    Draw,
}

pub(super) struct PedestalPanel {
    mode: FootprintMode,
    pub(super) width: DimensionField,
    pub(super) depth: DimensionField,
    center: [DimensionField; 2],
    picking_center: bool,
    route: RoutePanel,
    top_material: Option<EntityId>,
    side_material: Option<EntityId>,
}

impl PedestalPanel {
    pub(super) fn new() -> Result<Self, String> {
        Ok(Self {
            mode: FootprintMode::Rectangle,
            width: mm(1800.)?,
            depth: mm(1200.)?,
            center: [mm(0.)?, mm(0.)?],
            picking_center: false,
            route: RoutePanel::closed_outline(None),
            top_material: None,
            side_material: None,
        })
    }

    pub(super) fn reopen(slab: &SlabDefinition) -> Result<Self, String> {
        let mut panel = Self::new()?;
        let options = slab.pedestal.as_ref();
        panel.top_material = options.and_then(|options| options.top_material);
        panel.side_material = options.and_then(|options| options.side_material);
        panel.mode = match options.and_then(|options| options.footprint.as_ref()) {
            Some(PedestalFootprint::Rectangle {
                center,
                width,
                depth,
            }) => {
                let [x, y] = center.as_ref();
                panel.width = DimensionField::from_dimension(width, "mm")?;
                panel.depth = DimensionField::from_dimension(depth, "mm")?;
                panel.center = [
                    DimensionField::from_dimension(x, "mm")?,
                    DimensionField::from_dimension(y, "mm")?,
                ];
                FootprintMode::Rectangle
            }
            Some(PedestalFootprint::Sketch { sketch, curves }) => {
                panel.route = RoutePanel::closed_outline(Some(WallRoute::Sketch {
                    sketch: *sketch,
                    curves: curves.clone(),
                }));
                FootprintMode::Sketch
            }
            None => FootprintMode::Draw,
        };
        Ok(panel)
    }

    pub(super) fn rectangular(&self) -> bool {
        self.mode == FootprintMode::Rectangle
    }

    pub(super) fn draws_outline(&self) -> bool {
        self.mode == FootprintMode::Draw
    }

    pub(super) fn options(&self, document: &Document) -> Result<Option<PedestalOptions>, String> {
        let footprint = match self.mode {
            FootprintMode::Rectangle => Some(PedestalFootprint::Rectangle {
                center: Box::new([
                    self.center[0].resolve(document)?,
                    self.center[1].resolve(document)?,
                ]),
                width: self.width.resolve(document)?,
                depth: self.depth.resolve(document)?,
            }),
            FootprintMode::Sketch => {
                let Some(WallRoute::Sketch { sketch, curves }) = self.route.request()? else {
                    return Err("Select one closed outline in a horizontal sketch".into());
                };
                Some(PedestalFootprint::Sketch { sketch, curves })
            }
            FootprintMode::Draw => None,
        };
        Ok(
            (footprint.is_some() || self.top_material.is_some() || self.side_material.is_some())
                .then_some(PedestalOptions {
                    footprint,
                    top_material: self.top_material,
                    side_material: self.side_material,
                }),
        )
    }

    fn set_mode(&mut self, mode: FootprintMode) {
        self.mode = mode;
        self.picking_center = false;
        self.route.activate(match mode {
            FootprintMode::Sketch => RouteMode::Sketch,
            FootprintMode::Rectangle | FootprintMode::Draw => RouteMode::Straight,
        });
    }

    fn show_footprint(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        link: &mut DiagramLink,
        outline: &mut OutlineEditor,
        plane: &str,
    ) -> bool {
        ui.label(text("Footprint"));
        let mut mode = self.mode;
        ui.horizontal_wrapped(|ui| {
            for (choice, label) in [
                (FootprintMode::Rectangle, "Rectangle"),
                (FootprintMode::Sketch, "Select sketch outline"),
                (FootprintMode::Draw, "Draw outline"),
            ] {
                ui.selectable_value(&mut mode, choice, text(label));
            }
        });
        let mut changed = mode != self.mode;
        if changed {
            self.set_mode(mode);
        }
        match mode {
            FootprintMode::Rectangle => {
                changed |= link.field(
                    ui,
                    visual::PEDESTAL_WIDTH,
                    &mut self.width,
                    "pedestal-width",
                    "Width",
                    "Footprint size along X",
                );
                changed |= link.field(
                    ui,
                    visual::PEDESTAL_DEPTH,
                    &mut self.depth,
                    "pedestal-depth",
                    "Depth",
                    "Footprint size along Y",
                );
            }
            FootprintMode::Sketch => changed |= self.route.show_tools(ui, outline),
            FootprintMode::Draw => changed |= outline.show(ui, document, plane),
        }
        changed
    }

    fn show_position(&mut self, ui: &mut egui::Ui) -> bool {
        if ui
            .selectable_label(self.picking_center, text("Place center in view"))
            .clicked()
        {
            self.picking_center = !self.picking_center;
        }
        if self.picking_center {
            ui.small(text("Click the center on the selected level."));
        }
        let mut changed = false;
        diagram::section(ui, "pedestal-position", text("Position"), false, |ui| {
            for (i, label) in ["Center X", "Center Y"].into_iter().enumerate() {
                changed |= self.center[i].show_named(ui, ("pedestal-center", i), label, "");
            }
        });
        changed
    }

    fn show_materials(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut materials = document
            .entities()
            .filter(|entity| matches!(entity.data, EntityData::Material { .. }))
            .map(|entity| (entity.id, entity.name.clone()))
            .collect::<Vec<_>>();
        materials.sort_by(|(a_id, a), (b_id, b)| a.cmp(b).then(a_id.cmp(b_id)));
        let mut changed = false;
        ui.add_enabled_ui(!materials.is_empty(), |ui| {
            for (label, id, material) in [
                (
                    "Top material",
                    "pedestal-top-material",
                    &mut self.top_material,
                ),
                (
                    "Side material",
                    "pedestal-side-material",
                    &mut self.side_material,
                ),
            ] {
                let caption = ui.label(text(label));
                let (response, edited) = ArchitecturePanel::choice_combo(
                    ui,
                    id,
                    &materials,
                    material,
                    Some(text("Part material")),
                );
                response.labelled_by(caption.id);
                changed |= edited;
            }
        });
        if materials.is_empty() {
            ui.small(text(
                "Add shared materials in Project to choose pedestal finishes.",
            ));
        }
        changed
    }

    pub(super) fn linked_sketch_selected(&self) -> bool {
        self.mode == FootprintMode::Sketch && self.route.request().is_ok()
    }

    pub(super) fn sketch_selection(&self) -> Option<(Option<EntityId>, &[EntityId])> {
        self.route.sketch_selection()
    }

    pub(super) fn select_curve(&mut self, sketch: EntityId, curve: EntityId) -> bool {
        self.route.select(sketch, curve)
    }

    pub(super) fn select_outline(&mut self, sketch: EntityId, curves: Vec<EntityId>) -> bool {
        self.route.select_outline(sketch, curves)
    }

    pub(super) fn key(&mut self, key: OutlineKey) -> Option<bool> {
        if self.picking_center && matches!(key, OutlineKey::Cancel) {
            self.picking_center = false;
            return Some(false);
        }
        self.route.key(key)
    }

    fn size(&self, document: &Document, parameters: &EvaluatedParameters) -> Option<[f64; 2]> {
        let value = |field: &DimensionField| {
            field
                .resolve(document)
                .ok()?
                .value_in(Unit::Millimeter, Some(parameters))
                .ok()
        };
        let size = [value(&self.width)?, value(&self.depth)?];
        (size[0] > 0. && size[1] > 0.).then_some(size)
    }

    pub(super) fn rectangle_points(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Option<[[f64; 2]; 4]> {
        let size = self.size(document, parameters)?;
        // Centering the schematic keeps far-from-origin placement readable.
        Some(rectangle_points(size, [0.; 2]))
    }

    pub(super) fn place_center(
        &mut self,
        document: &Document,
        parameters: &EvaluatedParameters,
        z: f64,
        view: &TerminationViewport<'_>,
    ) -> bool {
        if !self.picking_center {
            return false;
        }
        let Some(pointer) = view.pointer.filter(|pointer| view.rect.contains(*pointer)) else {
            return false;
        };
        let frame = Frame {
            origin: [0., 0., z],
            ..multicad_core::sketch::Datum::Xy.frame()
        };
        let Some(center) = view.camera.on_plane(pointer, view.rect, frame) else {
            return false;
        };
        let color = egui::Color32::LIGHT_YELLOW;
        view.painter.circle_filled(pointer, 3., color);
        if let Some(size) = self.size(document, parameters) {
            let points = rectangle_points(size, center);
            for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
                if let Some(segment) =
                    view.camera
                        .segment(frame.point(a), frame.point(b), view.rect)
                {
                    view.painter
                        .line_segment(segment, egui::Stroke::new(1.5, color));
                }
            }
        }
        if !view.clicked {
            return false;
        }
        for (field, value) in self.center.iter_mut().zip(center) {
            field.set_exact_literal(value, "mm");
        }
        self.picking_center = false;
        true
    }
}

fn rectangle_points([width, depth]: [f64; 2], [x, y]: [f64; 2]) -> [[f64; 2]; 4] {
    let (a, b) = (width / 2., depth / 2.);
    [
        [x - a, y - b],
        [x + a, y - b],
        [x + a, y + b],
        [x - a, y + b],
    ]
}

impl ArchitecturePanel {
    pub(super) fn show_pedestal(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        levels: &[(EntityId, String)],
    ) -> bool {
        self.paint_diagram(ui, document);
        ui.label(text("Level"));
        let mut changed = Self::level_combo(ui, "pedestal-level", levels, &mut self.level, None);
        let plane = crate::localization::localized_format!(
            "the level floor (z = {} mm)",
            "der Geschossebene (z = {} mm)",
            self.plane_z(document)
        );
        if self.pedestal.draws_outline() {
            changed |= self.show_room_outline(ui, document);
        }
        let mut link = std::mem::take(&mut self.link);
        changed |= self
            .pedestal
            .show_footprint(ui, document, &mut link, &mut self.outline, &plane);
        changed |= link.field(
            ui,
            visual::PEDESTAL_HEIGHT,
            &mut self.thickness,
            "pedestal-height",
            "Pedestal height",
            "Raised above the level's floor",
        );
        self.link = link;
        if self.pedestal.rectangular() {
            changed |= self.pedestal.show_position(ui);
        }
        changed |= self.pedestal.show_materials(ui, document);
        changed
    }
}

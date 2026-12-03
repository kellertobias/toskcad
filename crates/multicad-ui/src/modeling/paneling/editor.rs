use super::{canvas::DragPiece, *};
use multicad_core::model::{PanelingDraft, PanelingIssue, PanelingTile};

pub(super) struct LayoutEditor {
    pub(super) layout: EditablePaneling,
    pub(super) attached_to_panel: bool,
    pub(super) selected: Option<EntityId>,
    pub(super) placing: bool,
    pub(super) snap: bool,
    pub(super) drag: Option<DragPiece>,
    pub(super) guides: [Option<f64>; 2],
    pub(super) zoom: f32,
    pub(super) pan: egui::Vec2,
    report: Option<Result<PanelingDraft, String>>,
    malformed: [Option<String>; 4],
    rejected_size: [Option<f64>; 2],
    error: Option<String>,
}

impl LayoutEditor {
    pub(super) fn new(layout: EditablePaneling) -> Self {
        Self {
            layout,
            attached_to_panel: false,
            selected: None,
            placing: false,
            snap: true,
            drag: None,
            guides: [None; 2],
            zoom: 1.,
            pan: egui::Vec2::ZERO,
            report: None,
            malformed: Default::default(),
            rejected_size: [None; 2],
            error: None,
        }
    }

    pub(super) fn invalidate(&mut self) {
        self.report = None;
    }

    pub(super) fn jump_to(&mut self, selected: Option<EntityId>) {
        if self.selected != selected {
            self.selected = selected;
            self.malformed = Default::default();
            self.rejected_size = [None; 2];
            self.error = None;
        }
    }

    pub(super) fn select(&mut self, index: usize) {
        self.jump_to(self.layout.tiles.get(index).map(|tile| tile.body));
    }

    pub(super) fn selected(&self) -> Option<usize> {
        self.layout
            .tiles
            .iter()
            .position(|tile| self.selected == Some(tile.body))
    }

    pub(super) fn wall(&self) -> [f64; 2] {
        [self.layout.input.width_mm, self.layout.input.height_mm]
    }

    pub(super) fn can_apply(&self) -> bool {
        !self.placing
            && self.drag.is_none()
            && self.malformed.iter().all(Option::is_none)
            && self.rejected_size.iter().all(Option::is_none)
            && self.error.is_none()
            && matches!(&self.report, Some(Ok(report)) if report.issues.is_empty())
    }

    pub(super) fn cancel_placement(&mut self) {
        self.placing = false;
        self.drag = None;
        self.guides = [None; 2];
    }

    pub(super) fn report(&mut self, document: &Document) -> Option<&PanelingDraft> {
        self.report
            .get_or_insert_with(|| {
                model::draft_paneling(document, &self.layout).map_err(|error| error.to_string())
            })
            .as_ref()
            .ok()
    }

    pub(super) fn cached_report(&self) -> Option<&PanelingDraft> {
        self.report.as_ref()?.as_ref().ok()
    }

    pub(super) fn add(&mut self, point: [f64; 2], cover: [f64; 2]) -> bool {
        if self.layout.tiles.len() >= model::MAX_PANELING_PIECES {
            self.error = Some("The layout already has 512 pieces".into());
            return false;
        }
        let tile = PanelingTile::new(point, cover);
        self.jump_to(Some(tile.body));
        self.layout.tiles.push(tile);
        self.placing = false;
        self.invalidate();
        true
    }

    fn use_automatic(&mut self, document: &Document) -> bool {
        match EditablePaneling::automatic(document, &self.layout.input) {
            Ok(mut automatic) => {
                for tile in &mut automatic.tiles {
                    if let Some(old) = self.layout.tiles.iter().find(|old| {
                        old.origin_mm == tile.origin_mm
                            && old.crop == tile.crop
                            && old.turn == tile.turn
                    }) {
                        *tile = *old;
                    }
                }
                self.layout = automatic;
                self.jump_to(None);
                self.placing = false;
                self.error = None;
                true
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    pub(super) fn inspector(
        &mut self,
        ui: &mut egui::Ui,
        document: &Document,
        name: &str,
        showing_2d: bool,
    ) -> bool {
        self.report(document);
        let Cover { stock, wall } = Cover::new(document, &self.layout.input);
        let mut changed = false;
        ui.strong(name);
        if let Some(stock) = document.get(self.layout.input.stock) {
            ui.label(&stock.name);
        }
        ui.weak(if self.attached_to_panel {
            crate::localization::localized_format!(
                "Panel outline {:.0} × {:.0} mm",
                "Plattenumriss {:.0} × {:.0} mm",
                wall[0],
                wall[1]
            )
        } else {
            crate::localization::localized_format!(
                "Wall {:.0} × {:.0} mm",
                "Wand {:.0} × {:.0} mm",
                wall[0],
                wall[1]
            )
        });
        controls::form_section(ui, "Pieces", None);
        if ui
            .add_enabled(
                showing_2d && stock.is_some(),
                egui::Button::new(text(if self.placing {
                    "Cancel placement"
                } else {
                    "Add piece"
                })),
            )
            .clicked()
        {
            if self.placing {
                self.cancel_placement();
            } else {
                self.placing = true;
            }
            self.error = None;
        }
        if self.placing {
            ui.label(text(if self.attached_to_panel {
                "Click within the panel outline to place a piece. Trim after positioning it."
            } else {
                "Click the wall to place the lower-left corner. Trim the piece after positioning it."
            }));
        }
        ui.checkbox(&mut self.snap, text("Snap to edges"));
        if ui.button(text("Use automatic layout")).clicked() {
            changed |= self.use_automatic(document);
        }
        if !self.layout.tiles.is_empty() {
            let mut selected = self.selected();
            let names: Vec<_> = (0..self.layout.tiles.len())
                .map(|i| self.label(i))
                .collect();
            let label = ui.label(text("Selected piece"));
            controls::inspector_combo(ui, "paneling-layout-selected")
                .selected_text(
                    selected
                        .and_then(|i| names.get(i).cloned())
                        .unwrap_or_else(|| text("Choose a piece").to_owned()),
                )
                .show_ui(ui, |ui| {
                    for (i, name) in names.iter().enumerate() {
                        ui.selectable_value(&mut selected, Some(i), name);
                    }
                })
                .response
                .labelled_by(label.id);
            if selected != self.selected() {
                self.jump_to(selected.map(|index| self.layout.tiles[index].body));
                self.cancel_placement();
            }
        }
        if let Some(index) = self.selected() {
            changed |= self.piece_controls(ui, index, stock, wall);
        }
        if changed {
            self.invalidate();
            self.report(document);
        }
        if let Some(error) = &self.error {
            ui.colored_label(
                ui.visuals().error_fg_color,
                crate::localization::feedback(error),
            );
        }
        if self.can_apply() {
            ui.label(text(
                "After applying, open Cut list on the Wood tab for piece sizes and edges.",
            ));
        }
        changed
    }

    fn piece_controls(
        &mut self,
        ui: &mut egui::Ui,
        index: usize,
        stock: Option<[f64; 2]>,
        wall: [f64; 2],
    ) -> bool {
        let tile = self.layout.tiles[index];
        let mut changed = false;
        controls::form_section(ui, "Piece position and size", None);
        let remove = ui
            .horizontal_wrapped(|ui| {
                if ui
                    .button(text(if self.attached_to_panel {
                        "Trim to panel"
                    } else {
                        "Trim to wall"
                    }))
                    .clicked()
                {
                    match self.layout.tiles[index].trim(wall) {
                        Ok(()) => {
                            self.malformed = Default::default();
                            self.rejected_size = [None; 2];
                            self.error = None;
                            changed = true;
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                if ui.button(text("Rotate 90°")).clicked() {
                    self.layout.tiles[index].turn = tile.turn.next();
                    self.malformed = Default::default();
                    self.rejected_size = [None; 2];
                    self.error = None;
                    changed = true;
                }
                ui.button(text("Remove piece")).clicked()
            })
            .inner;
        if remove {
            self.layout.tiles.remove(index);
            self.jump_to(None);
            return true;
        }
        ui.push_id(tile.body, |ui| {
            for (axis, caption) in ["From left", "From bottom"].into_iter().enumerate() {
                let position = &mut self.layout.tiles[index].origin_mm[axis];
                if NumericField::new(text(caption), "mm")
                    .draft_value(ui, position, &mut self.malformed[axis])
                    .input
                    .changed()
                {
                    changed = true;
                    self.error = None;
                }
            }
            for (axis, caption) in ["Cover width", "Cover height"].into_iter().enumerate() {
                let mut value = self.rejected_size[axis]
                    .unwrap_or_else(|| self.layout.tiles[index].installed().size()[axis]);
                if NumericField::new(text(caption), "mm")
                    .error(self.rejected_size[axis].map(|_| "Piece size must fit the stock cover"))
                    .draft_value(ui, &mut value, &mut self.malformed[axis + 2])
                    .input
                    .changed()
                {
                    changed = true;
                    self.error = None;
                    if self.malformed[axis + 2].is_none()
                        && let Some(stock) = stock
                    {
                        self.rejected_size[axis] = self.layout.tiles[index]
                            .resize(axis, value, stock)
                            .is_err()
                            .then_some(value);
                    }
                }
            }
        });
        if let Some(Ok(report)) = &self.report
            && let Some(piece) = report.plan.pieces.get(index)
        {
            ui.label(crate::localization::localized_format!(
                "Cut size {:.1} × {:.1} mm",
                "Zuschnitt {:.1} × {:.1} mm",
                piece.cut_length_mm,
                piece.cut_width_mm
            ));
            for (side, profile) in [
                PanelEdgeName::UStart,
                PanelEdgeName::UEnd,
                PanelEdgeName::VStart,
                PanelEdgeName::VEnd,
            ]
            .into_iter()
            .zip(piece.factory_edges)
            {
                ui.weak(format!("{} · {}", edge_name(side), profile_name(profile)));
            }
        }
        changed
    }

    pub(super) fn label(&self, index: usize) -> String {
        if let Some(Ok(draft)) = &self.report
            && let Some(piece) = draft.plan.pieces.get(index)
        {
            piece_name(piece)
        } else {
            crate::localization::localized_format!("Piece {}", "Teil {}", index + 1)
        }
    }

    pub(super) fn status(&self) -> Option<String> {
        let report = match self.report.as_ref()? {
            Ok(report) => report,
            Err(error) => return Some(crate::localization::feedback(error)),
        };
        Some(match report.issues.first()? {
            PanelingIssue::Outside(index) => {
                let name = self.label(*index);
                crate::localization::localized_format!(
                    "{name} extends outside the wall. Trim it to the wall boundary.",
                    "{name} ragt über die Wand hinaus. An der Wandkontur zuschneiden."
                )
            }
            PanelingIssue::Overlap {
                first,
                second,
                rect,
            } => {
                let [width, height] = rect.size();
                let axis = usize::from(height < width);
                let first_lower = self.layout.tiles[*first].origin_mm[axis]
                    <= self.layout.tiles[*second].origin_mm[axis];
                let a = self.piece_edge(*first, axis, first_lower);
                let b = self.piece_edge(*second, axis, !first_lower);
                crate::localization::localized_format!(
                    "{a} overlaps {b}.",
                    "{a} überlappt mit {b}."
                )
            }
            PanelingIssue::Gap(gap) => {
                let neighbors = self.gap_neighbors(*gap);
                if neighbors.is_empty() {
                    text("The highlighted area is uncovered. Move or add a piece.").into()
                } else {
                    crate::localization::localized_format!(
                        "Uncovered area beside {neighbors}. Move or add a piece.",
                        "Unbelegter Bereich an {neighbors}. Ein Teil verschieben oder hinzufügen."
                    )
                }
            }
            PanelingIssue::Seam { edges, .. } => {
                let [a, b] = edges.map(seam_side);
                crate::localization::localized_format!(
                    "{a} cannot join {b}.",
                    "{a} passt nicht zu {b}."
                )
            }
        })
    }

    fn piece_edge(&self, index: usize, axis: usize, high: bool) -> String {
        let edge = [
            [PanelEdgeName::UStart, PanelEdgeName::UEnd],
            [PanelEdgeName::VStart, PanelEdgeName::VEnd],
        ][axis][usize::from(high)];
        format!("{} · {}", self.label(index), edge_name(edge))
    }

    fn gap_neighbors(&self, gap: model::PanelingRect) -> String {
        let mut neighbors = Vec::new();
        for (index, tile) in self.layout.tiles.iter().enumerate() {
            let rect = tile.installed();
            for axis in 0..2 {
                let cross = 1 - axis;
                let common =
                    rect.max[cross].min(gap.max[cross]) - rect.min[cross].max(gap.min[cross]);
                if common > 1e-7 {
                    if (rect.max[axis] - gap.min[axis]).abs() <= 1e-7 {
                        neighbors.push(self.piece_edge(index, axis, true));
                    } else if (rect.min[axis] - gap.max[axis]).abs() <= 1e-7 {
                        neighbors.push(self.piece_edge(index, axis, false));
                    }
                }
            }
        }
        neighbors.into_iter().take(2).collect::<Vec<_>>().join(", ")
    }
}

struct Cover {
    stock: Option<[f64; 2]>,
    wall: [f64; 2],
}

impl Cover {
    fn new(document: &Document, input: &PanelingInput) -> Self {
        Self {
            stock: model::paneling_stock_cover(document, input).ok(),
            wall: [input.width_mm, input.height_mm],
        }
    }
}

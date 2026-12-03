use super::{editor::LayoutEditor, *};
use egui::{Align2, Color32, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2};
use multicad_core::model::{PanelingIssue, PanelingRect};
use multicad_precision::PortableMath as _;

const TONGUE: Color32 = Color32::from_rgb(112, 200, 230);
const GROOVE: Color32 = Color32::from_rgb(198, 155, 227);
const CUT: Color32 = Color32::from_rgb(222, 222, 217);
const STOCK: Color32 = Color32::from_rgb(131, 109, 76);
const ACTIVE: Color32 = Color32::from_rgb(183, 149, 96);
const PROBLEM: Color32 = Color32::from_rgb(246, 115, 111);

pub(super) struct DragPiece {
    body: EntityId,
    offset_mm: [f64; 2],
}

struct Drawing {
    origin: Pos2,
    scale: f32,
}

impl Drawing {
    fn screen(&self, [x, y]: [f64; 2]) -> Pos2 {
        self.origin + egui::vec2(x as f32 * self.scale, -y as f32 * self.scale)
    }

    fn millimeters(&self, at: Pos2) -> [f64; 2] {
        let relative = (at - self.origin) / self.scale;
        [f64::from(relative.x), -f64::from(relative.y)]
    }

    fn rectangle(&self, rect: PanelingRect) -> Rect {
        Rect::from_two_pos(self.screen(rect.min), self.screen(rect.max))
    }
}

impl LayoutEditor {
    pub(super) fn canvas(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        self.report(document);
        ui.add_space(7.);
        ui.horizontal(|ui| {
            ui.add_space(10.);
            ui.strong(text("2D paneling layout"));
            if ui
                .button(text(if self.attached_to_panel {
                    "Fit to panel"
                } else {
                    "Fit to wall"
                }))
                .on_hover_text(text("Scroll to zoom. Hold Space and drag to pan."))
                .clicked()
            {
                self.zoom = 1.;
                self.pan = Vec2::ZERO;
            }
            if self.placing {
                ui.label(text("Click to place a piece"));
            } else if self.layout.tiles.is_empty() {
                ui.label(text(if self.attached_to_panel {
                    "Use Add piece to start the panel layout"
                } else {
                    "Use Add piece to begin laying out the wall"
                }));
            }
        });
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 22.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add_space(10.);
                if !self.layout.tiles.is_empty()
                    && let Some(status) = self.status()
                {
                    ui.colored_label(PROBLEM, status);
                } else if let Some(piece) = self
                    .selected()
                    .and_then(|i| self.cached_report()?.plan.pieces.get(i))
                {
                    ui.weak(crate::localization::localized_format!(
                        "Cover {:.1} × {:.1} mm   ·   Cut {:.1} × {:.1} mm",
                        "Deckmaß {:.1} × {:.1} mm   ·   Zuschnitt {:.1} × {:.1} mm",
                        piece.cover_length_mm,
                        piece.cover_width_mm,
                        piece.cut_length_mm,
                        piece.cut_width_mm
                    ));
                }
            },
        );
        let available = ui.available_size();
        let (frame, response) = ui.allocate_exact_size(
            egui::vec2(available.x, (available.y - 28.).max(40.)),
            egui::Sense::click_and_drag(),
        );
        let wall = self.wall();
        let area = frame.shrink(53.);
        if !area.is_positive() || wall.iter().any(|value| *value <= 0.) {
            return false;
        }
        if response.hovered() {
            let scroll = ui.input(|input| input.smooth_scroll_delta.y);
            self.zoom = (self.zoom * (scroll * 0.003).portable_exp()).clamp(0.35, 7.);
        }
        let space = ui.input(|input| input.key_down(egui::Key::Space));
        if response.dragged_by(egui::PointerButton::Middle)
            || (space && self.drag.is_none() && response.dragged_by(egui::PointerButton::Primary))
        {
            self.pan += response.drag_delta();
        }
        let fit = (area.width() / wall[0] as f32).min(area.height() / wall[1] as f32);
        let scale = fit * self.zoom;
        let drawing = Drawing {
            origin: area.center()
                + self.pan
                + Vec2::new(-wall[0] as f32, wall[1] as f32) * scale / 2.,
            scale,
        };
        let cover = model::paneling_stock_cover(document, &self.layout.input).ok();
        let released = response.drag_stopped_by(egui::PointerButton::Primary);
        let hover = response.interact_pointer_pos().or_else(|| {
            (response.hovered() || released)
                .then(|| ui.input(|input| input.pointer.hover_pos()))
                .flatten()
        });
        let point = hover.map(|pos| drawing.millimeters(pos));
        let location = |point: [f64; 2]| {
            self.layout.tiles.iter().rposition(|tile| {
                let rect = tile.installed();
                (0..2).all(|axis| (rect.min[axis]..=rect.max[axis]).contains(&point[axis]))
            })
        };
        let hovered_piece = point.and_then(location);
        let mut changed = false;
        if !self.placing
            && !space
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(start) = ui
                .input(|input| input.pointer.press_origin())
                .map(|pos| drawing.millimeters(pos))
            && let Some(index) = location(start)
        {
            let tile = self.layout.tiles[index];
            self.select(index);
            self.drag = Some(DragPiece {
                body: tile.body,
                offset_mm: std::array::from_fn(|axis| start[axis] - tile.origin_mm[axis]),
            });
        }
        let mut ghost = None;
        if let Some(point) = point {
            let snap_mm = (7. / f64::from(scale)).min(60.);
            if self.placing
                && let Some(size) = cover
            {
                let (origin, guides) = self.snapped(point, size, None, snap_mm);
                self.guides = guides;
                let placement = PanelingRect {
                    min: origin,
                    max: std::array::from_fn(|axis| origin[axis] + size[axis]),
                };
                if response.clicked_by(egui::PointerButton::Primary) {
                    changed = self.add(origin, size);
                    self.guides = [None; 2];
                } else {
                    ghost = Some(placement);
                }
            } else if let Some(drag) = &self.drag
                && let Some(index) = self
                    .layout
                    .tiles
                    .iter()
                    .position(|tile| tile.body == drag.body)
                && (response.dragged_by(egui::PointerButton::Primary) || released)
            {
                let tile = self.layout.tiles[index];
                let desired = std::array::from_fn(|axis| point[axis] - drag.offset_mm[axis]);
                let (origin, guides) =
                    self.snapped(desired, tile.installed().size(), Some(tile.body), snap_mm);
                self.guides = guides;
                if origin != tile.origin_mm {
                    self.layout.tiles[index].origin_mm = origin;
                    self.invalidate();
                    changed = true;
                }
            } else if response.clicked_by(egui::PointerButton::Primary) {
                self.jump_to(hovered_piece.map(|i| self.layout.tiles[i].body));
            }
        } else if self.placing {
            self.guides = [None; 2];
        }
        if released {
            self.drag = None;
            self.guides = [None; 2];
        }
        self.report(document);
        self.draw(ui.painter_at(frame), &drawing, wall, hovered_piece, ghost);
        ui.horizontal_wrapped(|ui| {
            ui.add_space(10.);
            for (name, color) in [
                ("Tongue", TONGUE),
                ("Groove", GROOVE),
                ("Cut square", CUT),
                ("Layout conflict", PROBLEM),
            ] {
                ui.colored_label(color, text(name));
            }
        });
        changed
    }

    fn snapped(
        &self,
        origin: [f64; 2],
        size: [f64; 2],
        excluded: Option<EntityId>,
        tolerance_mm: f64,
    ) -> ([f64; 2], [Option<f64>; 2]) {
        let mut position = origin.map(f64::round);
        let mut guides = [None; 2];
        if !self.snap {
            return (position, guides);
        }
        let wall = self.wall();
        for axis in 0..2 {
            let mut distance = tolerance_mm;
            let adjacent = self
                .layout
                .tiles
                .iter()
                .filter(|tile| Some(tile.body) != excluded)
                .flat_map(|tile| {
                    let rect = tile.installed();
                    [rect.min[axis], rect.max[axis]]
                });
            for target in [0., wall[axis], wall[axis] / 2.]
                .into_iter()
                .chain(adjacent)
            {
                for offset in [0., size[axis]] {
                    let shift = (origin[axis] + offset - target).abs();
                    if shift < distance {
                        distance = shift;
                        position[axis] = target - offset;
                        guides[axis] = Some(target);
                    }
                }
            }
        }
        (position, guides)
    }

    fn draw(
        &self,
        painter: egui::Painter,
        drawing: &Drawing,
        wall: [f64; 2],
        hovered: Option<usize>,
        ghost: Option<PanelingRect>,
    ) {
        let wall_rect = drawing.rectangle(PanelingRect {
            min: [0.; 2],
            max: wall,
        });
        painter.rect_filled(wall_rect, 0., crate::theme::PANEL);
        if let Some(report) = self.cached_report() {
            for (index, piece) in report.plan.pieces.iter().enumerate() {
                let tile = &self.layout.tiles[index];
                let rect = drawing.rectangle(tile.installed());
                let selected = Some(tile.body) == self.selected;
                let fill = if selected || hovered == Some(index) {
                    ACTIVE
                } else {
                    STOCK
                };
                painter.rect_filled(rect.shrink(0.7), 0., fill);
                piece_edges(&painter, rect.shrink(2.6), piece.factory_edges);
                if selected {
                    painter.rect_stroke(
                        rect,
                        0.,
                        Stroke::new(2., Color32::WHITE),
                        StrokeKind::Inside,
                    );
                    cut_outline(&painter, drawing, tile.installed(), piece);
                }
                if rect.width() >= 65. && rect.height() >= 32. {
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        piece_name(piece),
                        FontId::proportional(14.),
                        Color32::WHITE,
                    );
                }
            }
            for issue in &report.issues {
                match issue {
                    PanelingIssue::Gap(_) if self.layout.tiles.is_empty() => {}
                    PanelingIssue::Gap(rect) | PanelingIssue::Overlap { rect, .. } => {
                        let rect = drawing.rectangle(*rect);
                        painter.rect_filled(rect, 0., PROBLEM.gamma_multiply(0.24));
                        painter.rect_stroke(rect, 0., Stroke::new(2., PROBLEM), StrokeKind::Middle);
                    }
                    PanelingIssue::Outside(index) => {
                        let rect = drawing.rectangle(self.layout.tiles[*index].installed());
                        painter.rect_stroke(rect, 0., Stroke::new(2., PROBLEM), StrokeKind::Middle);
                    }
                    PanelingIssue::Seam { segment, .. } => {
                        painter.line_segment(
                            segment.map(|point| drawing.screen(point)),
                            Stroke::new(4., PROBLEM),
                        );
                    }
                }
            }
        }
        painter.rect_stroke(wall_rect, 0., Stroke::new(1.6, CUT), StrokeKind::Outside);
        painter.text(
            wall_rect.center_bottom() + egui::vec2(0., 12.),
            Align2::CENTER_TOP,
            format!("{} mm", wall[0]),
            FontId::proportional(13.),
            CUT,
        );
        painter.text(
            wall_rect.left_center() - egui::vec2(10., 0.),
            Align2::RIGHT_CENTER,
            format!("{} mm", wall[1]),
            FontId::proportional(13.),
            CUT,
        );
        if let Some(value) = self.guides[0] {
            painter.line_segment(
                [
                    drawing.screen([value, 0.]),
                    drawing.screen([value, wall[1]]),
                ],
                Stroke::new(1.8, TONGUE),
            );
        }
        if let Some(value) = self.guides[1] {
            painter.line_segment(
                [
                    drawing.screen([0., value]),
                    drawing.screen([wall[0], value]),
                ],
                Stroke::new(1.8, TONGUE),
            );
        }
        if let Some(ghost) = ghost {
            painter.rect_stroke(
                drawing.rectangle(ghost),
                0.,
                Stroke::new(2., TONGUE),
                StrokeKind::Inside,
            );
        }
    }
}

fn piece_edges(painter: &egui::Painter, rect: Rect, profiles: [Option<PanelEdgeProfile>; 4]) {
    if !rect.is_positive() {
        return;
    }
    for (edge, profile) in [
        [rect.left_bottom(), rect.left_top()],
        [rect.right_bottom(), rect.right_top()],
        [rect.left_bottom(), rect.right_bottom()],
        [rect.left_top(), rect.right_top()],
    ]
    .into_iter()
    .zip(profiles)
    {
        let color = match profile {
            Some(PanelEdgeProfile::Tongue) => TONGUE,
            Some(PanelEdgeProfile::Groove) => GROOVE,
            Some(PanelEdgeProfile::Square) => CUT.gamma_multiply(0.55),
            None => CUT,
        };
        painter.line_segment(edge, Stroke::new(1.7, color));
    }
}

fn cut_outline(
    painter: &egui::Painter,
    drawing: &Drawing,
    mut rect: PanelingRect,
    piece: &PanelingPiece,
) {
    use PanelEdgeProfile::Tongue;
    let allowances = [
        piece.cut_length_mm - piece.cover_length_mm,
        piece.cut_width_mm - piece.cover_width_mm,
    ];
    let mut draw = false;
    for (axis, allowance) in allowances.into_iter().enumerate() {
        if allowance <= 0. {
            continue;
        }
        match (
            piece.factory_edges[axis * 2],
            piece.factory_edges[axis * 2 + 1],
        ) {
            (Some(Tongue), Some(Tongue)) => {}
            (Some(Tongue), _) => {
                rect.min[axis] -= allowance;
                draw = true;
            }
            (_, Some(Tongue)) => {
                rect.max[axis] += allowance;
                draw = true;
            }
            _ => {}
        }
    }
    if draw {
        let rect = drawing.rectangle(rect);
        let corners = [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ];
        for i in 0..4 {
            let [a, b] = [corners[i], corners[(i + 1) % 4]];
            let side = b - a;
            let count = (side.length() / 8.).ceil().max(1.);
            for j in 0..count as usize {
                painter.line_segment(
                    [
                        a + side * (j as f32 / count),
                        a + side * ((j as f32 + 0.5) / count),
                    ],
                    Stroke::new(1., Color32::WHITE),
                );
            }
        }
    }
}

//! Shared flange draft values and a native-guide cross-section in the Inspector.
use super::{FlangeRow, RowKind, SheetPanel, field, of};
use crate::{
    controls, egui,
    localization::text,
    modeling::{
        diagram::{self, Diagram, Line},
        dimension::DimensionField,
    },
};
use multicad_core::{
    constraint_sketch::Dimension,
    document::Document,
    model::{
        self, BendDirection, Flange, FlangeFoldSide, FlangeGuide, FlangeGuideSection,
        FlangePosition, FlangeReference, FlangeReview,
    },
};
use multicad_precision::PortableMath as _;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReferenceMode {
    Edge,
    Sketch,
}

pub(super) struct PositionedBendFields {
    pub angle: DimensionField,
    pub position: FlangePosition,
    saved: Option<SavedAngle>,
}

struct SavedAngle {
    angle: Dimension,
    direction: BendDirection,
    displayed: String,
}

impl Default for PositionedBendFields {
    fn default() -> Self {
        Self {
            angle: field(90., "deg"),
            position: FlangePosition::Inside,
            saved: None,
        }
    }
}

impl PositionedBendFields {
    pub fn saved(
        angle: &Dimension,
        position: FlangePosition,
        direction: BendDirection,
    ) -> Result<Self, String> {
        let mut displayed = angle.clone();
        if direction == BendDirection::Down
            && let Dimension::Literal { value, .. } = &mut displayed
        {
            *value = -value.abs();
        }
        let field = of(&displayed, "deg")?;
        Ok(Self {
            saved: Some(SavedAngle {
                angle: angle.clone(),
                direction,
                displayed: field.text.clone(),
            }),
            angle: field,
            position,
        })
    }

    pub fn authored_angle(
        &self,
        document: &Document,
    ) -> Result<(Dimension, BendDirection), String> {
        if let Some(saved) = &self.saved
            && saved.displayed == self.angle.text
        {
            return Ok((saved.angle.clone(), saved.direction));
        }
        let angle = self.angle.resolve(document)?;
        let direction = if matches!(angle, Dimension::Literal { value, .. } if value < 0.) {
            BendDirection::Down
        } else {
            BendDirection::Up
        };
        Ok((angle, direction))
    }

    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = self.angle.show_named(
            ui,
            "sheet-positioned-bend-angle",
            text("Bend angle"),
            text("Use a negative angle to bend down."),
        );
        ui.label(text("Flange position"));
        ui.horizontal_wrapped(|ui| {
            for position in [
                FlangePosition::Inside,
                FlangePosition::Center,
                FlangePosition::Outside,
            ] {
                changed |= ui
                    .selectable_value(&mut self.position, position, position_label(position))
                    .changed();
            }
        });
        changed
    }
}

pub(super) struct SketchBend {
    pub reference: Option<FlangeReference>,
    pub saved_index: Option<usize>,
    pub row: FlangeRow,
    pub segment: Option<[[f64; 3]; 2]>,
    picking: bool,
}

impl Default for SketchBend {
    fn default() -> Self {
        Self {
            reference: None,
            saved_index: None,
            row: FlangeRow::positioned(),
            segment: None,
            picking: false,
        }
    }
}

impl SketchBend {
    pub(super) fn begin_picking(&mut self) {
        self.picking = true;
    }

    pub fn saved(reference: FlangeReference, row: FlangeRow, index: usize) -> Self {
        Self {
            reference: Some(reference),
            saved_index: Some(index),
            row,
            segment: None,
            picking: false,
        }
    }
}

pub(super) fn is_sketch_bend(flange: &Flange) -> bool {
    matches!(flange.reference(), FlangeReference::SketchLine { .. })
}

fn position_label(position: FlangePosition) -> &'static str {
    text(match position {
        FlangePosition::Inside => "Inside",
        FlangePosition::Center => "Center",
        FlangePosition::Outside => "Outside",
    })
}

impl SheetPanel {
    pub(super) fn show_reference_mode(&mut self, ui: &mut egui::Ui) -> bool {
        ui.label(text("Bend reference"));
        if self.rows.is_none() || (0..4).all(|edge| self.kept_flange_at(edge)) {
            ui.label(text("Sketch line"));
            return false;
        }
        let previous = self.reference_mode;
        let mut mode = previous;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut mode, ReferenceMode::Edge, text("Sheet edge"));
            ui.selectable_value(&mut mode, ReferenceMode::Sketch, text("Sketch line"));
        });
        if mode != previous {
            if mode == ReferenceMode::Edge {
                self.use_sheet_edge_reference();
            } else {
                self.reference_mode = mode;
                self.sketch_bend.picking = self.sketch_bend.reference.is_none();
            }
            return true;
        }
        false
    }

    pub(in crate::modeling) fn use_sheet_edge_reference(&mut self) {
        self.reference_mode = ReferenceMode::Edge;
        self.sketch_bend.picking = false;
    }

    pub(in crate::modeling) fn sketch_reference_picking(&self) -> bool {
        self.reference_mode == ReferenceMode::Sketch && self.sketch_bend.picking
    }

    pub(in crate::modeling) fn cancel_sketch_reference_pick(&mut self) -> bool {
        if !self.sketch_reference_picking() {
            return false;
        }
        self.sketch_bend.picking = false;
        self.edited();
        true
    }

    pub(in crate::modeling) fn pick_sketch_reference(
        &mut self,
        reference: FlangeReference,
    ) -> Result<bool, String> {
        if !self.sketch_reference_picking() {
            return Ok(false);
        }
        let FlangeReference::SketchLine {
            sketch,
            curve,
            mut side,
        } = reference
        else {
            return Err("Select an existing straight sketch line".into());
        };
        if let Some(FlangeReference::SketchLine { side: previous, .. }) =
            &self.sketch_bend.reference
        {
            side = *previous;
        }
        self.sketch_bend.reference = Some(FlangeReference::SketchLine {
            sketch,
            curve,
            side,
        });
        self.sketch_bend.segment = None;
        self.sketch_bend.picking = false;
        self.edited();
        Ok(true)
    }

    pub(in crate::modeling) fn set_sketch_reference_segment(
        &mut self,
        segment: Option<[[f64; 3]; 2]>,
    ) -> bool {
        if self.sketch_bend.segment == segment {
            return false;
        }
        self.sketch_bend.segment = segment;
        true
    }

    pub(super) fn show_sketch_bend(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        let mut changed = false;
        let review = self.review(document);
        let draft = &mut self.sketch_bend;
        let button = if draft.picking {
            "Cancel line selection"
        } else {
            "Select sketch line"
        };
        if ui.button(text(button)).clicked() {
            draft.picking = !draft.picking;
            changed = true;
        }
        if draft.picking {
            controls::form_instruction(ui, "Click an existing straight line across the sheet.");
        }
        let Some(FlangeReference::SketchLine {
            sketch,
            curve,
            side,
        }) = &mut draft.reference
        else {
            return changed;
        };
        ui.label(crate::sheet_pattern::sketch_line_label(
            document, *sketch, *curve,
        ));
        ui.label(text("Side to fold"));
        ui.horizontal_wrapped(|ui| {
            for (fold_side, label) in [
                (FlangeFoldSide::Left, "Left"),
                (FlangeFoldSide::Right, "Right"),
            ] {
                changed |= ui.selectable_value(side, fold_side, text(label)).changed();
            }
        });
        controls::form_instruction(
            ui,
            "Left and right follow the directed line. The viewport highlights the side that folds.",
        );
        changed |= draft.row.show_fields(ui, document, review.as_ref(), true);
        changed
    }

    pub(in crate::modeling) fn selected_bend_reference(&self) -> Option<FlangeReference> {
        match self.reference_mode {
            ReferenceMode::Sketch => self.sketch_bend.reference,
            ReferenceMode::Edge => self.selected_edge_bend().map(|_| FlangeReference::Edge),
        }
    }

    pub(super) fn edge_uses_positioned_bend(&self, edge: usize) -> bool {
        self.rows
            .as_ref()
            .and_then(|rows| rows.get(edge))
            .is_some_and(|row| row.on && row.kind == RowKind::Bend && row.positioned.is_some())
    }

    fn selected_edge_bend(&self) -> Option<&FlangeRow> {
        self.rows
            .as_ref()?
            .get(self.selected?)
            .filter(|row| row.on && row.kind != RowKind::Hem)
    }

    pub(super) fn sketch_flange_index(&self) -> Option<usize> {
        self.sketch_bend.reference.as_ref()?;
        if let Some(edit) = &self.flange_edit {
            return (self.reference_mode == ReferenceMode::Sketch)
                .then_some(edit.sheet.flanges.len());
        }
        let count = self.rows.iter().flatten().filter(|row| row.on).count();
        let available = self.kept_forming.0.len() + count;
        Some(
            self.sketch_bend
                .saved_index
                .unwrap_or(available)
                .min(available),
        )
    }

    pub(in crate::modeling) fn selected_bend_guide<'a>(
        &self,
        review: &'a FlangeReview,
    ) -> Option<&'a FlangeGuide> {
        match self.selected_bend_reference()? {
            FlangeReference::Edge => {
                let edge = self.selected?;
                let sketch = self.sketch_flange_index();
                review
                    .guides
                    .iter()
                    .find(|guide| guide.edge == edge && Some(guide.flange) != sketch)
            }
            FlangeReference::SketchLine { .. } => {
                let index = self.sketch_flange_index()?;
                review.guides.iter().find(|guide| guide.flange == index)
            }
        }
    }

    pub(in crate::modeling) fn set_viewport_bend_angle_degrees(&mut self, angle: f64) -> bool {
        if !angle.is_finite() || angle == 0. {
            return false;
        }
        let angle = angle.clamp(-180., 180.);
        let row = match self.reference_mode {
            ReferenceMode::Sketch
                if !self.sketch_reference_picking() && self.sketch_bend.reference.is_some() =>
            {
                Some(&mut self.sketch_bend.row)
            }
            ReferenceMode::Edge => self
                .selected
                .and_then(|index| self.rows.as_mut()?.get_mut(index))
                .filter(|row| row.on && row.kind != RowKind::Hem),
            _ => None,
        };
        let Some(row) = row else {
            return false;
        };
        let (field, value) = match (row.kind, &mut row.positioned) {
            (RowKind::SBend, _) => (&mut row.s_angle, angle.abs().min(90.)),
            (RowKind::Jog, _) => (&mut row.angle, angle.abs().min(90.)),
            (_, Some(bend)) => (&mut bend.angle, angle),
            (_, None) => (&mut row.angle, angle.abs()),
        };
        let mut next = field.clone();
        next.set_exact_literal(value, "deg");
        let down = angle.is_sign_negative();
        if field.text == next.text && row.down == down {
            return false;
        }
        *field = next;
        row.down = down;
        self.edited();
        true
    }

    pub(super) fn show_folded_section(
        &self,
        ui: &mut egui::Ui,
        document: &Document,
        review: Option<&FlangeReview>,
    ) {
        let Some(review) = review else {
            return;
        };
        let schematic = if let Some(guide) = self.selected_bend_guide(review) {
            if let (Some(straight), Some(offset)) = (guide.straight_mm, guide.offset_mm()) {
                ui.small(crate::localization::localized_format!(
                    "Straight {straight:.3} mm · offset {offset:.3} mm",
                    "Gerade {straight:.3} mm · Versatz {offset:.3} mm"
                ));
            }
            folded_section(
                &guide.section,
                guide.leg,
                &guide.bends,
                guide.inside_radius_mm,
                review.thickness_mm,
                guide.position,
            )
        } else if let Some(index) = self.sketch_flange_index()
            && self.reference_mode == ReferenceMode::Sketch
            && let Ok(sheet) = self.definition(document)
            && let Ok(parameters) = multicad_core::parameters::evaluate(document)
            && let Ok(resolved) = model::resolve_sheet(document, &parameters, &sheet)
            && let Some(flange) = resolved.flanges.iter().find(|f| f.index == index)
        {
            // Profile-derived outlines and their 3D guides require a solved
            // sketch, but the resolved section dimensions are already known.
            let FlangeGuideSection { points, leg, bends } =
                model::flange_section(flange, resolved.thickness_mm);
            folded_section(
                &points,
                leg,
                &bends,
                flange.inside_radius_mm,
                resolved.thickness_mm,
                flange.position,
            )
        } else {
            None
        };
        let Some(schematic) = schematic else {
            return;
        };
        controls::form_section(ui, "Flange cross-section", None);
        diagram::show(
            ui,
            ("sheet-flange-section", self.feature),
            &schematic,
            195.,
            Default::default(),
            &|_| String::new(),
        );
    }
}

fn section_skin(points: &[[f32; 2]], half: f32, side: f32) -> Vec<[f32; 2]> {
    points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let a = points[index.saturating_sub(1)];
            let b = points[(index + 1).min(points.len() - 1)];
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let offset = side * half / dx.portable_hypot(dy).max(1e-6);
            [point[0] - dy * offset, point[1] + dx * offset]
        })
        .collect()
}

fn folded_section(
    points: &[[f64; 2]],
    leg: [[f64; 2]; 2],
    bends: &[([f64; 2], f64)],
    radius: f64,
    thickness: f64,
    position: Option<FlangePosition>,
) -> Option<Diagram> {
    let [start_x, start_y] = *points.first()?;
    let span = points
        .iter()
        .map(|[x, y]| (x - start_x).abs().max((y - start_y).abs()))
        .fold(thickness, f64::max);
    let scale = 17. / span.max(1e-6);
    let map = |p: [f64; 2]| {
        [
            ((p[0] - start_x) * scale) as f32,
            ((p[1] - start_y) * scale) as f32,
        ]
    };
    let section: Vec<_> = std::iter::once([-8., 0.])
        .chain(points.iter().copied().map(map))
        .collect();
    let half = (thickness * scale * 0.5) as f32;
    let upper = section_skin(&section, half, 1.);
    let lower = section_skin(&section, half, -1.);
    let free = map(leg[1]);
    let bend = map([start_x, start_y]);
    let min_y = section.iter().map(|p| p[1]).fold(0., f32::min) - half;
    let max_y = section.iter().map(|p| p[1]).fold(0., f32::max) + half;
    let max_x = section.iter().map(|p| p[0]).fold(0., f32::max) + half;
    let mut schematic = Diagram::new()
        .path(&upper, false, Line::Outline)
        .path(&lower, false, Line::Outline)
        .line(upper[0], lower[0], Line::Outline)
        .line(*upper.last()?, *lower.last()?, Line::Outline)
        .path(&section, false, Line::Center)
        .circle(bend, 0.4, Line::Outline, true)
        .line(bend, [-6., min_y - 2.], Line::Outline)
        .note([-6., min_y - 3.5], text("Bend start"))
        .circle(free, 0.4, Line::Outline, false)
        .line(free, [max_x + 2.5, max_y + 2.], Line::Outline)
        .note([max_x + 2.5, max_y + 3.5], text("Free end"));
    if let Some(position) = position {
        let angle = bends.first()?.1.to_radians();
        let x = (position.bend_start_offset_mm(angle, radius, thickness) * scale) as f32;
        let [lx, ly] = map(leg[0]);
        let (sin, cos) = (angle as f32).portable_sin_cos();
        let side = match position {
            FlangePosition::Inside => 1.,
            FlangePosition::Center => 0.,
            FlangePosition::Outside => -1.,
        };
        let side = side * (angle as f32).signum();
        let anchored = [lx - sin * half * side, ly + cos * half * side];
        let title = match position {
            FlangePosition::Inside => text("Inside reference"),
            FlangePosition::Center => text("Center reference"),
            FlangePosition::Outside => text("Outside reference"),
        };
        schematic = schematic
            .line([x, min_y - 1.5], [x, max_y + 1.], Line::Hidden)
            .outline_rect(
                anchored[0] - 0.38,
                anchored[1] - 0.38,
                anchored[0] + 0.38,
                anchored[1] + 0.38,
                Line::Outline,
            )
            .line(anchored, [x + 2., min_y - 1.5], Line::Hidden)
            .note([x + 3., min_y - 6.], title);
    }
    Some(schematic)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::parameters::BoundExpression;

    #[test]
    fn reopening_a_signed_formula_preserves_its_source_and_direction() {
        let document = Document::new("Positioned bend").unwrap();
        let angle = Dimension::Expression {
            expression: BoundExpression {
                text: "=-35".into(),
                unit: "deg".into(),
                bindings: vec![],
            },
        };
        let mut fields =
            PositionedBendFields::saved(&angle, FlangePosition::Inside, BendDirection::Down)
                .unwrap();
        assert_eq!(fields.angle.text, "=-35");
        fields.position = FlangePosition::Outside;
        assert_eq!(
            fields.authored_angle(&document).unwrap(),
            (angle, BendDirection::Down)
        );

        fields.angle.text = "25".into();
        assert_eq!(
            fields.authored_angle(&document).unwrap(),
            (model::angle(25.), BendDirection::Up)
        );
    }
}

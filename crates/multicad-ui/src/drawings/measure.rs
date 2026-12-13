mod geometry;
mod picking;

use super::{DrawingEditor, canvas, egui};
use crate::{controls, localization::text};
use geometry::{Measure, Pick};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::EntityId,
    drawings::{self, Annotation, AnnotationGraphic, AnnotationKind, Page, PageAction},
    references::AnalyticGeometry,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DimensionSpace {
    Model,
    Paper,
}

pub(super) struct SheetMeasure {
    page: EntityId,
    revision: u64,
    space: DimensionSpace,
    picks: Vec<Pick>,
    diameter: Option<bool>,
    callout: bool,
    repair: Option<EntityId>,
}

impl SheetMeasure {
    pub(super) fn heading(&self) -> &'static str {
        match self.space {
            DimensionSpace::Model => "Measure",
            DimensionSpace::Paper => "Sheet dimension",
        }
    }

    pub(super) fn hint(&self) -> &'static str {
        text(if self.callout && self.picks.is_empty() {
            "Pick a hole rim"
        } else if self.picks.is_empty() {
            match self.space {
                DimensionSpace::Model => "Pick a model point, line or circle",
                DimensionSpace::Paper => "Pick a paper point, line or circle",
            }
        } else if self.measure().is_some() {
            "Click the sheet to place the dimension"
        } else {
            "Pick another reference"
        })
    }

    fn measure(&self) -> Option<Measure<'_>> {
        let picks = self.picks.iter().collect::<Vec<_>>();
        Measure::from_picks(&picks, self.diameter)
    }

    fn view(&self) -> Option<EntityId> {
        self.picks.first().and_then(|pick| pick.view)
    }

    fn accepts(&self, candidate: &Pick) -> bool {
        if self.callout {
            return self.picks.is_empty() && candidate.hole.is_some() && !candidate.center;
        }
        if self.picks.is_empty() {
            return true;
        }
        if self.picks.len() >= 3 || !self.picks.iter().all(|pick| pick.distinct_from(candidate)) {
            return false;
        }
        let picks = self.picks.iter().chain([candidate]).collect::<Vec<_>>();
        Measure::from_picks(&picks, self.diameter)
            .and_then(Measure::value)
            .is_some_and(|(value, _)| value > 1e-8)
    }
}

impl DrawingEditor {
    pub(super) fn begin_sheet_measure(
        &mut self,
        session: &Session,
        space: DimensionSpace,
    ) -> Result<(), String> {
        let page = self.draft.as_ref().ok_or("Select a page first")?;
        if space == DimensionSpace::Model && page.views.is_empty() {
            return Err("Add a model view first".into());
        }
        if self.placing()
            || self.view_placement_active()
            || self.section_pick.is_some()
            || self.schedules.chooser
            || self.schedules.placing()
        {
            return Err("Finish or cancel the current sheet placement first".into());
        }
        self.error = None;
        self.selected_annotation = None;
        self.sheet_measure = Some(SheetMeasure {
            page: page.id,
            revision: session.revision(),
            space,
            picks: Vec::new(),
            diameter: None,
            callout: false,
            repair: None,
        });
        Ok(())
    }

    pub(super) fn repair_callout(&mut self, session: &Session, id: EntityId) {
        if let Err(message) = self.begin_sheet_measure(session, DimensionSpace::Model) {
            self.error = Some(message);
        } else if let Some(measure) = &mut self.sheet_measure {
            measure.callout = true;
            measure.repair = Some(id);
        }
    }

    pub(super) fn sheet_measure_inspector(&mut self, ui: &mut egui::Ui, session: &Session) {
        let Some(measure) = &mut self.sheet_measure else {
            return;
        };
        if self.selected != Some(measure.page) || session.revision() != measure.revision {
            self.sheet_measure = None;
            self.error = Some("The drawing changed. Start Measure again.".into());
            return;
        }
        ui.label(measure.hint());
        if let Some(Measure::Radial { diameter, circle }) = measure.measure() {
            let hole = circle.hole.as_ref().map(|h| h.text.clone());
            let mut selected = (!measure.callout).then_some(diameter);
            if measure.repair.is_none() {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut selected, Some(true), text("Diameter"));
                    ui.selectable_value(&mut selected, Some(false), text("Radius"));
                    if hole.is_some() {
                        ui.selectable_value(&mut selected, None, text("Hole callout"));
                    }
                });
            }
            measure.diameter = selected;
            measure.callout = selected.is_none();
            if measure.callout
                && let Some(label) = hole
            {
                ui.heading(label);
            }
        }
        if !measure.callout
            && let Some((value, unit)) = measure.measure().and_then(Measure::value)
        {
            ui.heading(match unit {
                "°" => format!("{value:.3}°"),
                _ => format!("{value:.3} mm"),
            });
            let label = match (measure.space, unit) {
                (DimensionSpace::Model, "°") => "True model angle",
                (DimensionSpace::Model, _) => "True model distance",
                (DimensionSpace::Paper, "°") => "Paper angle",
                (DimensionSpace::Paper, _) => "Paper millimeters",
            };
            ui.label(text(label));
        }
        if super::inspector::action(ui, "Cancel", true).clicked() {
            self.sheet_measure = None;
            self.error = None;
            return;
        }
        if measure.picks.is_empty() && measure.space == DimensionSpace::Model {
            if self.preview_matches(session)
                && let Some(result) = &self.feed.result
                && result.dimension_points.is_empty()
                && result.dimension_edges.is_empty()
            {
                ui.small(text("No selectable model geometry in this view. Try an orthographic view with visible edges."));
            }
            if multicad_core::inspection::pins(session.document())
                .next()
                .is_some()
            {
                controls::inspector_collapsing_open(
                    ui,
                    "sheet-measure-pins",
                    text("Use pinned measurement"),
                    false,
                    |ui| self.pin_dimension_controls(ui, session),
                );
            }
        }
    }

    pub(super) fn sheet_measure_overlay(
        &mut self,
        ui: &mut egui::Ui,
        paper: egui::Rect,
        scale: f32,
        session: &mut Session,
    ) {
        let current_model = self.preview_matches(session);
        let (Some(measure), Some(page)) = (&mut self.sheet_measure, &self.draft) else {
            return;
        };
        if measure.page != page.id || measure.revision != session.revision() {
            return;
        }
        let area = ui.clip_rect().intersect(paper);
        let response = ui
            .interact(area, ui.id().with("sheet-measure"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        let painter = ui.painter().with_clip_rect(area);
        let color = egui::Color32::from_rgb(25, 115, 180);
        let mark = |at| painter.circle_stroke(at, 5., egui::Stroke::new(1.7, color));
        let screen = |mm| picking::screen(paper, scale, mm);
        let view = page
            .views
            .iter()
            .find(|view| Some(view.id) == measure.view());
        for pick in &measure.picks {
            let point = pick.point().or_else(|| {
                let AnalyticGeometry::Line { a_mm, b_mm } = pick.geometry else {
                    return None;
                };
                Some(std::array::from_fn(|i| a_mm[i].midpoint(b_mm[i])))
            });
            if let Some(point) = point {
                mark(screen(geometry::paper_point(view, point)));
            }
        }
        let Some(pointer) = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
        else {
            return;
        };
        let target = match measure.space {
            DimensionSpace::Model if current_model => {
                self.feed.result.as_deref().and_then(|result| {
                    picking::model(page, result, measure.view(), paper, scale, area, pointer)
                })
            }
            DimensionSpace::Model => None,
            DimensionSpace::Paper => picking::paper_geometry(page, paper, scale, area, pointer),
        };
        let raw = canvas::paper_point(paper, scale, pointer);
        let clicked = response.clicked_by(egui::PointerButton::Primary);
        if let Some((pick, at)) = target
            && measure.accepts(&pick)
        {
            mark(at);
            if measure.picks.len() == 2 {
                painter.text(
                    at + egui::vec2(8., -8.),
                    egui::Align2::LEFT_BOTTOM,
                    text("Click to choose angle"),
                    egui::FontId::proportional(12.),
                    color,
                );
            }
            if clicked {
                measure.picks.push(pick.fresh());
                self.error = None;
            }
            return;
        }
        if let Some(dimension) = measure.measure() {
            if measure.space == DimensionSpace::Model && !current_model {
                return;
            }
            if let Some((kind, graphic)) = dimension
                .placement(page, view, raw, measure.callout)
                .filter(|(_, graphic)| inside(page, raw, graphic, measure.callout))
            {
                canvas::paint_annotation_graphic(
                    &painter, paper.min, scale, &kind, &graphic, 0.18, color,
                );
                if clicked
                    && let Err(error) = self.commit_sheet_dimension(session, kind, Channel::Ui)
                {
                    self.error = Some(error);
                }
            } else if clicked {
                self.error = Some("Choose a dimension position inside the printable sheet.".into());
            }
        } else if measure.space == DimensionSpace::Paper && clicked {
            let ortho = ui
                .input(|input| input.modifiers.shift)
                .then(|| measure.picks.last().and_then(Pick::point))
                .flatten();
            let pick = picking::paper_point_at(page, raw, ortho);
            if inside_printable(page, raw) && measure.accepts(&pick) {
                measure.picks.push(pick);
                self.error = None;
            }
        }
    }

    pub(crate) fn measuring(&self) -> bool {
        self.sheet_measure.is_some()
    }

    // Use the same evaluated references as the canvas, without screen rounding
    // or ambiguity when two projected points lie on top of one another.
    pub(crate) fn dimension_references(
        &mut self,
        session: &Session,
        ordinal: Option<usize>,
    ) -> Result<String, String> {
        let page = self.draft.as_ref().ok_or("Select a page")?;
        let measure = self
            .sheet_measure
            .as_ref()
            .ok_or("Start drawing-dimension first")?;
        if measure.page != page.id
            || measure.revision != session.revision()
            || measure.space != DimensionSpace::Model
            || !self.preview_matches(session)
        {
            return Err("Wait for a current model dimension preview".into());
        }
        let result = self
            .feed
            .result
            .as_deref()
            .ok_or("Wait for the drawing preview")?;
        let mut rows = Vec::new();
        let mut index = 0;
        let mut target = None;
        for (i, view) in page.views.iter().enumerate() {
            let mut add = |pick: Pick| {
                index += 1;
                if let Some(n) = ordinal {
                    if n == index {
                        target = Some(pick);
                    }
                } else {
                    rows.push(format!(
                        "{index} · view {} · {}{:?}",
                        i + 1,
                        if pick.center { "center of " } else { "" },
                        pick.geometry
                    ));
                }
            };
            for point in result.dimension_points.get(&view.id).into_iter().flatten() {
                add(Pick {
                    view: Some(view.id),
                    reference: Some(point.reference.clone()),
                    hole: None,
                    geometry: AnalyticGeometry::Point {
                        position_mm: point.world_mm,
                    },
                    center: false,
                });
            }
            for edge in result.dimension_edges.get(&view.id).into_iter().flatten() {
                let pick = Pick {
                    view: Some(view.id),
                    reference: Some(edge.reference.clone()),
                    hole: edge.hole.clone(),
                    geometry: edge.geometry,
                    center: false,
                };
                if matches!(pick.geometry, AnalyticGeometry::CircularArc { .. }) {
                    add(Pick {
                        center: true,
                        ..pick.clone()
                    });
                }
                if edge.visible_paths_mm.iter().any(|path| path.len() >= 2) {
                    add(pick);
                }
            }
        }
        if ordinal.is_none() {
            if rows.is_empty() {
                return Err("No dimension references in the current views".into());
            }
            return Ok(rows.join("\n"));
        }
        let pick = target
            .filter(|p| measure.accepts(p))
            .ok_or("Choose a compatible reference from paper references")?;
        let measure = self.sheet_measure.as_mut().unwrap();
        measure.picks.push(pick.fresh());
        Ok(measure.hint().into())
    }

    pub(crate) fn dimension_coordinate(
        &mut self,
        session: &mut Session,
        point: [f64; 2],
        channel: Channel,
    ) -> Result<String, String> {
        let page = self.draft.as_ref().ok_or("Select a page")?;
        let current = self.preview_matches(session);
        let measure = self
            .sheet_measure
            .as_mut()
            .ok_or("Start a dimension first")?;
        if measure.page != page.id
            || measure.revision != session.revision()
            || (measure.space == DimensionSpace::Model && !current)
        {
            return Err("Wait for the current drawing page".into());
        }
        if let Some(dimension) = measure.measure() {
            let view = page.views.iter().find(|v| Some(v.id) == measure.view());
            let (kind, _) = dimension
                .placement(page, view, point, measure.callout)
                .filter(|(_, graphic)| inside(page, point, graphic, measure.callout))
                .ok_or("Place the dimension inside the printable sheet")?;
            self.commit_sheet_dimension(session, kind, channel)?;
            return Ok("Dimension placed · Undo removes it".into());
        }
        if measure.space == DimensionSpace::Model {
            return Err("Pick a model reference with paper ref N first".into());
        }
        let pick = picking::paper_point_at(page, point, None);
        if !inside_printable(page, point) || !measure.accepts(&pick) {
            return Err("Choose a distinct point on the printable sheet".into());
        }
        measure.picks.push(pick);
        Ok(measure.hint().into())
    }

    fn commit_sheet_dimension(
        &mut self,
        session: &mut Session,
        kind: AnnotationKind,
        channel: Channel,
    ) -> Result<(), String> {
        let book = self.book.ok_or("Create a drawing first")?;
        let revision = self.revision.ok_or("Reload this page")?;
        let mut saved = self.original.clone().ok_or("Select a saved drawing page")?;
        let mut draft = self.draft.clone().ok_or("Select a page first")?;
        if let AnnotationKind::Dimension { view, .. } = &kind
            && !saved
                .views
                .iter()
                .find(|candidate| candidate.id == *view)
                .is_some_and(|original| draft.views.iter().any(|candidate| candidate == original))
        {
            return Err("Apply this view's edits before placing its dimension".into());
        }
        let repair = self.sheet_measure.as_ref().and_then(|m| m.repair);
        let id = repair.unwrap_or_else(EntityId::new);
        let annotation = Annotation { id, kind };
        annotation
            .validate(&draft)
            .map_err(|error| error.to_string())?;
        for page in [&mut draft, &mut saved] {
            if repair.is_some() {
                let old = page
                    .annotations
                    .iter_mut()
                    .find(|a| a.id == id)
                    .ok_or("The original callout was removed")?;
                *old = annotation.clone();
            } else {
                page.annotations.push(annotation.clone());
            }
        }
        let prepared = drawings::prepare(
            session,
            revision,
            Actor::local(channel),
            book,
            PageAction::Replace(saved.clone()),
        )
        .map_err(|error| error.to_string())?;
        session
            .commit(prepared)
            .map_err(|error| error.to_string())?;
        self.original = Some(saved);
        self.draft = Some(draft);
        self.revision = Some(session.revision());
        self.selected_annotation = Some(id);
        self.selected_view = None;
        self.sheet_measure = None;
        self.error = None;
        self.notice = Some("Dimension placed · Undo removes it".into());
        Ok(())
    }
}

fn inside_printable(page: &Page, [x, y]: [f64; 2]) -> bool {
    let [width, height] = page.settings.dimensions();
    let margin = page.settings.margin_mm;
    (margin..=width - margin).contains(&x) && (margin..=height - margin).contains(&y)
}

fn inside(page: &Page, pointer: [f64; 2], graphic: &AnnotationGraphic, callout: bool) -> bool {
    inside_printable(page, pointer)
        && inside_printable(page, graphic.text_mm)
        && (!callout
            || inside_printable(
                page,
                [
                    graphic.text_mm[0] + drawings::CHAR_MM * graphic.text.chars().count() as f64,
                    graphic.text_mm[1] - 3.,
                ],
            ))
        && graphic
            .lines
            .iter()
            .flatten()
            .copied()
            .all(|point| inside_printable(page, point))
}

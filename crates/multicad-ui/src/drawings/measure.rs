use super::{DrawingEditor, canvas, egui};
use crate::{controls, localization::text};
use multicad_core::{
    commands::Session,
    document::EntityId,
    drawings::{
        self, AnnotationKind, DimensionMeasure, DrawingEvaluation, DrawingView, LinearDirection,
        ModelDimensionPoint, Page,
    },
};
use multicad_precision::PortableMath as _;

const PRECISION: u8 = 3;
const PICK_RADIUS: f32 = 9.;

pub(super) struct SheetMeasure {
    page: EntityId,
    revision: u64,
    view: Option<EntityId>,
    a: Option<ModelDimensionPoint>,
    b: Option<ModelDimensionPoint>,
    placing: bool,
}

impl SheetMeasure {
    pub(super) fn hint(&self) -> &'static str {
        text(if self.placing {
            "Click where the dimension line should go"
        } else if self.b.is_some() {
            "Choose Place dimension to add this result to the sheet"
        } else if self.a.is_some() {
            "Click a second visible model corner in the same view"
        } else {
            "Click a visible model corner on the sheet"
        })
    }

    fn pair(&self) -> Option<(&ModelDimensionPoint, &ModelDimensionPoint)> {
        Some((self.a.as_ref()?, self.b.as_ref()?))
    }
}

fn paper_point(view: &DrawingView, point: &ModelDimensionPoint) -> [f64; 2] {
    view.paper_point(drawings::view_coordinates(view, point.world_mm))
}

fn point_on_canvas(paper: egui::Rect, scale: f32, mm: [f64; 2]) -> egui::Pos2 {
    paper.min + egui::vec2(mm[0] as f32, mm[1] as f32) * scale
}

fn nearest<'a>(
    page: &'a Page,
    publication: &'a DrawingEvaluation,
    measure: &SheetMeasure,
    to_screen: impl Fn([f64; 2]) -> egui::Pos2,
    pointer: egui::Pos2,
    clip: egui::Rect,
) -> Option<(&'a DrawingView, &'a ModelDimensionPoint, egui::Pos2)> {
    page.views
        .iter()
        .filter(|view| measure.view.is_none_or(|id| view.id == id))
        .flat_map(|view| {
            publication
                .dimension_points
                .get(&view.id)
                .into_iter()
                .flatten()
                .map(move |point| (view, point))
        })
        .filter_map(|(view, point)| {
            let screen = to_screen(paper_point(view, point));
            let distance = pointer.distance(screen);
            (clip.contains(screen) && distance <= PICK_RADIUS)
                .then_some((view, point, screen, distance))
        })
        .min_by(|a, b| a.3.total_cmp(&b.3))
        .map(|(view, point, screen, _)| (view, point, screen))
}

impl DrawingEditor {
    pub(super) fn begin_sheet_measure(&mut self, session: &Session) -> Result<(), String> {
        let page = self
            .draft
            .as_ref()
            .filter(|page| !page.views.is_empty())
            .ok_or("Add a model view first")?;
        if self.placing()
            || self.view_placement_active()
            || self.section_pick.is_some()
            || self.schedules.chooser
            || self.schedules.placing()
        {
            return Err("Finish or cancel the current sheet placement first".into());
        }
        self.error = None;
        self.sheet_measure = Some(SheetMeasure {
            page: page.id,
            revision: session.revision(),
            view: None,
            a: None,
            b: None,
            placing: false,
        });
        Ok(())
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
        if let Some((a, b)) = measure.pair() {
            let distance = drawings::model_point_distance(a.world_mm, b.world_mm);
            ui.heading(format!("{distance:.3} mm"));
            ui.label(text("True model distance"));
            if !measure.placing && ui.button(text("Place dimension")).clicked() {
                measure.placing = true;
            }
        }
        if ui.button(text("Cancel")).clicked() {
            self.sheet_measure = None;
            self.error = None;
            return;
        }
        if measure.a.is_none() {
            if self.preview_matches(session)
                && let Some(result) = &self.feed.result
                && result.dimension_points.is_empty()
            {
                ui.small(text("No selectable model corners in this view. Try an orthographic view with visible edges."));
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
                    |ui| {
                        self.pin_dimension_controls(ui, session);
                    },
                );
            }
        }
    }

    pub(super) fn sheet_measure_overlay(
        &mut self,
        ui: &mut egui::Ui,
        paper: egui::Rect,
        scale: f32,
        session: &Session,
    ) {
        if !self.preview_matches(session) {
            return;
        }
        let (Some(measure), Some(page), Some(result)) =
            (&mut self.sheet_measure, &self.draft, &self.feed.result)
        else {
            return;
        };
        if measure.page != page.id || measure.revision != session.revision() {
            return;
        }
        let area = ui.clip_rect().intersect(paper);
        let response = ui
            .interact(area, ui.id().with("sheet-measure"), egui::Sense::click())
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        let to_screen = |mm| point_on_canvas(paper, scale, mm);
        let painter = ui.painter().with_clip_rect(area);
        let color = egui::Color32::from_rgb(25, 115, 180);
        let mark = |at| painter.circle_stroke(at, 5., egui::Stroke::new(1.7, color));
        let view = page.views.iter().find(|view| Some(view.id) == measure.view);
        if let Some(view) = view {
            for point in [&measure.a, &measure.b].into_iter().flatten() {
                mark(to_screen(paper_point(view, point)));
            }
        }
        let Some(pointer) = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
        else {
            return;
        };
        if measure.placing {
            let (Some(view), Some((a, b))) = (view, measure.pair()) else {
                return;
            };
            let coordinate = (pointer - paper.min) / scale;
            if let Some((kind, graphic)) =
                placement(page, view, a, b, [coordinate.x.into(), coordinate.y.into()])
            {
                canvas::paint_annotation_graphic(
                    &painter, paper.min, scale, &kind, &graphic, 0.18, color,
                );
                if response.clicked() {
                    match self.push_annotation(kind) {
                        Ok(()) => self.error = None,
                        Err(error) => self.error = Some(error),
                    }
                }
            } else if response.clicked() {
                self.error = Some("Choose a dimension position inside the printable sheet.".into());
            }
        } else if measure.b.is_none()
            && let Some((view, point, at)) =
                nearest(page, result, measure, to_screen, pointer, area)
        {
            mark(at);
            if response.clicked() {
                let mut point = point.clone();
                point.reference.intent.id = EntityId::new();
                if let Some(a) = &measure.a {
                    let [u, v] = paper_point(view, a);
                    let [x, y] = paper_point(view, &point);
                    if (u - x).portable_hypot(v - y) > 1e-6 {
                        measure.b = Some(point);
                        self.error = None;
                    } else {
                        self.error = Some("Pick a different model corner.".into());
                    }
                } else {
                    measure.a = Some(point);
                    measure.view = Some(view.id);
                }
            }
        }
    }
}

fn placement(
    page: &Page,
    view: &DrawingView,
    a: &ModelDimensionPoint,
    b: &ModelDimensionPoint,
    pointer: [f64; 2],
) -> Option<(AnnotationKind, drawings::AnnotationGraphic)> {
    let [ax, ay] = paper_point(view, a);
    let [bx, by] = paper_point(view, b);
    let span = (bx - ax).portable_hypot(by - ay);
    let offset = ((pointer[0] - ax) * (by - ay) - (pointer[1] - ay) * (bx - ax)) / span;
    if !offset.is_finite() || offset.abs() > 500. {
        return None;
    }
    let graphic = drawings::linear_dimension(
        view,
        a.world_mm,
        b.world_mm,
        LinearDirection::TrueLength,
        offset,
        PRECISION,
        false,
    );
    let [width, height] = page.settings.dimensions();
    let margin = page.settings.margin_mm;
    let inside = |[x, y]: [f64; 2]| {
        (margin..=width - margin).contains(&x) && (margin..=height - margin).contains(&y)
    };
    if !inside(pointer)
        || !graphic.lines.iter().flatten().copied().all(inside)
        || !inside(graphic.text_mm)
    {
        return None;
    }
    let kind = AnnotationKind::Dimension {
        view: view.id,
        measure: Box::new(DimensionMeasure::Linear {
            a: a.reference.clone(),
            b: b.reference.clone(),
            direction: LinearDirection::TrueLength,
        }),
        offset_mm: offset,
        precision: PRECISION,
        reference: false,
    };
    Some((kind, graphic))
}

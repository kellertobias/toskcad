use super::geometry::{Pick, paper_point};
use crate::egui;
use multicad_core::{
    document::EntityId,
    drawings::{AnnotationKind, DraftGeometry, DrawingEvaluation, Page},
    references::{AnalyticGeometry, ReferenceFrame},
};

const PICK_POINTS: f32 = 9.;

pub(super) fn screen(paper: egui::Rect, scale: f32, mm: [f64; 2]) -> egui::Pos2 {
    paper.min + egui::vec2(mm[0] as f32, mm[1] as f32) * scale
}

fn closest(pointer: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> egui::Pos2 {
    let direction = b - a;
    let length = direction.length_sq();
    if length <= f32::EPSILON {
        return a;
    }
    a + direction * ((pointer - a).dot(direction) / length).clamp(0., 1.)
}

struct Target {
    at: egui::Pos2,
    target: Pick,
    distance: f32,
    edge: bool,
}

impl Target {
    fn offer(
        best: &mut Option<Self>,
        clip: egui::Rect,
        pointer: egui::Pos2,
        at: egui::Pos2,
        target: Pick,
        edge: bool,
    ) {
        let distance = pointer.distance(at);
        if clip.contains(at)
            && distance <= PICK_POINTS
            && best.as_ref().is_none_or(|current| {
                let score = |distance: f32, edge: bool| distance + if edge { 3. } else { 0. };
                score(distance, edge) < score(current.distance, current.edge)
            })
        {
            *best = Some(Self {
                at,
                target,
                distance,
                edge,
            });
        }
    }
}

pub(super) fn model(
    page: &Page,
    result: &DrawingEvaluation,
    selected_view: Option<EntityId>,
    paper: egui::Rect,
    scale: f32,
    clip: egui::Rect,
    pointer: egui::Pos2,
) -> Option<(Pick, egui::Pos2)> {
    let mut best = None;
    let to_screen = |mm| screen(paper, scale, mm);
    for view in page
        .views
        .iter()
        .filter(|view| selected_view.is_none_or(|id| id == view.id))
    {
        for point in result.dimension_points.get(&view.id).into_iter().flatten() {
            let at = to_screen(paper_point(Some(view), point.world_mm));
            Target::offer(
                &mut best,
                clip,
                pointer,
                at,
                Pick {
                    view: Some(view.id),
                    reference: Some(point.reference.clone()),
                    hole: None,
                    geometry: AnalyticGeometry::Point {
                        position_mm: point.world_mm,
                    },
                    center: false,
                },
                false,
            );
        }
        for edge in result.dimension_edges.get(&view.id).into_iter().flatten() {
            let target = |center| Pick {
                view: Some(view.id),
                reference: Some(edge.reference.clone()),
                hole: edge.hole.clone(),
                geometry: edge.geometry,
                center,
            };
            if let AnalyticGeometry::CircularArc { frame, .. } = edge.geometry {
                let at = to_screen(paper_point(Some(view), frame.origin_mm));
                Target::offer(&mut best, clip, pointer, at, target(true), false);
            }
            let at = edge
                .visible_paths_mm
                .iter()
                .flat_map(|path| path.windows(2))
                .map(|pair| {
                    closest(
                        pointer,
                        to_screen(view.paper_point(pair[0])),
                        to_screen(view.paper_point(pair[1])),
                    )
                })
                .min_by(|a, b| pointer.distance_sq(*a).total_cmp(&pointer.distance_sq(*b)));
            if let Some(at) = at {
                Target::offer(&mut best, clip, pointer, at, target(false), true);
            }
        }
    }
    best.map(|best| (best.target, best.at))
}

fn world([x, y]: [f64; 2]) -> [f64; 3] {
    [x, y, 0.]
}

pub(super) fn paper_geometry(
    page: &Page,
    paper: egui::Rect,
    scale: f32,
    clip: egui::Rect,
    pointer: egui::Pos2,
) -> Option<(Pick, egui::Pos2)> {
    let mut best = None;
    let to_screen = |mm| screen(paper, scale, mm);
    let raw = super::super::canvas::paper_point(paper, scale, pointer);
    for annotation in &page.annotations {
        let AnnotationKind::Draft { geometry, .. } = &annotation.kind else {
            continue;
        };
        let points = match geometry {
            DraftGeometry::Line { .. } | DraftGeometry::Hatch { .. } => {
                super::super::placement::handles(&annotation.kind)
            }
            DraftGeometry::Arc { .. } => super::super::placement::handles(&annotation.kind)
                .into_iter()
                .skip(1)
                .collect(),
            DraftGeometry::Circle { .. } => Vec::new(),
        };
        for point in points {
            Target::offer(
                &mut best,
                clip,
                pointer,
                to_screen(point),
                Pick::paper(
                    AnalyticGeometry::Point {
                        position_mm: world(point),
                    },
                    false,
                ),
                false,
            );
        }
        let circle = |center, radius_mm, start_rad, sweep_rad| AnalyticGeometry::CircularArc {
            frame: ReferenceFrame {
                origin_mm: world(center),
                u: [1., 0., 0.],
                v: [0., 1., 0.],
            },
            radius_mm,
            start_rad,
            sweep_rad,
        };
        let shape = match geometry {
            DraftGeometry::Line { a, b } => AnalyticGeometry::Line {
                a_mm: world(*a),
                b_mm: world(*b),
            },
            DraftGeometry::Circle { center, radius_mm } => {
                circle(*center, *radius_mm, 0., std::f64::consts::TAU)
            }
            DraftGeometry::Arc {
                center,
                radius_mm,
                start_deg,
                sweep_deg,
            } => circle(
                *center,
                *radius_mm,
                start_deg.to_radians(),
                sweep_deg.to_radians(),
            ),
            DraftGeometry::Hatch { .. } => continue,
        };
        if let AnalyticGeometry::CircularArc { frame, .. } = shape {
            let at = to_screen([frame.origin_mm[0], frame.origin_mm[1]]);
            Target::offer(
                &mut best,
                clip,
                pointer,
                at,
                Pick::paper(shape, true),
                false,
            );
        }
        if let Some(mm) = super::super::placement::closest_on_drafting(raw, geometry) {
            Target::offer(
                &mut best,
                clip,
                pointer,
                to_screen(mm),
                Pick::paper(shape, false),
                true,
            );
        }
    }
    best.map(|best| (best.target, best.at))
}

pub(super) fn paper_point_at(page: &Page, raw: [f64; 2], ortho: Option<[f64; 3]>) -> Pick {
    let grid = super::super::placement::GRID_MM;
    let mut point = raw.map(|value| (value / grid).round() * grid);
    if let Some([x, y, _]) = ortho {
        if (point[0] - x).abs() >= (point[1] - y).abs() {
            point[1] = y;
        } else {
            point[0] = x;
        }
    }
    let margin = page.settings.margin_mm;
    let point =
        std::array::from_fn(|i| point[i].clamp(margin, page.settings.dimensions()[i] - margin));
    Pick::paper(
        AnalyticGeometry::Point {
            position_mm: world(point),
        },
        false,
    )
}

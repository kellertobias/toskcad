use super::*;
use crate::{
    sketch_snap::{Axis, DwellEvent, POINT_SNAP_PX, Query, Reference, SnapGeometry, TargetKind},
    viewport::paint_reference_guides,
};

pub(super) fn midpoint(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [(a[0] + b[0]) / 2., (a[1] + b[1]) / 2.]
}

#[derive(Default)]
pub(in crate::modeling) struct WallSnapTargets {
    pub corners: Vec<[f64; 2]>,
    corner_ids: Vec<EntityId>,
    midpoints: Vec<(EntityId, [f64; 2])>,
}

impl From<PlanTargets> for WallSnapTargets {
    fn from(targets: PlanTargets) -> Self {
        Self {
            corner_ids: targets.corners.iter().map(|_| EntityId::new()).collect(),
            corners: targets.corners,
            midpoints: targets
                .wall_midpoints
                .into_iter()
                .map(|point| (EntityId::new(), point))
                .collect(),
        }
    }
}

impl OutlineEditor {
    pub(super) fn snap_wall_drawing(
        &mut self,
        targets: &WallSnapTargets,
        points: &[[f64; 2]],
        raw: [f64; 2],
        pointer: egui::Pos2,
        frame: Frame,
        view: &TerminationViewport<'_>,
    ) -> Option<Snapped> {
        let current_corners = self.ids.iter().copied().zip(points.iter().copied());
        let saved_corners = targets
            .corner_ids
            .iter()
            .copied()
            .zip(targets.corners.iter().copied());
        let current_midpoints = self
            .ids
            .iter()
            .copied()
            .zip(points.windows(2).map(|p| midpoint(p[0], p[1])));
        let geometry = SnapGeometry::from_plan_points(
            current_corners.chain(saved_corners),
            current_midpoints.chain(targets.midpoints.iter().copied()),
        );
        self.snap_assist.revalidate(&geometry);
        let screen = |point| project(view, frame, point);
        let query = Query {
            pointer_mm: raw,
            pointer_px: [pointer.x, pointer.y],
            to_screen: &|p| screen(p).map(|screen| [screen.x, screen.y]),
            from: None,
        };
        let ctx = view.painter.ctx();
        let outcome = self
            .snap_assist
            .update(&geometry, &query, ctx.input(|input| input.time));
        if let Some(wait) = outcome.repaint_after {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        match outcome.event {
            Some(DwellEvent::Acquired(_)) => {
                self.message = Some("Reference acquired · dwell again to release".into())
            }
            Some(DwellEvent::Released(_)) => self.message = Some("Reference released".into()),
            None => {}
        }
        if self.ortho
            && outcome
                .target
                .as_ref()
                .is_none_or(|target| target.key.class() >= 2)
            && let Some(point) =
                aligned_intersection(self.snap_assist.references(), points, raw, pointer, screen)
        {
            return Some(Snapped {
                point,
                kind: SnapKind::Plan(TargetKind::GuideIntersection),
            });
        }
        outcome.target.map(|target| Snapped {
            point: target.position,
            kind: SnapKind::Plan(target.kind),
        })
    }

    pub(super) fn paint_wall_guides(&self, view: &TerminationViewport<'_>, frame: Frame) {
        paint_reference_guides(
            view.painter,
            view.rect,
            self.snap_assist.references(),
            |p| project(view, frame, p),
        );
    }
}

fn project(view: &TerminationViewport<'_>, frame: Frame, p: [f64; 2]) -> Option<egui::Pos2> {
    let [x, y, _] = view
        .camera
        .project(frame.point(p).map(|v| v as f32), view.rect);
    (x.is_finite() && y.is_finite()).then_some(egui::pos2(x, y))
}

fn aligned_intersection(
    references: &[Reference],
    points: &[[f64; 2]],
    raw: [f64; 2],
    pointer: egui::Pos2,
    screen: impl Fn([f64; 2]) -> Option<egui::Pos2>,
) -> Option<[f64; 2]> {
    let &start = points.last()?;
    let movement = sub(raw, start);
    let travel = dist(raw, start);
    if travel <= 1e-6 {
        return None;
    }
    let previous_normal = points.iter().rev().nth(1).and_then(|&previous| {
        let [dx, dy] = sub(start, previous);
        let length = dist(start, previous);
        (length > 1e-6).then(|| [-dy / length, dx / length])
    });
    let alignment = |d: [f64; 2]| d[0] * movement[0] + d[1] * movement[1];
    let direction = [[1., 0.], [0., 1.]]
        .into_iter()
        .chain(previous_normal)
        .max_by(|a, b| alignment(*a).abs().total_cmp(&alignment(*b).abs()))?;
    let forward = alignment(direction);
    if forward.abs() / travel < ORTHO_DEG.to_radians().portable_cos() {
        return None;
    }

    references
        .iter()
        .flat_map(|reference| {
            reference.guides().into_iter().filter_map(move |(axis, _)| {
                let component = match axis {
                    Axis::Horizontal => 1,
                    Axis::Vertical => 0,
                    Axis::Edge(_) => return None,
                };
                if direction[component].abs() <= 1e-9 {
                    return None;
                }
                let position = reference.position[component];
                let distance = (position - start[component]) / direction[component];
                if distance * forward <= 1e-6 {
                    return None;
                }
                let mut point = [
                    start[0] + distance * direction[0],
                    start[1] + distance * direction[1],
                ];
                point[component] = position;
                Some(point)
            })
        })
        .filter_map(|point| screen(point).map(|p| (p.distance(pointer), point)))
        .filter(|&(error, _)| error <= POINT_SNAP_PX)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, point)| point)
}

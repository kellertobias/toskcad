//! Select one authored closed boundary from a current solved sketch.
use super::{EntityId, Frame, Pos2, Rect, Session, SketchEditor, viewport_panes::PaneView};
use crate::{
    egui,
    sketch_evaluation::{EvaluationStamp, SketchPresentation},
};
use multicad_core::{
    model::{ResolvedWallRoute, WallRoute, resolve_compound_cutout_outline},
    sketch::{Datum, Geometry},
    sketch_regions::Boundary,
};
use std::collections::{BTreeMap, BTreeSet};

fn whole_boundary(boundary: &Boundary) -> bool {
    boundary.edges.iter().all(|edge| edge.fragment.is_none())
}

fn endpoint_keys(curve: &Geometry) -> Option<[[u64; 2]; 2]> {
    let ends = match curve {
        Geometry::Line { a, b, .. } | Geometry::Arc { a, b, .. } => [*a, *b],
        Geometry::BSpline { poles, .. } => [*poles.first()?, *poles.last()?],
        Geometry::Circle { .. } | Geometry::Rectangle { .. } => return None,
    };
    Some(ends.map(|point| point.map(|v| if v == 0. { 0 } else { v.to_bits() })))
}

fn closed_components(
    geometry: Vec<&Geometry>,
    sketch: EntityId,
) -> Vec<(Vec<EntityId>, ResolvedWallRoute)> {
    let endpoints: Vec<_> = geometry.iter().map(|curve| endpoint_keys(curve)).collect();
    let mut at = BTreeMap::<_, Vec<usize>>::new();
    for (index, ends) in endpoints.iter().enumerate() {
        for &point in ends.iter().flatten() {
            at.entry(point).or_default().push(index);
        }
    }
    let mut outlines = Vec::new();
    let mut visited = vec![false; geometry.len()];
    for first in 0..geometry.len() {
        if visited[first] {
            continue;
        }
        let mut pending = vec![first];
        let mut component = Vec::new();
        visited[first] = true;
        while let Some(index) = pending.pop() {
            component.push(index);
            for point in endpoints[index].iter().flatten() {
                for next in at.remove(point).into_iter().flatten() {
                    if !visited[next] {
                        visited[next] = true;
                        pending.push(next);
                    }
                }
            }
        }
        if component.len() > multicad_core::model::MAX_WALL_POINTS {
            continue;
        }
        let atoms: Vec<_> = component
            .iter()
            .map(|&index| geometry[index].clone())
            .collect();
        let mut curves: Vec<_> = atoms.iter().map(Geometry::id).collect();
        curves.sort_unstable();
        let source = WallRoute::Sketch { sketch, curves };
        if let Ok(route) = resolve_compound_cutout_outline(&source, &atoms, Some(Datum::Xy.frame()))
            && let WallRoute::Sketch { curves, .. } = source
        {
            outlines.push((curves, route));
        }
    }
    outlines
}

fn fallback_outlines(
    presentation: &SketchPresentation,
    sketch: EntityId,
) -> Vec<(Vec<EntityId>, ResolvedWallRoute)> {
    let construction: BTreeSet<_> = presentation
        .evaluated
        .canonical()
        .sketch
        .curves
        .iter()
        .filter(|curve| curve.construction)
        .map(|curve| curve.id)
        .collect();
    closed_components(
        presentation
            .geometry
            .iter()
            .filter(|curve| !construction.contains(&curve.id()))
            .collect(),
        sketch,
    )
}

type Segment = [[f64; 2]; 2];

struct OutlineDisplay {
    curves: Vec<EntityId>,
    segments: Vec<Segment>,
    bounds: [[f64; 2]; 2],
}

impl OutlineDisplay {
    fn new(curves: Vec<EntityId>, segments: Vec<Segment>) -> Option<Self> {
        let start = segments.first()?[0];
        let mut bounds = [start, start];
        for point in segments.iter().flatten() {
            for axis in 0..2 {
                bounds[0][axis] = bounds[0][axis].min(point[axis]);
                bounds[1][axis] = bounds[1][axis].max(point[axis]);
            }
        }
        Some(Self {
            curves,
            segments,
            bounds,
        })
    }

    fn contains(&self, point: [f64; 2]) -> bool {
        if (0..2)
            .any(|axis| point[axis] < self.bounds[0][axis] || point[axis] > self.bounds[1][axis])
        {
            return false;
        }
        let mut inside = false;
        for &[a, b] in &self.segments {
            let [ax, ay] = [a[0] - point[0], a[1] - point[1]];
            let [bx, by] = [b[0] - point[0], b[1] - point[1]];
            if (ay > 0.) != (by > 0.) && ax + (bx - ax) * (-ay) / (by - ay) > 0. {
                inside = !inside;
            }
        }
        inside
    }
}

#[derive(Default)]
pub(super) struct CutoutOutlineCache {
    stamp: Option<EvaluationStamp>,
    sketches: BTreeMap<EntityId, Vec<OutlineDisplay>>,
    segments: usize,
}

impl CutoutOutlineCache {
    const SEGMENT_BUDGET: usize = 65_536;

    pub(super) fn clear(&mut self) {
        if self.stamp.is_some() {
            *self = Self::default();
        }
    }

    fn outlines(
        &mut self,
        presentation: &SketchPresentation,
        sketch: EntityId,
    ) -> &[OutlineDisplay] {
        if self.stamp != Some(presentation.stamp) {
            self.clear();
            self.stamp = Some(presentation.stamp);
        }
        self.sketches.entry(sketch).or_insert_with(|| {
            let mut outlines = Vec::new();
            for (curves, route) in fallback_outlines(presentation, sketch) {
                let left = Self::SEGMENT_BUDGET - self.segments;
                if left == 0 {
                    break;
                }
                let segments: Vec<_> = route
                    .curves
                    .iter()
                    .flat_map(Geometry::segments)
                    .take(left + 1)
                    .collect();
                if segments.len() <= left
                    && let Some(hint) = OutlineDisplay::new(curves, segments)
                {
                    self.segments += hint.segments.len();
                    outlines.push(hint);
                }
            }
            outlines
        })
    }
}

impl SketchEditor {
    pub(super) fn cutout_outline_at_point(
        &self,
        session: &Session,
        sketch: EntityId,
        frame: Frame,
        rect: Rect,
        pointer: Pos2,
    ) -> Option<(f32, Vec<EntityId>)> {
        let presentation = self.sketch_evaluation.current(sketch)?;
        if !presentation
            .evaluated
            .is_current(session.document(), session.revision())
        {
            return None;
        }
        let point = self.camera.on_plane(pointer, rect, frame)?;
        let depth = self
            .camera
            .project(frame.point(point).map(|p| p as f32), rect)[2];
        if !depth.is_finite() || depth <= 0. {
            return None;
        }
        let profile = presentation
            .fills
            .iter()
            .filter(|fill| fill.contains(point))
            .filter_map(|fill| presentation.regions.resolve(&fill.intent))
            .filter(|region| whole_boundary(&region.outer))
            .min_by(|a, b| a.area_mm2.total_cmp(&b.area_mm2));
        if let Some(profile) = profile {
            return Some((depth, profile.outer.intent.curves.iter().copied().collect()));
        }
        // A provider can refuse a region containing a spline. The fallback
        // samples the solved closed boundary only for viewport hit-testing.
        // Preview still validates the original authored curves in native geometry.
        let mut cache = self.cutout_outline_cache.borrow_mut();
        let mut hits = cache
            .outlines(presentation, sketch)
            .iter()
            .filter(|outline| outline.contains(point));
        let chosen = hits.next()?;
        hits.next()
            .is_none()
            .then(|| (depth, chosen.curves.clone()))
    }

    pub(super) fn cutout_outline_for_edge(
        &self,
        session: &Session,
        sketch: EntityId,
        curve: EntityId,
    ) -> Option<Vec<EntityId>> {
        let presentation = self.sketch_evaluation.current(sketch)?;
        if !presentation
            .evaluated
            .is_current(session.document(), session.revision())
        {
            return None;
        }
        let mut candidates = presentation
            .regions
            .regions
            .iter()
            .flat_map(|region| std::iter::once(&region.outer).chain(&region.holes))
            .filter(|boundary| whole_boundary(boundary) && boundary.intent.curves.contains(&curve));
        if let Some(boundary) = candidates.next() {
            if candidates.any(|candidate| candidate.intent != boundary.intent) {
                return None;
            }
            return Some(boundary.intent.curves.iter().copied().collect());
        }
        self.cutout_outline_cache
            .borrow_mut()
            .outlines(presentation, sketch)
            .iter()
            .find_map(|outline| {
                outline
                    .curves
                    .contains(&curve)
                    .then(|| outline.curves.clone())
            })
    }

    pub(super) fn paint_cutout_outline_hover(
        &self,
        session: &Session,
        sketch: EntityId,
        curves: &[EntityId],
        painter: &egui::Painter,
        rect: Rect,
        passive: &[PaneView],
    ) {
        let Some(presentation) = self.sketch_evaluation.current(sketch).filter(|p| {
            p.evaluated
                .is_current(session.document(), session.revision())
        }) else {
            return;
        };
        let frame = presentation.evaluated.frame;
        let stroke = egui::Stroke::new(2., egui::Color32::from_rgb(125, 235, 240));
        let paint = |[a, b]: Segment| {
            let [a, b] = [frame.point(a), frame.point(b)];
            if let Some(segment) = self.camera.segment(a, b, rect) {
                painter.line_segment(segment, stroke);
            }
            for pane in passive {
                pane.segment(a, b, stroke);
            }
        };
        let cache = self.cutout_outline_cache.borrow();
        if let Some(outline) = cache
            .sketches
            .get(&sketch)
            .filter(|_| cache.stamp == Some(presentation.stamp))
            .and_then(|outlines| outlines.iter().find(|outline| outline.curves == curves))
        {
            outline.segments.iter().copied().for_each(paint);
        } else {
            presentation
                .geometry
                .iter()
                .filter(|curve| curves.contains(&curve.id()))
                .flat_map(Geometry::segments)
                .for_each(paint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::constraint_sketch::SplineBasis;

    #[test]
    fn fallback_picks_a_closed_spline_component_and_leaves_a_branch_for_manual_selection() {
        let line = |a, b| Geometry::Line {
            id: EntityId::new(),
            a,
            b,
        };
        let sketch = EntityId::new();
        let mut atoms = vec![
            line([0., 0.], [10., 0.]),
            Geometry::BSpline {
                id: EntityId::new(),
                poles: vec![[10., 0.], [12., 3.], [12., 7.], [10., 10.]],
                basis: SplineBasis::open_uniform(3, 4).unwrap(),
            },
            line([10., 10.], [0., 0.]),
            line([20., 20.], [25., 20.]),
            Geometry::Circle {
                id: EntityId::new(),
                center: [40., 40.],
                radius_mm: 6.,
            },
        ];
        let outlines = closed_components(atoms.iter().collect(), sketch);
        assert_eq!(outlines.len(), 2);
        let (chosen, _) = outlines
            .iter()
            .find(|(_, route)| {
                OutlineDisplay::new(
                    Vec::new(),
                    route.curves.iter().flat_map(Geometry::segments).collect(),
                )
                .is_some_and(|outline| outline.contains([7., 3.]))
            })
            .unwrap();
        assert_eq!(
            chosen.iter().copied().collect::<BTreeSet<_>>(),
            atoms[..3].iter().map(Geometry::id).collect()
        );
        atoms.push(line([0., 0.], [-5., 0.]));
        let outlines = closed_components(atoms.iter().collect(), sketch);
        assert_eq!(outlines.len(), 1);
        assert_eq!(outlines[0].0, vec![atoms[4].id()]);
    }
}

//! A local section of the same upstream and proposed surfaces shown in 3D.
use super::super::{
    diagram::{Diagram, Line},
    gizmo::math::{Point, add, cross, dot, mul, sub},
};
use crate::viewport::{Geometry, Scene};
use multicad_core::{
    document::EntityId,
    references::{AnalyticGeometry, GeometryIntent, Resolution, resolve},
};
use multicad_precision::PortableMath as _;
use std::collections::VecDeque;

const MAX_TRIANGLES: usize = 200_000;
const MAX_SEGMENTS: usize = 2_048;
const PLANE_EPSILON: f64 = 1e-8;
type Point2 = [f64; 2];
type Segment = [Point2; 2];

struct Section {
    origin: Point,
    normal: Point,
    x: Point,
    y: Point,
}

impl Section {
    fn new(origin: Point, tangent: Point) -> Option<Self> {
        let length = dot(tangent, tangent).sqrt();
        if length <= PLANE_EPSILON {
            return None;
        }
        let normal = mul(tangent, 1. / length);
        let helper = if normal[0].abs() < 0.8 {
            [1., 0., 0.]
        } else {
            [0., 1., 0.]
        };
        let x = sub(helper, mul(normal, dot(helper, normal)));
        let x = mul(x, 1. / dot(x, x).sqrt());
        Some(Self {
            origin,
            normal,
            x,
            y: cross(normal, x),
        })
    }

    fn segments(&self, geometry: &Geometry) -> Option<Vec<Segment>> {
        let triangles = geometry.indices().as_chunks::<3>().0;
        if triangles.len() > MAX_TRIANGLES {
            return None;
        }
        let vertices = geometry.vertices();
        let mut segments = Vec::new();
        for &triangle in triangles {
            let points = triangle.map(|index| sub(vertices[index as usize], self.origin));
            let distances = points.map(|point| {
                let d = dot(point, self.normal);
                if d.abs() <= PLANE_EPSILON { 0. } else { d }
            });
            if distances.iter().all(|&d| d == 0.)
                || distances.iter().all(|&d| d > 0.)
                || distances.iter().all(|&d| d < 0.)
            {
                continue;
            }
            let mut intersections = [[0.; 3]; 3];
            let mut count = 0;
            for (i, j) in [(0, 1), (1, 2), (2, 0)] {
                let a = distances[i];
                let b = distances[j];
                let point = if a == 0. {
                    points[i]
                } else if a * b < 0. {
                    add(points[i], mul(sub(points[j], points[i]), a / (a - b)))
                } else {
                    continue;
                };
                intersections[count] = point;
                count += 1;
            }
            if count == 2 {
                let [a, b, _] = intersections;
                let delta = sub(a, b);
                if dot(delta, delta) > PLANE_EPSILON.powi(2) {
                    segments.push([a, b].map(|point| [dot(point, self.x), dot(point, self.y)]));
                    if segments.len() > MAX_SEGMENTS {
                        return None;
                    }
                }
            }
        }
        (!segments.is_empty()).then_some(segments)
    }
}

fn edge_section(scene: &Scene, producer: EntityId, capture: &GeometryIntent) -> Option<Section> {
    let snapshot = scene.geometry_snapshot(producer)?;
    let Resolution::Resolved { key, .. } = resolve(capture, &snapshot, snapshot.revision) else {
        return None;
    };
    let element = snapshot
        .elements
        .iter()
        .find(|element| element.key == key)?;
    match element.geometry {
        Some(AnalyticGeometry::Line { a_mm, b_mm }) => {
            return Section::new(mul(add(a_mm, b_mm), 0.5), sub(b_mm, a_mm));
        }
        Some(AnalyticGeometry::CircularArc {
            frame,
            radius_mm,
            start_rad,
            sweep_rad,
        }) => {
            let (sin, cos) = (start_rad + sweep_rad * 0.5).portable_sin_cos();
            return Section::new(
                add(
                    frame.origin_mm,
                    mul(add(mul(frame.u, cos), mul(frame.v, sin)), radius_mm),
                ),
                add(mul(frame.u, -sin), mul(frame.v, cos)),
            );
        }
        _ => {}
    }
    let points = &scene
        .producer_geometry(producer)?
        .edges()
        .iter()
        .find(|edge| edge.index == key.ordinal)?
        .points_mm;
    if let [a, b] = points.as_slice() {
        return Section::new(mul(add(*a, *b), 0.5), sub(*b, *a));
    }
    let mid = points.len() / 2;
    Section::new(
        *points.get(mid)?,
        sub(*points.get(mid + 1)?, *points.get(mid.checked_sub(1)?)?),
    )
}

fn clip([a, b]: Segment, range: f64) -> Option<Segment> {
    let delta = [b[0] - a[0], b[1] - a[1]];
    let mut lower: f64 = 0.;
    let mut upper: f64 = 1.;
    for (start, delta) in a.into_iter().zip(delta) {
        if delta == 0. {
            if start.abs() > range {
                return None;
            }
            continue;
        }
        let first = (-range - start) / delta;
        let last = (range - start) / delta;
        lower = lower.max(first.min(last));
        upper = upper.min(first.max(last));
    }
    (lower < upper)
        .then(|| [lower, upper].map(|t| std::array::from_fn(|axis| a[axis] + delta[axis] * t)))
}

fn close(a: Point2, b: Point2) -> bool {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) <= 1e-12
}

fn paths(mut segments: Vec<Segment>) -> Vec<VecDeque<Point2>> {
    let mut paths = Vec::new();
    while let Some([a, b]) = segments.pop() {
        let mut path = VecDeque::from([a, b]);
        for front in [true, false] {
            loop {
                let end = if front { path[0] } else { path[path.len() - 1] };
                let Some((index, next)) = segments.iter().enumerate().find_map(|(i, &[a, b])| {
                    if close(a, end) {
                        Some((i, b))
                    } else if close(b, end) {
                        Some((i, a))
                    } else {
                        None
                    }
                }) else {
                    break;
                };
                segments.swap_remove(index);
                let prior = if front { path[1] } else { path[path.len() - 2] };
                if close(prior, next) {
                    continue;
                }
                if front {
                    path.push_front(next);
                } else {
                    path.push_back(next);
                }
            }
        }
        paths.push(path);
    }
    paths
}

fn distance_squared(point: Point2, [a, b]: Segment) -> f64 {
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let t = (((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
    (point[0] - a[0] - dx * t).powi(2) + (point[1] - a[1] - dy * t).powi(2)
}

fn window(original: &[Segment], proposed: &[Segment]) -> f64 {
    let [min, max] = original.iter().flatten().fold(
        [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
        |[mut min, mut max], point| {
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
            [min, max]
        },
    );
    let body_scale = (max[0] - min[0]).min(max[1] - min[1]) * 0.34;
    // Find the component of the changed boundary nearest the selected edge.
    // Its whole span matters for an asymmetric bevel, even when only one
    // of its ends remains close to the original corner.
    let changed = proposed
        .iter()
        .copied()
        .filter(|&[a, b]| {
            let mid = std::array::from_fn(|axis| (a[axis] + b[axis]) * 0.5);
            original
                .iter()
                .all(|&segment| distance_squared(mid, segment) > 1e-12)
        })
        .collect();
    let nearest = paths(changed)
        .into_iter()
        .map(|path| {
            let closest = path
                .iter()
                .zip(path.iter().skip(1))
                .map(|(&a, &b)| distance_squared([0.; 2], [a, b]))
                .fold(f64::INFINITY, f64::min);
            let extent = path
                .iter()
                .map(|&[x, y]| x.abs().max(y.abs()))
                .fold(0., f64::max);
            (closest, extent)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(0., |(_, extent)| extent);
    body_scale.min(10.).max(nearest * 1.15).max(0.001)
}

pub(super) fn diagram(
    scene: &Scene,
    producer: EntityId,
    feature: EntityId,
    edge: &GeometryIntent,
) -> Option<Diagram> {
    let section = edge_section(scene, producer, edge)?;
    let original = section.segments(scene.producer_geometry(producer)?)?;
    let proposed = section.segments(scene.producer_geometry(feature)?)?;
    let range = window(&original, &proposed);
    let mut diagram = Diagram::new();
    for (segments, line) in [(original, Line::Hidden), (proposed, Line::Outline)] {
        let before = diagram.marks.len();
        let clipped = segments
            .into_iter()
            .filter_map(|segment| clip(segment, range))
            .collect();
        for path in paths(clipped) {
            let points: Vec<_> = path
                .into_iter()
                .map(|point| point.map(|x| x as f32))
                .collect();
            diagram = diagram.path(&points, false, line);
        }
        if diagram.marks.len() == before {
            return None;
        }
    }
    Some(diagram)
}

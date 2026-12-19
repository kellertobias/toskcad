//! Panel edge acquisition uses the current analytic B-rep. A translation
//! candidate is accepted only when the active directions can put two finite
//! straight edges on the same line with a nonzero common span.
use super::{
    super::gizmo::math::{Point, add, cross, dot, mul, sub},
    points::SNAP_PIXELS,
};
use crate::{camera::Camera, egui, viewport::Scene};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    model::{self, RigidPose},
    references::AnalyticGeometry,
};
use std::collections::BTreeSet;

type Segment = [Point; 2];

// Match the native model's default linear tolerance without linking the
// kernel into the UI. The native acquisition test checks this agreement.
const MODEL_LINEAR_TOLERANCE_MM: f64 = 1e-7;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::modeling) struct EdgeSnap {
    /// Total world displacement from the staged beginning of the drag.
    pub delta: Point,
    pub moving: Segment,
    pub target: Segment,
}

/// Canonical edges are collected once for a drag, before any preview moves.
pub(in crate::modeling) struct EdgeSnapTargets {
    moving: Vec<Segment>,
    stationary: Vec<PanelEdges>,
}

struct PanelEdges {
    bounds: [Point; 2],
    edges: Vec<Segment>,
}
impl PanelEdges {
    fn new(edges: Vec<Segment>) -> Option<Self> {
        let first = *edges.first()?;
        let bounds = edges.iter().fold(bounds(first), |[lo, hi], edge| {
            let [a, b] = bounds(*edge);
            [
                std::array::from_fn(|i| lo[i].min(a[i])),
                std::array::from_fn(|i| hi[i].max(b[i])),
            ]
        });
        Some(Self { bounds, edges })
    }
}

fn bounds([a, b]: Segment) -> [Point; 2] {
    [
        std::array::from_fn(|i| a[i].min(b[i])),
        std::array::from_fn(|i| a[i].max(b[i])),
    ]
}

fn within(a: [Point; 2], b: [Point; 2], radius: f64) -> bool {
    (0..3).all(|i| a[0][i] - radius <= b[1][i] && b[0][i] - radius <= a[1][i])
}

fn panel_part(document: &Document, display: EntityId) -> Option<EntityId> {
    let part = match document.get(display)?.data {
        EntityData::Part { .. } => display,
        EntityData::Instance { component, .. } => component,
        _ => return None,
    };
    model::panel_feature(document, part).map(|_| part)
}

fn analytic_edges(
    scene: &Scene,
    producer: EntityId,
    world_point: impl Fn(Point) -> Point,
) -> Vec<Segment> {
    let Some(snapshot) = scene.geometry_snapshot(producer) else {
        return Vec::new();
    };
    snapshot
        .elements
        .iter()
        .filter_map(|element| match element.geometry? {
            AnalyticGeometry::Line { a_mm, b_mm } => Some([world_point(a_mm), world_point(b_mm)]),
            _ => None,
        })
        .collect()
}

impl EdgeSnapTargets {
    pub(in crate::modeling) fn new(
        document: &Document,
        scene: &Scene,
        selected: &BTreeSet<EntityId>,
    ) -> Option<Self> {
        if !scene.is_full_model() || scene.stamp().document != document.id() {
            return None;
        }
        let mut moving = Vec::new();
        let mut stationary = Vec::new();
        for instance in scene.instances() {
            let Some(part) = panel_part(document, instance.id) else {
                continue;
            };
            if selected.contains(&instance.id) {
                moving.extend(analytic_edges(scene, instance.geometry, |p| {
                    instance.transform.point(p)
                }));
            } else if !selected.contains(&part)
                && let Some(target) =
                    PanelEdges::new(analytic_edges(scene, instance.geometry, |p| {
                        instance.transform.point(p)
                    }))
            {
                stationary.push(target);
            }
        }
        // Separately placed assemblies carry the actual member pose in the
        // native receipt. Their merged display mesh is not a panel producer.
        if let Some(receipt) = scene.assembly_evaluation() {
            let visible = scene
                .instances()
                .iter()
                .map(|instance| instance.id)
                .collect::<BTreeSet<_>>();
            let hidden = &document.hierarchy().hidden;
            for leaf in &receipt.leaves {
                if !leaf.path.members.is_empty()
                    && visible.contains(&leaf.path.root)
                    && model::panel_feature(document, leaf.component).is_some()
                    && !selected.contains(&leaf.path.root)
                    && !selected.contains(&leaf.component)
                    && !hidden.contains(&leaf.component)
                    && leaf
                        .path
                        .members
                        .iter()
                        .all(|member| !selected.contains(member) && !hidden.contains(member))
                    && let Some(target) =
                        PanelEdges::new(analytic_edges(scene, leaf.producer, |p| {
                            leaf.pose.point(p)
                        }))
                {
                    stationary.push(target);
                }
            }
        }
        (!moving.is_empty() && !stationary.is_empty()).then_some(Self { moving, stationary })
    }

    pub(in crate::modeling) fn acquire(
        &self,
        source: RigidPose,
        delta: Point,
        axes: &[Point],
        camera: Camera,
        rect: egui::Rect,
    ) -> Option<EdgeSnap> {
        let motion = Motion::new(axes)?;
        let tolerance_sq = MODEL_LINEAR_TOLERANCE_MM.powi(2);
        let mut best: Option<(f64, EdgeSnap)> = None;
        for edge in &self.moving {
            let raw = edge.map(|p| add(source.point(p), delta));
            let Some(direction) = unit(sub(raw[1], raw[0])) else {
                continue;
            };
            let across_edge = cross(delta, direction);
            let across_edge_sq = dot(across_edge, across_edge);
            let Some(radius) = capture_radius(camera, rect, raw) else {
                continue;
            };
            let raw_bounds = bounds(raw);
            for panel in self
                .stationary
                .iter()
                .filter(|panel| within(raw_bounds, panel.bounds, radius))
            {
                for &target in panel
                    .edges
                    .iter()
                    .filter(|edge| within(raw_bounds, bounds(**edge), radius))
                {
                    let Some(alignment) = align(raw, target, motion, MODEL_LINEAR_TOLERANCE_MM)
                    else {
                        continue;
                    };
                    let correction_sq = dot(alignment.correction, alignment.correction);
                    // A slide along an already aligned line cannot acquire
                    // that line and mask a nearby transverse snap.
                    let score = correction_sq / radius.powi(2);
                    if score <= 1.
                        && (correction_sq > tolerance_sq || across_edge_sq > tolerance_sq)
                        && best.is_none_or(|(distance, _)| score < distance)
                        && visible_snap(camera, rect, alignment.witness, alignment.correction)
                    {
                        best = Some((
                            score,
                            EdgeSnap {
                                delta: add(delta, alignment.correction),
                                moving: raw.map(|p| add(p, alignment.correction)),
                                target,
                            },
                        ));
                    }
                }
            }
        }
        best.map(|(_, snap)| snap)
    }
}

fn unit(vector: Point) -> Option<Point> {
    let length = dot(vector, vector).sqrt();
    (length.is_finite() && length > f64::EPSILON).then(|| mul(vector, 1. / length))
}

fn perpendicular(vector: Point, axis: Point) -> Point {
    sub(vector, mul(axis, dot(vector, axis)))
}

#[derive(Clone, Copy)]
enum Motion {
    Axis(Point),
    Plane { normal: Point },
}
impl Motion {
    fn new(axes: &[Point]) -> Option<Self> {
        match *axes {
            [axis] => Some(Self::Axis(unit(axis)?)),
            [a, b] => Some(Self::Plane {
                normal: unit(cross(a, b))?,
            }),
            _ => None,
        }
    }

    /// Put the perpendicular line separation into the allowed subspace. A
    /// component along the edge itself does not change which line it is on.
    fn correction(self, demand: Point, edge: Point) -> Option<Point> {
        const PARALLEL: f64 = 1e-10;
        match self {
            Self::Axis(axis) => {
                let transverse = perpendicular(axis, edge);
                let strength = dot(transverse, transverse);
                (strength > PARALLEL.powi(2)).then(|| mul(axis, dot(demand, transverse) / strength))
            }
            Self::Plane { normal } => {
                let angle = dot(edge, normal);
                let movement = if angle.abs() > PARALLEL {
                    sub(demand, mul(edge, dot(demand, normal) / angle))
                } else {
                    demand
                };
                Some(perpendicular(movement, normal))
            }
        }
    }
}

struct Alignment {
    correction: Point,
    /// Midpoint of the common span after the correction.
    witness: Point,
}

fn align(raw: Segment, target: Segment, motion: Motion, tolerance: f64) -> Option<Alignment> {
    let forward = sub(raw[1], raw[0]);
    let direction = unit(forward)?;
    let target_direction = unit(sub(target[1], target[0]))?;
    let angular = cross(direction, target_direction);
    if dot(angular, angular) > 1e-16 {
        return None;
    }
    let correction =
        motion.correction(perpendicular(sub(target[0], raw[0]), direction), direction)?;
    let placed = add(raw[0], correction);
    let [a, b] = target.map(|p| sub(p, placed));
    for vector in [a, b] {
        let residual = cross(vector, direction);
        let distance_sq = dot(residual, residual);
        if !distance_sq.is_finite() || distance_sq > tolerance.powi(2) {
            return None;
        }
    }
    let range = [dot(a, direction), dot(b, direction)];
    let low = range[0].min(range[1]).max(0.);
    let high = range[0].max(range[1]).min(dot(forward, direction));
    (high - low > tolerance).then(|| Alignment {
        correction,
        witness: add(placed, mul(direction, low + (high - low) * 0.5)),
    })
}

fn capture_radius(camera: Camera, rect: egui::Rect, edge: Segment) -> Option<f64> {
    let scale = f64::from(camera.scale);
    // Convert a screen distance at the edge's depth. The additional world
    // cap from this radius prevents a large shift toward the camera from
    // qualifying simply because that shift projects to a small movement.
    let depth_factor = if camera.perspective {
        let farther = edge.map(|p| camera.project(p.map(|v| v as f32), rect)[2]);
        f64::from(farther[0].max(farther[1])) * scale / (2. * f64::from(rect.height().max(1.)))
    } else {
        1.
    };
    let radius = f64::from(SNAP_PIXELS) * depth_factor / scale;
    (radius.is_finite() && radius > 0.).then_some(radius)
}

fn visible_snap(camera: Camera, rect: egui::Rect, witness: Point, correction: Point) -> bool {
    let screen = |point: Point| {
        let [x, y, depth] = camera.project(point.map(|v| v as f32), rect);
        let screen = egui::pos2(x, y);
        (screen.is_finite() && (!camera.perspective || depth > 0.1)).then_some(screen)
    };
    let Some(snapped) = screen(witness) else {
        return false;
    };
    rect.contains(snapped)
        && screen(sub(witness, correction)).is_some_and(|raw| raw.distance(snapped) <= SNAP_PIXELS)
}

/// Nominal path ends under a rigid translation. Unlike a free point drag,
/// a constrained handle cannot absorb any error outside the active axes.
pub(in crate::modeling) struct MemberTargets {
    pub moving: Vec<Point>,
    pub stationary: Vec<Point>,
}
impl MemberTargets {
    pub fn acquire(
        &self,
        source: RigidPose,
        delta: Point,
        axes: &[Point],
        camera: Camera,
        rect: egui::Rect,
    ) -> Option<(Point, Point)> {
        let mut best = None;
        let mut score = f64::INFINITY;
        for &origin in &self.moving {
            let from = source.point(origin);
            let raw = add(from, delta);
            let Some(radius) = capture_radius(camera, rect, [raw; 2]) else {
                continue;
            };
            for &target in &self.stationary {
                let correction = sub(target, raw);
                let error = dot(correction, correction) / radius.powi(2);
                if error > 1. || error >= score {
                    continue;
                }
                let residual = axes
                    .iter()
                    .fold(correction, |r, &axis| perpendicular(r, axis));
                if dot(residual, residual) <= MODEL_LINEAR_TOLERANCE_MM.powi(2)
                    && visible_snap(camera, rect, target, correction)
                {
                    score = error;
                    best = Some((sub(target, from), target));
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOLERANCE: f64 = MODEL_LINEAR_TOLERANCE_MM;
    const X: Point = [1., 0., 0.];
    const Y: Point = [0., 1., 0.];

    fn close(actual: Point, expected: Point) {
        assert!(
            sub(actual, expected)
                .into_iter()
                .all(|v| v.abs() < TOLERANCE),
            "{actual:?} != {expected:?}"
        );
    }

    #[test]
    fn one_axis_aligns_overlapping_edges_and_refuses_a_locked_separation() {
        assert_eq!(
            TOLERANCE,
            multicad_kernel::GeometryPolicy::default().linear_tolerance_mm,
        );
        let source = [[8.95, 0., 5.], [8.95, 20., 5.]];
        let target = [[10., 25., 5.], [10., 12., 5.]];
        let motion = Motion::new(&[X]).unwrap();
        let result = align(source, target, motion, TOLERANCE).unwrap();
        close(result.correction, [1.05, 0., 0.]);
        close(result.witness, [10., 16., 5.]);
        let forbidden = target.map(|p| add(p, [0., 0., 0.002]));
        assert!(align(source, forbidden, motion, TOLERANCE).is_none());
        let disjoint = target.map(|p| add(p, [0., 8., 0.]));
        assert!(align(source, disjoint, motion, TOLERANCE).is_none());
        let crossing = [[10., 20., 5.], [10., 0., 5.1]];
        assert!(align(source, crossing, motion, TOLERANCE).is_none());
        let collinear = [[8.95, 8., 5.], [8.95, 26., 5.]];
        assert!(align(source, collinear, Motion::new(&[Y]).unwrap(), TOLERANCE).is_none());
        close(
            align(source, collinear, motion, TOLERANCE)
                .unwrap()
                .correction,
            [0.; 3],
        );
    }

    #[test]
    fn planar_alignment_preserves_locked_normal_for_rotated_and_rank_one_cases() {
        let a = [0.6, 0.8, 0.];
        let b = [0., 0., 1.];
        let normal = cross(a, b);
        let motion = Motion::new(&[a, b]).unwrap();
        let p = [4., 7., -3.];
        let offset = add(mul(a, 2.45), mul(b, -4.25));
        let target = [p, add(p, mul(normal, 18.))];
        let raw = target.map(|p| sub(p, offset));
        let result = align(raw, target, motion, TOLERANCE).unwrap();
        close(result.correction, offset);
        assert!(dot(result.correction, normal).abs() < TOLERANCE);

        let target = [p, add(p, mul(a, 18.))];
        let raw = target.map(|p| sub(p, offset));
        let result = align(raw, target, motion, TOLERANCE).unwrap();
        close(result.correction, mul(b, -4.25));
        assert!(align(raw.map(|p| add(p, normal)), target, motion, TOLERANCE).is_none());
        assert!(Motion::new(&[X, Y, normal]).is_none());
    }

    #[test]
    fn acquisition_reads_real_panel_edges_and_excludes_hidden_placements() {
        use crate::modeling::native_fixture;
        use multicad_core::{
            commands::{Actor, Channel, Session},
            document::Entity,
            materials::{Grain, LibraryDefinition, Stock, StockKind, prepare_library},
        };
        let mut session = Session::new(Document::new("Native panel edge snap").unwrap()).unwrap();
        let actor = || Actor::local(Channel::Ui);
        let material = Entity::new(
            "Solid wood",
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [210, 180, 140, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: material.id,
            paneling: None,
            specification: StockKind::Panel {
                thickness_mm: 12.,
                length_mm: 600.,
                width_mm: 600.,
                grain: Grain::AlongLength,
            },
        })
        .entity(EntityId::new(), "Wood 12")
        .unwrap();
        let stock_id = stock.id;
        session
            .commit(prepare_library(&session, 0, actor(), &[material, stock]).unwrap())
            .unwrap();
        let mut panel = |name, x| {
            let request = model::PanelRequest::new(
                name,
                model::PanelDefinition {
                    output: model::BodyOutput {
                        body: EntityId::new(),
                    },
                    source: model::PanelSource::Rectangle {
                        stock: stock_id,
                        plane: model::PanelPlane::Xy,
                        origin: [x, 0., 0.].map(model::length),
                        length: model::length(40.),
                        width: model::length(32.),
                    },
                    grain: model::GrainAxis::U,
                    edges: Default::default(),
                    oversize: None,
                },
            );
            let prepared =
                model::prepare_panel(&session, session.revision(), actor(), &request).unwrap();
            session.commit(prepared.prepared).unwrap();
            request.body
        };
        let moving = panel("Moving", 0.);
        let target = panel("Target", 63.25);
        let document = session.document();
        let model = multicad_model::Compiler::default()
            .compile(document, session.revision())
            .unwrap();
        let scene = native_fixture::scene(document, model.snapshot(), 1).unwrap();
        let selected = BTreeSet::from([moving]);
        let edges = EdgeSnapTargets::new(document, &scene, &selected).unwrap();
        let camera = Camera {
            target: [62., 15., 0.],
            scale: 4.,
            perspective: false,
            ..Default::default()
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 650.));
        let snap = edges
            .acquire(Default::default(), [22., 0., 0.], &[X], camera, rect)
            .unwrap();
        close(snap.delta, [23.25, 0., 0.]);
        assert_eq!(snap.moving.map(|p| p[0]), [63.25; 2]);
        assert_eq!(snap.target.map(|p| p[0]), [63.25; 2]);
        for axes in [&[X][..], &[X, Y][..]] {
            let overshot = edges
                .acquire(Default::default(), [24., 0., 0.], axes, camera, rect)
                .unwrap();
            close(overshot.delta, [23.25, 0., 0.]);
            assert_eq!(overshot.moving.map(|p| p[0]), [63.25; 2]);
        }
        assert!(
            edges
                .acquire(Default::default(), [16., 0., 0.], &[X], camera, rect)
                .is_none()
        );
        let hidden = scene.visible_subset(&BTreeSet::from([moving])).unwrap();
        assert!(
            hidden
                .reference_instances()
                .iter()
                .any(|entry| entry.id == target)
        );
        assert!(EdgeSnapTargets::new(document, &hidden, &selected).is_none());
    }
}

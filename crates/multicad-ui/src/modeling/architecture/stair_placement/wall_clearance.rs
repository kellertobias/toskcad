use super::{Document, EntityData, EntityId, EvaluatedParameters, model};
use crate::viewport::{Scene, SceneStamp};
use multicad_precision::PortableMath as _;
use std::collections::BTreeMap;

type Point = [f64; 2];
pub(super) type Footprint = [Point; 4];

const CONTACT_TOLERANCE_MM: f64 = 1e-6;
const OVERLAP_TOLERANCE_MM2: f64 = 1e-4;
const SQUARE_TOLERANCE: f64 = 1e-9;

pub(super) struct CornerSnap {
    pub(super) point: Point,
    pub(super) faces: [[Point; 2]; 2],
    pub(super) direction_deg: f64,
    pub(super) offset: Point,
}

pub(in crate::modeling::architecture) struct WallClearance {
    pub(super) revision: u64,
    pub(super) level: EntityId,
    pub(super) scene: Option<SceneStamp>,
    walls: Vec<WallOutline>,
    faces: Vec<Face>,
}

struct WallOutline {
    outer: Vec<Point>,
    holes: Vec<Vec<Point>>,
}

struct WallSource {
    head: EntityId,
    pose: model::RigidPose,
    plan: model::WallPlan,
    heights: [f64; 2],
}

struct Face {
    start: Point,
    tangent: Point,
    normal: Point,
    length: f64,
}

impl WallClearance {
    pub(super) fn new(
        document: &Document,
        parameters: &EvaluatedParameters,
        revision: u64,
        level: EntityId,
        elevation: f64,
        scene: Option<&Scene>,
    ) -> Self {
        let hierarchy = multicad_core::hierarchy::Index::new(document).ok();
        let visible = |id| {
            hierarchy.as_ref().is_none_or(|index| {
                crate::viewport::source_visible(document, index, id).unwrap_or(false)
            })
        };
        let sources: BTreeMap<_, _> = model::walls(document)
            .filter(|wall| {
                matches!(
                    wall.data,
                    EntityData::Feature {
                        suppressed: false,
                        ..
                    }
                )
            })
            .filter_map(|entity| {
                let wall = model::read_wall(document, entity.id).ok()?;
                let body = wall.output.body;
                let (head, pose) = wall_part_pose(document, parameters, body, entity.id)?;
                let wall = model::resolve_wall(document, parameters, &wall).ok()?;
                let source = WallSource {
                    head,
                    pose,
                    plan: wall.physical_plan().ok()?,
                    heights: [wall.base_z_mm, wall.base_z_mm + wall.height_mm],
                };
                Some((body, source))
            })
            .collect();
        let walls: Vec<_> = if let Some(info) = scene.and_then(Scene::assembly_evaluation) {
            info.leaves
                .iter()
                .filter_map(|leaf| {
                    let source = sources.get(&leaf.component)?;
                    if source.head != leaf.producer {
                        return None;
                    }
                    let placed = source.pose.then(leaf.pose).ok()?;
                    let outline =
                        WallOutline::at_level(&source.plan, source.heights, placed, elevation)?;
                    Some((
                        outline,
                        visible(leaf.component)
                            && visible(leaf.path.root)
                            && leaf.path.members.iter().copied().all(visible),
                    ))
                })
                .collect()
        } else {
            sources
                .iter()
                .filter(|(body, _)| {
                    scene
                        .and_then(Scene::model_evaluation)
                        .is_none_or(|info| !info.consumed_bodies.contains(body))
                })
                .filter_map(|(&body, source)| {
                    WallOutline::at_level(&source.plan, source.heights, source.pose, elevation)
                        .map(|outline| (outline, visible(body)))
                })
                .collect()
        };
        let faces = walls
            .iter()
            .filter(|(_, visible)| *visible)
            .flat_map(|(wall, _)| {
                ring_faces(&wall.outer, false)
                    .chain(wall.holes.iter().flat_map(|hole| ring_faces(hole, true)))
            })
            .collect();
        Self {
            revision,
            level,
            scene: scene.map(Scene::stamp),
            walls: walls.into_iter().map(|(plan, _)| plan).collect(),
            faces,
        }
    }

    pub(super) fn intersects(&self, footprints: &[Footprint], offset: Point) -> bool {
        footprints.iter().any(|rect| {
            let rect = rect.map(|p| [p[0] + offset[0], p[1] + offset[1]]);
            self.walls.iter().any(|wall| overlaps_wall(&rect, wall))
        })
    }

    pub(super) fn corner_snap(
        &self,
        footprints: &[Footprint],
        start: Point,
        direction_deg: f64,
        turn: model::Turn,
        radius: f64,
    ) -> Option<CornerSnap> {
        let reach = footprints
            .iter()
            .flatten()
            .map(|&point| distance(point, start))
            .fold(0., f64::max)
            + radius;
        let nearby: Vec<_> = self
            .faces
            .iter()
            .filter(|face| distance(start, face.closest_point(start)) <= reach)
            .collect();
        let mut best = None;
        for (index, &a) in nearby.iter().enumerate() {
            for &b in &nearby[index + 1..] {
                let Some(point) = a.square_intersection(b) else {
                    continue;
                };
                if distance(point, start) > reach {
                    continue;
                }
                let turn_left = turn == model::Turn::Left;
                let towards_b = b.normal.map(|value| -value);
                let direction = if (cross(towards_b, a.normal) > 0.) == turn_left {
                    towards_b
                } else {
                    a.normal.map(|value| -value)
                };
                let degrees = direction[1].portable_atan2(direction[0]).to_degrees();
                let radians = (degrees - direction_deg).to_radians();
                let (sine, cosine) = radians.portable_sin_cos();
                let rotated: Vec<_> = footprints
                    .iter()
                    .map(|footprint| {
                        footprint.map(|point| {
                            let [x, y] = sub(point, start);
                            add(start, [cosine * x - sine * y, sine * x + cosine * y])
                        })
                    })
                    .collect();
                // Solve the two support-line equations together so that moving
                // onto one face preserves contact with the other.
                let gap_a = -a.minimum_clearance(&rotated);
                let gap_b = -b.minimum_clearance(&rotated);
                let determinant = cross(a.normal, b.normal);
                let offset = [
                    (gap_a * b.normal[1] - gap_b * a.normal[1]) / determinant,
                    (a.normal[0] * gap_b - b.normal[0] * gap_a) / determinant,
                ];
                let correction = distance(offset, [0., 0.]);
                let rotation = ((degrees - direction_deg + 180.).rem_euclid(360.) - 180.).abs();
                let score = (correction, rotation);
                if correction > radius
                    || best
                        .as_ref()
                        .is_some_and(|(previous, _)| score >= *previous)
                    || !rotated
                        .iter()
                        .flatten()
                        .any(|&corner| distance(add(corner, offset), point) <= CONTACT_TOLERANCE_MM)
                    || !a.touches(&rotated, offset)
                    || !b.touches(&rotated, offset)
                    || self.intersects(&rotated, offset)
                {
                    continue;
                }
                best = Some((
                    score,
                    CornerSnap {
                        point,
                        faces: [a.ends(), b.ends()],
                        direction_deg: degrees,
                        offset,
                    },
                ));
            }
        }
        best.map(|(_, snap)| snap)
    }

    /// Translate the whole stair to a nearby finite face. When the draft
    /// penetrates a wall, try a wider correction before refusing the click.
    pub(super) fn start_offset(
        &self,
        footprints: &[Footprint],
        start: Point,
        radius: f64,
        stair_width: f64,
    ) -> Option<Point> {
        let blocked = self.intersects(footprints, [0., 0.]);
        let limit = if blocked {
            radius + stair_width
        } else {
            radius
        };
        let mut candidates: Vec<_> = self
            .faces
            .iter()
            .filter_map(|face| face.offset(footprints, start, radius, limit))
            .collect();
        candidates.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        candidates
            .into_iter()
            .map(|(_, offset)| offset)
            .find(|offset| !self.intersects(footprints, *offset))
            .or_else(|| (!blocked).then_some([0., 0.]))
    }
}

fn wall_part_pose(
    document: &Document,
    parameters: &EvaluatedParameters,
    body: EntityId,
    wall: EntityId,
) -> Option<(EntityId, model::RigidPose)> {
    let EntityData::Part { features, .. } = &document.get(body)?.data else {
        return None;
    };
    let head = features.iter().rev().copied().find(|id| {
        matches!(
            &document.get(*id).map(|e| &e.data),
            Some(EntityData::Feature {
                suppressed: false,
                ..
            })
        )
    })?;
    let mut producer = head;
    let mut pose = model::RigidPose::default();
    for _ in features {
        if producer == wall {
            return Some((head, pose));
        }
        let transform = model::read_transform(document, producer).ok()?;
        pose = transform
            .parameters
            .resolve(parameters)
            .ok()?
            .then(pose)
            .ok()?;
        producer = transform.input.producer;
    }
    None
}

impl WallOutline {
    fn at_level(
        plan: &model::WallPlan,
        heights: [f64; 2],
        pose: model::RigidPose,
        elevation: f64,
    ) -> Option<Self> {
        // A rigid rotation about a horizontal axis can tilt the wall out of
        // the plan. Its source footprint is no longer a valid wall section.
        let vertical = pose.vector([0., 0., 1.]);
        if vertical[0].abs().max(vertical[1].abs()) > 1e-9 {
            return None;
        }
        let [a, b] = heights.map(|z| pose.point([0., 0., z])[2]);
        if elevation < a.min(b) || elevation >= a.max(b) {
            return None;
        }
        let ring = |wall: &model::Loop| {
            wall.points
                .iter()
                .map(|&[x, y]| {
                    let [x, y, _] = pose.point([x, y, heights[0]]);
                    [x, y]
                })
                .collect()
        };
        Some(Self {
            outer: ring(&plan.outer),
            holes: plan.holes.iter().map(ring).collect(),
        })
    }
}

impl Face {
    fn closest_point(&self, point: Point) -> Point {
        let along = dot(sub(point, self.start), self.tangent).clamp(0., self.length);
        add(self.start, self.tangent.map(|value| value * along))
    }

    fn ends(&self) -> [Point; 2] {
        [
            self.start,
            add(self.start, self.tangent.map(|value| value * self.length)),
        ]
    }

    fn square_intersection(&self, other: &Self) -> Option<Point> {
        if dot(self.tangent, other.tangent).abs() > SQUARE_TOLERANCE {
            return None;
        }
        let along =
            cross(sub(other.start, self.start), other.tangent) / cross(self.tangent, other.tangent);
        let point = add(self.start, self.tangent.map(|value| value * along));
        (distance(point, self.closest_point(point)) <= CONTACT_TOLERANCE_MM
            && distance(point, other.closest_point(point)) <= CONTACT_TOLERANCE_MM)
            .then_some(point)
    }

    fn minimum_clearance(&self, footprints: &[Footprint]) -> f64 {
        footprints
            .iter()
            .flatten()
            .map(|&point| dot(sub(point, self.start), self.normal))
            .fold(f64::INFINITY, f64::min)
    }

    fn touches(&self, footprints: &[Footprint], offset: Point) -> bool {
        footprints.iter().any(|footprint| {
            let (lo, hi) = footprint
                .iter()
                .map(|&point| sub(add(point, offset), self.start))
                .filter(|&point| dot(point, self.normal).abs() <= CONTACT_TOLERANCE_MM)
                .map(|point| dot(point, self.tangent))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), pos| {
                    (lo.min(pos), hi.max(pos))
                });
            hi.min(self.length) - lo.max(0.) > CONTACT_TOLERANCE_MM
        })
    }

    fn offset(
        &self,
        footprints: &[Footprint],
        start: Point,
        radius: f64,
        limit: f64,
    ) -> Option<(f64, Point)> {
        let across = |point| dot(sub(point, self.start), self.normal);
        let along = |point| dot(sub(point, self.start), self.tangent);
        // Avoid pulling the first riser through the wall to its far side.
        if across(start) < -radius {
            return None;
        }
        let low = self.minimum_clearance(footprints);
        if low.abs() > limit {
            return None;
        }
        let touches = footprints.iter().any(|rect| {
            let (start, end) = rect
                .iter()
                .copied()
                .filter(|p| across(*p) - low <= CONTACT_TOLERANCE_MM)
                .map(along)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), value| {
                    (lo.min(value), hi.max(value))
                });
            start <= self.length + CONTACT_TOLERANCE_MM && end >= -CONTACT_TOLERANCE_MM
        });
        touches.then(|| (low.abs(), self.normal.map(|value| -value * low)))
    }
}

fn ring_faces(ring: &[Point], hole: bool) -> impl Iterator<Item = Face> + '_ {
    // Outer loops and holes can independently be clockwise or anticlockwise.
    let outward = if (signed_area(ring) > 0.) ^ hole {
        1.
    } else {
        -1.
    };
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
        .filter_map(move |(start, end)| {
            let edge = sub(end, start);
            let length = edge[0].portable_hypot(edge[1]);
            if length <= CONTACT_TOLERANCE_MM {
                return None;
            }
            let tangent = edge.map(|v| v / length);
            Some(Face {
                start,
                tangent,
                normal: [tangent[1] * outward, -tangent[0] * outward],
                length,
            })
        })
}

fn overlaps_wall(rect: &Footprint, wall: &WallOutline) -> bool {
    let [origin, right, _, left] = *rect;
    let x = sub(right, origin);
    let y = sub(left, origin);
    let width = x[0].portable_hypot(x[1]);
    let height = y[0].portable_hypot(y[1]);
    let project = |point| {
        let delta = sub(point, origin);
        [dot(delta, x) / width, dot(delta, y) / height]
    };
    let clipped_area = |ring: &[Point]| {
        let mut points = ring.iter().copied().map(project).collect();
        for (axis, limit, sign) in [(0, 0., 1.), (0, width, -1.), (1, 0., 1.), (1, height, -1.)] {
            points = clip(points, |p| (p[axis] - limit) * sign);
        }
        signed_area(&points).abs()
    };
    let outer_area = clipped_area(&wall.outer);
    outer_area > OVERLAP_TOLERANCE_MM2
        && outer_area
            - wall
                .holes
                .iter()
                .map(|ring| clipped_area(ring))
                .sum::<f64>()
            > OVERLAP_TOLERANCE_MM2
}

fn clip(points: Vec<Point>, distance: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut clipped = Vec::new();
    let Some(mut previous) = points.last().copied() else {
        return clipped;
    };
    let mut previous_distance = distance(previous);
    for point in points {
        let current_distance = distance(point);
        if (current_distance >= 0.) != (previous_distance >= 0.) {
            let t = previous_distance / (previous_distance - current_distance);
            clipped.push(std::array::from_fn(|axis| {
                previous[axis] + t * (point[axis] - previous[axis])
            }));
        }
        if current_distance >= 0. {
            clipped.push(point);
        }
        previous = point;
        previous_distance = current_distance;
    }
    clipped
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn distance(a: Point, b: Point) -> f64 {
    let [x, y] = sub(a, b);
    x.portable_hypot(y)
}

fn signed_area(points: &[Point]) -> f64 {
    let Some(origin) = points.first().copied() else {
        return 0.;
    };
    points
        .windows(2)
        .map(|pair| {
            let [a, b] = [sub(pair[0], origin), sub(pair[1], origin)];
            a[0] * b[1] - a[1] * b[0]
        })
        .sum::<f64>()
        * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_room_interior_is_clear_and_snaps_flush_to_its_inner_face() {
        let rectangle = |x0, y0, x1, y1| [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let wall = WallOutline {
            outer: rectangle(0., 0., 4000., 3500.).into(),
            holes: vec![rectangle(100., 100., 3900., 3400.).into()],
        };
        let faces = ring_faces(&wall.outer, false)
            .chain(ring_faces(&wall.holes[0], true))
            .collect();
        let walls = WallClearance {
            revision: 0,
            level: EntityId::nil(),
            scene: None,
            walls: vec![wall],
            faces,
        };
        let penetrating = rectangle(90., 600., 1090., 2600.);
        assert!(walls.intersects(&[penetrating], [0., 0.]));
        assert_eq!(
            walls.start_offset(&[penetrating], [90., 1100.], 60., 1000.),
            Some([10., 0.])
        );
        assert!(!walls.intersects(&[penetrating], [10., 0.]));
        assert!(walls.intersects(&[penetrating], [9., 0.]));

        let clear = rectangle(150., 600., 1150., 2600.);
        assert_eq!(
            walls.start_offset(&[clear], [150., 1100.], 60., 1000.),
            Some([-50., 0.])
        );
        assert!(!walls.intersects(&[clear], [-50., 0.]));
    }
}

//! Associative floor slabs derived from leveled wall boundaries.
use super::{BodyOutput, SlabDefinition, SlabKind, resolve_wall, slabs, walls};
use crate::{
    commands::CommandError,
    document::{Document, DocumentError, Entity, EntityData, EntityId, Mutation},
    hierarchy::Index,
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};

type Point = [f64; 2];
type Junction = [i64; 2];

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Boundary {
    level: EntityId,
    walls: Vec<EntityId>,
}

#[derive(Clone, Copy)]
struct WallEdge {
    wall: EntityId,
    enabled: bool,
    ends: [Point; 2],
    direction: Point,
    normal: Point,
    left: f64,
    right: f64,
}

fn subtract(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn at(base: Point, direction: Point, distance: f64) -> Point {
    [
        base[0] + distance * direction[0],
        base[1] + distance * direction[1],
    ]
}

fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn area(points: &[Point]) -> f64 {
    let origin = points[0];
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &b)| cross(subtract(a, origin), subtract(b, origin)))
        .sum::<f64>()
        / 2.
}

fn junction(point: Point) -> Junction {
    point.map(|length| (length * 1e6).round() as i64)
}

impl WallEdge {
    fn direction(self, reverse: bool) -> Point {
        if reverse {
            self.direction.map(|v| -v)
        } else {
            self.direction
        }
    }

    fn face(self, reverse: bool, exterior: bool) -> Point {
        let offset = if reverse == exterior {
            self.left
        } else {
            self.right
        };
        at(self.ends[usize::from(reverse)], self.normal, offset)
    }
}

/// A wall end touching the middle of another wall is a plan junction even
/// when the longer wall has no authored vertex there.
fn split_at_wall_ends(edges: Vec<WallEdge>) -> Vec<WallEdge> {
    let points: [BTreeMap<Junction, Point>; 2] = std::array::from_fn(|axis| {
        edges
            .iter()
            .flat_map(|edge| edge.ends)
            .map(|p| {
                let key = junction(p);
                ([key[axis], key[1 - axis]], p)
            })
            .collect()
    });
    let mut split = Vec::new();
    for edge in edges {
        let [a, b] = edge.ends;
        let span = subtract(b, a);
        let length = span[0].portable_hypot(span[1]);
        let axis = usize::from(span[1].abs() < span[0].abs());
        let [low, high] = [junction(a)[axis], junction(b)[axis]];
        let range = [low.min(high) - 1, i64::MIN]..=[low.max(high) + 1, i64::MAX];
        let mut cuts: Vec<_> = points[axis]
            .range(range)
            .filter_map(|(_, &point)| {
                let d = subtract(point, a);
                let along = d[0] * edge.direction[0] + d[1] * edge.direction[1];
                (along > 1e-6 && along < length - 1e-6 && cross(d, edge.direction).abs() <= 1e-6)
                    .then_some((along, point))
            })
            .collect();
        cuts.sort_by(|first, second| first.0.total_cmp(&second.0));
        let mut start = a;
        for end in cuts.into_iter().map(|(_, p)| p).chain([b]) {
            if junction(start) != junction(end) {
                split.push(WallEdge {
                    ends: [start, end],
                    ..edge
                });
                start = end;
            }
        }
    }
    split
}

/// A half-edge index has one direction bit. The immediately clockwise exit
/// from the reverse arrival traces the face on the left of the walk.
fn face_walks(edges: &[WallEdge]) -> Vec<(Vec<usize>, Vec<Point>, f64)> {
    let mut exits = BTreeMap::<Junction, Vec<usize>>::new();
    for (index, edge) in edges.iter().enumerate() {
        for (reverse, &end) in edge.ends.iter().enumerate() {
            exits
                .entry(junction(end))
                .or_default()
                .push(index * 2 + reverse);
        }
    }
    let mut next = vec![0; edges.len() * 2];
    for outgoing in exits.values_mut() {
        let angle = |half: usize| {
            let [x, y] = edges[half / 2].direction(half % 2 == 1);
            y.portable_atan2(x)
        };
        outgoing.sort_by(|&a, &b| angle(a).total_cmp(&angle(b)).then(a.cmp(&b)));
        for (index, &exit) in outgoing.iter().enumerate() {
            next[exit ^ 1] = outgoing[(index + outgoing.len() - 1) % outgoing.len()];
        }
    }
    let mut visited = vec![false; next.len()];
    let mut walks = Vec::new();
    for start in 0..next.len() {
        if visited[start] {
            continue;
        }
        let mut walk = Vec::new();
        let mut half = start;
        while !visited[half] {
            visited[half] = true;
            walk.push(half);
            half = next[half];
        }
        let members: BTreeSet<_> = walk.iter().copied().collect();
        // A spur is walked in both directions along the same face.
        walk.retain(|half| !members.contains(&(half ^ 1)));
        let ring: Vec<_> = walk
            .iter()
            .map(|&half| edges[half / 2].ends[half % 2])
            .collect();
        if ring.len() >= 3 {
            let signed_area = area(&ring);
            if signed_area.abs() > 1. {
                walks.push((walk, ring, signed_area));
            }
        }
    }
    walks
}

/// Whole walls on the outside of closed plan boundaries in the current component.
pub fn exterior_walls(
    document: &Document,
    parameters: &EvaluatedParameters,
    level: EntityId,
) -> Vec<EntityId> {
    let Ok(hierarchy) = Index::new(document) else {
        return vec![];
    };
    let mut edges = Vec::new();
    for source in walls(document) {
        if !matches!(
            source.data,
            EntityData::Feature {
                suppressed: false,
                ..
            }
        ) {
            continue;
        }
        let Ok(wall) = super::read_wall(document, source.id) else {
            continue;
        };
        if wall.level != Some(level)
            || hierarchy.parent(wall.output.body).ok()
                != Some(document.hierarchy().active_component)
            || !matches!(document.get(wall.output.body).map(|part| &part.data),
                Some(EntityData::Part { features, .. }) if features.as_slice() == [source.id])
        {
            continue;
        }
        let lines: Vec<[Point; 2]> = match &wall.route {
            Some(super::WallRoute::Sketch { .. }) => continue,
            Some(super::WallRoute::Drawn { curves }) => curves
                .iter()
                .flat_map(crate::sketch::Geometry::segments)
                .collect(),
            None => {
                let Ok(resolved) = resolve_wall(document, parameters, &wall) else {
                    continue;
                };
                let next = resolved.points.iter().cycle().skip(1);
                let count = resolved.points.len() - usize::from(!resolved.closed);
                resolved
                    .points
                    .iter()
                    .zip(next)
                    .take(count)
                    .map(|(&a, &b)| [a, b])
                    .collect()
            }
        };
        edges.extend(lines.into_iter().filter_map(|ends| {
            let [x, y] = subtract(ends[1], ends[0]);
            let length = x.portable_hypot(y);
            (length > 1e-6).then(|| WallEdge {
                wall: source.id,
                enabled: false,
                ends,
                direction: [x / length, y / length],
                normal: [0., 0.],
                left: 0.,
                right: 0.,
            })
        }));
    }

    let edges = split_at_wall_ends(edges);
    let mut outer: Vec<_> = face_walks(&edges)
        .into_iter()
        .filter(|(_, _, area)| *area < 0.)
        .collect();
    outer.sort_by(|(_, _, first), (_, _, second)| first.total_cmp(second));
    let mut shells = Vec::<(&[Point], Vec<usize>)>::new();
    for (walk, ring, _) in &outer {
        let [a, b] = [ring[0], ring[1]];
        let between = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        if !shells.iter().any(|(shell, _)| inside_ring(between, shell)) {
            shells.push((ring, walk.iter().map(|half| half / 2).collect()));
        }
    }
    // A wall that continues into the interior cannot be copied whole.
    let outside: BTreeSet<_> = shells
        .iter()
        .flat_map(|(_, walk)| walk.iter().copied())
        .collect();
    let interior: BTreeSet<_> = edges
        .iter()
        .enumerate()
        .filter_map(|(index, edge)| (!outside.contains(&index)).then_some(edge.wall))
        .collect();
    shells
        .iter()
        .filter(|(_, walk)| {
            !walk
                .iter()
                .any(|&edge| interior.contains(&edges[edge].wall))
        })
        .flat_map(|(_, walk)| walk.iter().map(|&edge| edges[edge].wall))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn inside_ring([x, y]: Point, ring: &[Point]) -> bool {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .filter(|&(&[ax, ay], &[bx, by])| {
            (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax
        })
        .count()
        % 2
        == 1
}

fn face_outline(edges: &[WallEdge], walk: &[usize], exterior: bool) -> Option<Vec<Point>> {
    let lines: Vec<_> = walk
        .iter()
        .map(|&half| {
            let edge = edges[half / 2];
            let reverse = half % 2 == 1;
            let start = edge.face(reverse, exterior);
            let span = subtract(
                edge.ends[usize::from(!reverse)],
                edge.ends[usize::from(reverse)],
            );
            let end = [start[0] + span[0], start[1] + span[1]];
            (start, end, edge.direction(reverse))
        })
        .collect();
    let mut joins = Vec::with_capacity(lines.len());
    for i in 0..lines.len() {
        let (_, previous_end, da) = lines[(i + lines.len() - 1) % lines.len()];
        let (b, _, db) = lines[i];
        let denominator = cross(da, db);
        if denominator.abs() < 1e-9 {
            // Collinear wall paths may have different face offsets. Keep the
            // step between the two wall faces at their shared endpoint.
            let before = if cross(subtract(b, previous_end), da).abs() > 1e-6 {
                previous_end
            } else {
                b
            };
            joins.push((before, b));
        } else {
            let point = at(
                previous_end,
                da,
                cross(subtract(b, previous_end), db) / denominator,
            );
            joins.push((point, point));
        }
    }
    let forward = lines.iter().enumerate().all(|(i, (_, _, direction))| {
        let d = subtract(joins[(i + 1) % joins.len()].0, joins[i].1);
        d[0] * direction[0] + d[1] * direction[1] > 1e-6
    });
    let mut outline = Vec::with_capacity(lines.len());
    for (before, after) in joins {
        if before != after {
            outline.push(before);
        }
        outline.push(after);
    }
    (forward && outline.len() <= super::MAX_SLAB_POINTS && area(&outline) > 1.).then_some(outline)
}

fn rooms(
    document: &Document,
    parameters: &EvaluatedParameters,
    level: EntityId,
    sources: impl IntoIterator<Item = EntityId>,
    interior: bool,
) -> BTreeMap<Boundary, Vec<Point>> {
    let mut rooms = BTreeMap::new();
    let mut edges = Vec::new();
    for id in sources {
        let Ok(wall) = super::read_wall(document, id) else {
            continue;
        };
        if wall.level != Some(level) {
            continue;
        }
        let Ok(resolved) = resolve_wall(document, parameters, &wall) else {
            continue;
        };
        let Ok(plan) = resolved.physical_plan() else {
            continue;
        };
        if wall.closed {
            if (interior || wall.automatic_slab)
                && let Some(hole) = plan.holes.first()
            {
                rooms.insert(
                    Boundary {
                        level,
                        walls: vec![id],
                    },
                    if interior {
                        let mut points = hole.points.clone();
                        if area(&points) < 0. {
                            points.reverse();
                        }
                        points
                    } else {
                        plan.outer.points
                    },
                );
            }
        } else {
            for (i, segment) in plan.segments.iter().enumerate() {
                edges.push(WallEdge {
                    wall: id,
                    enabled: interior || wall.automatic_slab,
                    ends: [resolved.points[i], resolved.points[i + 1]],
                    direction: segment.direction,
                    normal: segment.normal,
                    left: plan.left_mm,
                    right: plan.right_mm,
                });
            }
        }
    }
    let edges = split_at_wall_ends(edges);
    let mut ambiguous = BTreeSet::new();
    for (walk, _, area) in face_walks(&edges) {
        if area <= 0. || !walk.iter().all(|&half| edges[half / 2].enabled) {
            continue;
        }
        let ids: BTreeSet<_> = walk.iter().map(|&half| edges[half / 2].wall).collect();
        let boundary = Boundary {
            level,
            walls: ids.into_iter().collect(),
        };
        if let Some(inner) = face_outline(&edges, &walk, false)
            && let Some(outline) = (if interior {
                Some(inner)
            } else {
                face_outline(&edges, &walk, true)
            })
            && rooms.insert(boundary.clone(), outline).is_some()
        {
            ambiguous.insert(boundary);
        }
    }
    rooms.retain(|boundary, _| !ambiguous.contains(boundary));
    rooms
}

/// Closed rooms keyed by their wall features, including rooms without an automatic floor.
pub fn ceiling_rooms(
    document: &Document,
    parameters: &EvaluatedParameters,
    level: EntityId,
) -> BTreeMap<Vec<EntityId>, Vec<Point>> {
    let ids = walls(document)
        .filter(|e| {
            matches!(
                e.data,
                EntityData::Feature {
                    suppressed: false,
                    ..
                }
            )
        })
        .map(|e| e.id);
    rooms(document, parameters, level, ids, true)
        .into_iter()
        .map(|(key, outline)| (key.walls, outline))
        .collect()
}

pub(super) fn inset(points: &[Point], width: f64) -> Option<Vec<Point>> {
    let edges: Vec<_> = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&a, &b)| {
            let d = subtract(b, a);
            let len = d[0].portable_hypot(d[1]);
            let direction = d.map(|v| v / len);
            WallEdge {
                wall: EntityId::nil(),
                enabled: true,
                ends: [a, b],
                direction,
                normal: [-direction[1], direction[0]],
                left: width,
                right: 0.,
            }
        })
        .collect();
    face_outline(
        &edges,
        &(0..edges.len()).map(|i| i * 2).collect::<Vec<_>>(),
        false,
    )
}

pub(super) fn room_outline(
    document: &Document,
    parameters: &EvaluatedParameters,
    level: EntityId,
    wall_ids: &[EntityId],
) -> Result<Vec<Point>, DocumentError> {
    rooms(document, parameters, level, wall_ids.iter().copied(), false)
        .remove(&Boundary {
            level,
            walls: wall_ids.to_vec(),
        })
        .ok_or_else(|| {
            super::source::invalid("The automatic slab needs an enabled enclosed wall boundary")
        })
}

/// Add and remove owned slabs in the same transaction as the wall or parameter
/// edit. Retained rooms keep their feature and Part identities.
pub(crate) fn reconcile_room_slabs(
    before: &EvaluatedParameters,
    after: &EvaluatedParameters,
) -> Result<Vec<Mutation>, CommandError> {
    let old = &before.document;
    let stage = &after.document;
    let enabled = |entity: &Entity| {
        matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
        if definition.data.get("automatic_slab").and_then(serde_json::Value::as_bool) == Some(true))
    };
    if !walls(stage).any(enabled) && !walls(old).any(enabled) {
        return Ok(vec![]);
    }
    if before.values == after.values
        && old.hierarchy() == stage.hierarchy()
        && walls(old).eq(walls(stage))
        && super::wall_types(old).eq(super::wall_types(stage))
        && super::levels(old).eq(super::levels(stage))
        && slabs(old).eq(slabs(stage))
    {
        return Ok(vec![]);
    }

    let index = Index::new(stage).map_err(|e| super::common::error(e.to_string()))?;
    let mut groups = BTreeMap::<(Option<EntityId>, EntityId), Vec<EntityId>>::new();
    for entity in walls(stage) {
        if matches!(
            entity.data,
            EntityData::Feature {
                suppressed: true,
                ..
            }
        ) {
            continue;
        }
        let wall = super::read_wall(stage, entity.id)?;
        if let Some(level) = wall.level {
            let owner = index
                .parent(wall.output.body)
                .map_err(|e| super::common::error(e.to_string()))?;
            groups.entry((owner, level)).or_default().push(entity.id);
        }
    }
    let wanted: BTreeMap<_, _> = groups
        .into_iter()
        .flat_map(|((owner, level), ids)| {
            rooms(stage, after, level, ids, false)
                .into_keys()
                .map(move |boundary| (boundary, owner))
        })
        .collect();
    let mut existing = BTreeMap::new();
    for entity in slabs(stage) {
        let slab = super::read_slab(stage, entity.id)?;
        if slab.room_walls.is_empty() {
            continue;
        }
        if existing
            .insert(
                Boundary {
                    level: slab.level,
                    walls: slab.room_walls,
                },
                (entity.id, slab.output.body),
            )
            .is_some()
        {
            return Err(super::common::error(
                "A room can own only one automatic floor slab",
            ));
        }
    }

    let mut edits = Vec::new();
    let mut hierarchy = stage.hierarchy().clone();
    for (boundary, &(feature, part)) in &existing {
        if wanted.contains_key(boundary) {
            continue;
        }
        if stage.entities().any(|e| {
            e.id != feature
                && e.id != part
                && e.references()
                    .iter()
                    .any(|link| link.target == feature || link.target == part)
        }) {
            return Err(super::common::error(
                "Remove references to the automatic floor before removing its boundary",
            ));
        }
        for id in [feature, part] {
            hierarchy.hidden.remove(&id);
            for members in hierarchy.members.values_mut() {
                members.retain(|entry| *entry != id);
            }
            edits.push(Mutation::Remove(id));
        }
    }
    for (boundary, owner) in wanted {
        if existing.contains_key(&boundary) {
            continue;
        }
        let owner_wall = stage
            .get(boundary.walls[0])
            .ok_or(DocumentError::Missing(boundary.walls[0]))?;
        let part_name = owner_wall
            .name
            .strip_suffix(" feature")
            .unwrap_or(&owner_wall.name);
        let name = format!(
            "{} floor slab",
            part_name.chars().take(240).collect::<String>()
        );
        let body = EntityId::new();
        let slab = SlabDefinition {
            output: BodyOutput { body },
            level: boundary.level,
            kind: SlabKind::Slab,
            outline: vec![],
            room_walls: boundary.walls,
            thickness: None,
            pedestal: None,
            holes: vec![],
        };
        super::resolve_slab(stage, after, &slab)?;
        let feature = Entity::new(
            format!("{name} feature"),
            EntityData::Feature {
                definition: slab.definition()?,
                inputs: slab.inputs(),
                suppressed: false,
            },
        );
        let mut part = Entity::new(
            name,
            EntityData::Part {
                features: vec![feature.id],
                material: None,
                tags: BTreeSet::new(),
            },
        );
        part.id = body;
        if let Some(owner) = owner {
            hierarchy.members.entry(owner).or_default().push(body);
        }
        edits.extend([Mutation::Insert(feature), Mutation::Insert(part)]);
    }
    if &hierarchy != stage.hierarchy() {
        edits.push(Mutation::SetHierarchy(hierarchy));
    }
    Ok(edits)
}

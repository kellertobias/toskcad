//! Viewport weld paths from solved joints. These samples never enter a solid.
use super::{Model, SolvedWeld, mm, model};
use multicad_core::{
    document::Document,
    drawings::WeldSide,
    manufacturing::PlanarEdge,
    model::{EndCut, MemberEnd, ResolvedMember, WeldDefinition, WeldDisplay, sample_section_loop},
    references::TopologyKind,
};
use multicad_kernel::{PlaneFrame, Solid};
use multicad_precision::PortableMath as _;

type Point = [f64; 3];
const END_TOLERANCE_MM: f64 = 1e-4;

impl Model {
    pub fn weld_displays(&self, document: &Document) -> Vec<WeldDisplay> {
        let Ok(parameters) = multicad_core::parameters::evaluate(document) else {
            return Vec::new();
        };
        model::welds(document)
            .filter_map(|entity| {
                let id = entity.id;
                let source = model::read_weld(document, id).ok()?;
                let solved = self.solve_weld(document, &parameters, id, &source).ok()?;
                let length = if source.all_around {
                    None
                } else {
                    mm(&source.length, &parameters).ok()?
                };
                let paths = self.weld_paths(&source, &solved, length);
                Some(WeldDisplay {
                    id,
                    mark: source.mark.trim().to_owned(),
                    members: solved.members,
                    position: solved.joint_plane().0,
                    paths,
                    size_mm: mm(&source.size, &parameters).ok().flatten(),
                })
            })
            .collect()
    }

    fn weld_paths(
        &self,
        source: &WeldDefinition,
        solved: &SolvedWeld,
        length: Option<f64>,
    ) -> Vec<Vec<Point>> {
        let part = solved.members[0];
        let Some(solid) = self.solid(part) else {
            return Vec::new();
        };
        let Some(treatment) = solved.joint.treatments[0] else {
            return Vec::new();
        };
        let member = &solved.first_member;
        if let EndCut::Plane { point, normal } = treatment.cut {
            if solved.prep.is_some() {
                let lips = self.shaped_weld_paths(source, solved, treatment.end);
                if !lips.is_empty() {
                    return lips
                        .into_iter()
                        .map(|path| limit_length(path, length))
                        .collect();
                }
            }
            let Some(frame) = interface_frame(point, normal, member.frame.x) else {
                return Vec::new();
            };
            let loops = plane_outlines(solid, frame, normal).unwrap_or_else(|| {
                // Some exact providers can report the planar cap but cannot
                // extract an ellipse wire. Its stock generators still define
                // the perimeter on this verified plane.
                projected_outline(solid, member, point, normal)
                    .into_iter()
                    .collect()
            });
            return loops
                .iter()
                .flat_map(|outline| side_runs(outline, member, source))
                .map(|path| limit_length(path, length))
                .collect();
        }
        self.shaped_weld_paths(source, solved, treatment.end)
            .into_iter()
            .map(|path| limit_length(path, length))
            .collect()
    }

    fn shaped_weld_paths(
        &self,
        source: &WeldDefinition,
        solved: &SolvedWeld,
        end: MemberEnd,
    ) -> Vec<Vec<Point>> {
        let snapshot = self.snapshot();
        let Some(shape) = snapshot
            .body_sources
            .get(&solved.members[0])
            .and_then(|producer| snapshot.shapes.get(producer))
        else {
            return Vec::new();
        };
        let member = &solved.first_member;
        let station = member.start_offset_mm() + member.length_mm() * 0.5;
        let connection = format!("connection.{}", source.connection);
        let paths: Vec<_> = shape
            .topology
            .elements
            .iter()
            .filter(|edge| {
                edge.key.kind == TopologyKind::Edge
                    && edge
                        .boundary
                        .iter()
                        .any(|origin| origin.role.starts_with(&connection))
                    && edge
                        .boundary
                        .iter()
                        .any(|origin| origin.role.starts_with("member.outer."))
            })
            .filter_map(|edge| {
                shape
                    .edges
                    .iter()
                    .find(|line| line.index == edge.key.ordinal)
            })
            .filter(|edge| {
                let Some((&a, &b)) = edge.points_mm.first().zip(edge.points_mm.last()) else {
                    return false;
                };
                let axial_middle = (member.axial(a) + member.axial(b)) * 0.5;
                (axial_middle >= station) == (end == MemberEnd::End)
            })
            .map(|edge| edge.points_mm.clone())
            .collect();
        if source.all_around {
            return paths;
        }
        let across = |point| dot(sub(point, member.path.start), member.frame.y);
        let center = member.section.height_mm / 2. - member.anchor_mm[1];
        paths
            .into_iter()
            .flat_map(|path| {
                let keep = path.windows(2).map(|points| {
                    let delta = sub(points[1], points[0]);
                    let horizontal = dot(delta, member.frame.x);
                    let height = dot(delta, member.frame.y);
                    let relative_height = (across(points[0]) + across(points[1])) * 0.5 - center;
                    let side = relative_height.signum() * horizontal.abs()
                        / horizontal.portable_hypot(height);
                    includes_side(source.side, side)
                });
                runs(
                    path.windows(2)
                        .map(|points| [points[0], points[1]])
                        .zip(keep),
                )
            })
            .collect()
    }
}

fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}

fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

fn cross(a: Point, b: Point) -> Point {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn interface_frame(origin: Point, normal: Point, section_x: Point) -> Option<PlaneFrame> {
    let projected = sub(section_x, normal.map(|v| v * dot(section_x, normal)));
    let size = dot(projected, projected).sqrt();
    if size < 1e-8 {
        return None;
    }
    let u = projected.map(|v| v / size);
    Some(PlaneFrame {
        origin,
        u,
        v: cross(normal, u),
    })
}

fn coplanar_cap(solid: &Solid, point: Point, normal: Point) -> Vec<u32> {
    solid
        .faces()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|face| {
            let (origin, outward) = face.plane?;
            (dot(outward, normal) < -1. + 1e-7
                && dot(sub(origin, point), normal).abs() < END_TOLERANCE_MM)
                .then_some(face.index)
        })
        .collect()
}

fn plane_outlines(solid: &Solid, frame: PlaneFrame, normal: Point) -> Option<Vec<Vec<Point>>> {
    let mut loops = Vec::new();
    for face in coplanar_cap(solid, frame.origin, normal) {
        let contours = solid.planar_face_contours(face, frame).ok()?;
        for wire in contours.loops.iter().filter(|wire| wire.outer) {
            let world = |[u, v]: [f64; 2]| {
                std::array::from_fn(|i| frame.origin[i] + u * frame.u[i] + v * frame.v[i])
            };
            loops.push(wire.edges.iter().flat_map(sample).map(world).collect());
        }
    }
    (!loops.is_empty()).then_some(loops)
}

fn sample(edge: &PlanarEdge) -> Vec<[f64; 2]> {
    match *edge {
        PlanarEdge::Line { a, .. } => vec![a],
        PlanarEdge::Arc {
            a,
            center,
            sweep_rad,
            ..
        } => {
            let [x, y] = std::array::from_fn(|i| a[i] - center[i]);
            let radius = x.portable_hypot(y);
            let from = y.portable_atan2(x);
            let steps = (sweep_rad.abs().to_degrees() / 4.).ceil().max(1.) as usize;
            (0..steps)
                .map(|i| {
                    let angle = from + sweep_rad * i as f64 / steps as f64;
                    let (sin, cos) = angle.portable_sin_cos();
                    [center[0] + radius * cos, center[1] + radius * sin]
                })
                .collect()
        }
    }
}

fn projected_outline(
    solid: &Solid,
    member: &ResolvedMember,
    point: Point,
    normal: Point,
) -> Option<Vec<Point>> {
    let direction = dot(member.frame.axis, normal);
    if coplanar_cap(solid, point, normal).is_empty() || direction.abs() < 1e-8 {
        return None;
    }
    let station = member.axial(point);
    Some(
        sample_section_loop(&member.section.outer(0.))
            .into_iter()
            .map(|position| {
                let start = member.point(position, station);
                let travel = dot(sub(point, start), normal) / direction;
                std::array::from_fn(|i| start[i] + travel * member.frame.axis[i])
            })
            .collect(),
    )
}

fn side_runs(
    outline: &[Point],
    member: &ResolvedMember,
    source: &WeldDefinition,
) -> Vec<Vec<Point>> {
    if outline.len() < 3 {
        return Vec::new();
    }
    if source.all_around {
        return vec![outline.iter().copied().chain([outline[0]]).collect()];
    }
    let section: Vec<_> = outline
        .iter()
        .map(|&point| {
            let relative = sub(point, member.path.start);
            [dot(relative, member.frame.x), dot(relative, member.frame.y)]
        })
        .collect();
    let edges: Vec<_> = section
        .iter()
        .copied()
        .zip(section.iter().copied().cycle().skip(1))
        .collect();
    let winding = edges
        .iter()
        .map(|([x, y], [u, v])| x * v - y * u)
        .sum::<f64>()
        .signum();
    // The weld stores a side designation but no arrow vector. On the model
    // use the first member's positive section-height side as the arrow side.
    let selected: Vec<_> = edges
        .into_iter()
        .map(|([x, y], [u, v])| {
            let outward = -winding * (u - x) / (u - x).portable_hypot(v - y);
            includes_side(source.side, outward)
        })
        .collect();
    let start = selected.iter().position(|&keep| !keep).unwrap_or_default();
    runs((0..selected.len()).map(|offset| {
        let i = (start + offset) % selected.len();
        ([outline[i], outline[(i + 1) % outline.len()]], selected[i])
    }))
}

fn includes_side(side: WeldSide, outward: f64) -> bool {
    match side {
        WeldSide::Arrow => outward >= 0.7,
        WeldSide::Other => outward <= -0.7,
        WeldSide::Both => outward.abs() >= 0.7,
    }
}

fn runs(edges: impl IntoIterator<Item = ([Point; 2], bool)>) -> Vec<Vec<Point>> {
    let mut paths = Vec::new();
    let mut path = Vec::new();
    for ([a, b], keep) in edges {
        if !keep {
            if !path.is_empty() {
                paths.push(std::mem::take(&mut path));
            }
            continue;
        }
        if path.is_empty() {
            path.push(a);
        }
        path.push(b);
    }
    if !path.is_empty() {
        paths.push(path);
    }
    paths
}

fn limit_length(path: Vec<Point>, length: Option<f64>) -> Vec<Point> {
    let Some(length) = length.filter(|&length| length > 0.) else {
        return path;
    };
    let size = |a, b| {
        let difference = sub(a, b);
        dot(difference, difference).sqrt()
    };
    let total: f64 = path.windows(2).map(|ab| size(ab[0], ab[1])).sum();
    if total <= length {
        return path;
    }
    let from = (total - length) / 2.;
    let to = from + length;
    let mut distance = 0.;
    let mut clipped = Vec::new();
    for ab in path.windows(2) {
        let step = size(ab[0], ab[1]);
        let end = distance + step;
        if step > 1e-10 && from < end && distance < to {
            let at =
                |travel: f64| std::array::from_fn(|i| ab[0][i] + travel * (ab[1][i] - ab[0][i]));
            if clipped.is_empty() {
                clipped.push(at(((from - distance) / step).max(0.)));
            }
            clipped.push(at(((to - distance) / step).min(1.)));
        }
        distance = end;
        if distance >= to {
            break;
        }
    }
    clipped
}

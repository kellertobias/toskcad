//! The positive material of each Wood Box panel, partitioned into convex cells.
use super::{ResolvedWoodBox, WoodBoxDefinition, WoodBoxFace, WoodBoxJoint, WoodBoxSeam};

const WOOD_BOX_FINGER_COUNT: usize = 5;
const AXIS_FACES: [[WoodBoxFace; 2]; 3] = [
    [WoodBoxFace::Left, WoodBoxFace::Right],
    [WoodBoxFace::Front, WoodBoxFace::Back],
    [WoodBoxFace::Bottom, WoodBoxFace::Top],
];
type Point = [f64; 3];
/// Outward-oriented planar loops of a closed, convex stock cell.
pub type WoodBoxMaterialCell = Vec<Vec<Point>>;

fn face_axis(face: WoodBoxFace) -> usize {
    match face {
        WoodBoxFace::Left | WoodBoxFace::Right => 0,
        WoodBoxFace::Front | WoodBoxFace::Back => 1,
        WoodBoxFace::Bottom | WoodBoxFace::Top => 2,
    }
}

fn toward_inside(face: WoodBoxFace, size: Point, distance: f64) -> f64 {
    let axis = face_axis(face);
    if face == AXIS_FACES[axis][0] {
        distance
    } else {
        size[axis] - distance
    }
}

fn span(face: WoodBoxFace, size: Point, thickness: f64) -> [f64; 2] {
    let mut bounds = [0., thickness].map(|depth| toward_inside(face, size, depth));
    bounds.sort_by(f64::total_cmp);
    bounds
}

fn interior_span(source: &WoodBoxDefinition, size: Point, thickness: f64, axis: usize) -> [f64; 2] {
    let [start, end] = AXIS_FACES[axis].map(|face| {
        if source.faces.contains(&face) {
            thickness
        } else {
            0.
        }
    });
    [start, size[axis] - end]
}

/// The exact finished member geometry in world space. A box using only butt
/// seams keeps the original rectangular panel builder and source identities.
pub fn wood_box_joined_panel_cells(
    source: &WoodBoxDefinition,
    layout: &ResolvedWoodBox,
    face: WoodBoxFace,
) -> Option<Vec<WoodBoxMaterialCell>> {
    if !source.faces.contains(&face)
        || WoodBoxSeam::ALL.into_iter().all(|seam| {
            source
                .seam_joint(seam)
                .is_none_or(|joint| joint == WoodBoxJoint::Butt)
        })
    {
        return None;
    }
    let size = layout.outside_mm;
    let thickness = layout.thickness_mm;
    let axis = face_axis(face);
    let mut core = std::array::from_fn(|axis| interior_span(source, size, thickness, axis));
    core[axis] = span(face, size, thickness);
    let mut cells = vec![box_cell(core)];
    let mut changed = false;
    for seam in WoodBoxSeam::ALL {
        let faces = seam.faces();
        if faces.contains(&face)
            && let Some(joint) = source.seam_joint(seam)
        {
            let [a, b] = faces.map(face_axis);
            let along = 3 - a - b;
            let mut bounds = core;
            bounds[a] = span(faces[0], size, thickness);
            bounds[b] = span(faces[1], size, thickness);
            changed |= joint != WoodBoxJoint::Butt;
            match joint {
                WoodBoxJoint::Butt if faces[0] == face => cells.push(box_cell(bounds)),
                WoodBoxJoint::Butt => {}
                WoodBoxJoint::Mitre => {
                    let t = thickness;
                    let cross_section = if faces[0] == face {
                        [[0., 0.], [t, t], [0., t]]
                    } else {
                        [[0., 0.], [t, 0.], [t, t]]
                    };
                    let end = |at| {
                        cross_section.map(|[u, v]| {
                            let mut point = [0.; 3];
                            point[a] = toward_inside(faces[0], size, u);
                            point[b] = toward_inside(faces[1], size, v);
                            point[along] = at;
                            point
                        })
                    };
                    cells.push(triangular_cell(
                        end(bounds[along][0]),
                        end(bounds[along][1]),
                    ));
                }
                WoodBoxJoint::Finger => {
                    let [lo, hi] = bounds[along];
                    let edge = |i| {
                        if i == WOOD_BOX_FINGER_COUNT {
                            hi
                        } else {
                            (hi - lo).mul_add(i as f64 / WOOD_BOX_FINGER_COUNT as f64, lo)
                        }
                    };
                    for i in 0..WOOD_BOX_FINGER_COUNT {
                        if faces[i % 2] == face {
                            bounds[along] = [edge(i), edge(i + 1)];
                            cells.push(box_cell(bounds));
                        }
                    }
                }
            }
        }
    }
    for index in 0..8 {
        let faces = std::array::from_fn(|axis| AXIS_FACES[axis][index >> axis & 1]);
        if faces[axis] == face && faces.iter().all(|face| source.faces.contains(face)) {
            changed |= add_corner_cells(&mut cells, source, size, thickness, faces, axis);
        }
    }
    if !changed {
        return None;
    }
    let origin = layout.envelope_corners[0];
    let panel = layout.panels.iter().find(|panel| panel.face == face)?.panel;
    // The box only rotates about world Z. Reuse its resolved axes rather
    // than deriving unit vectors from coordinates after a large translation.
    let basis = match axis {
        0 => [panel.normal(), panel.u, [0., 0., 1.]],
        1 => [panel.u, panel.normal().map(|value| -value), [0., 0., 1.]],
        _ => [panel.u, panel.v, [0., 0., 1.]],
    };
    for point in cells.iter_mut().flatten().flatten() {
        *point = std::array::from_fn(|axis| {
            origin[axis]
                + (0..3)
                    .map(|local| basis[local][axis] * point[local])
                    .sum::<f64>()
        });
    }
    Some(cells)
}

fn add_corner_cells(
    cells: &mut Vec<WoodBoxMaterialCell>,
    source: &WoodBoxDefinition,
    size: Point,
    t: f64,
    faces: [WoodBoxFace; 3],
    face_axis: usize,
) -> bool {
    let between = |a: usize, b: usize| {
        WoodBoxSeam::between(faces[a], faces[b])
            .and_then(|seam| source.seam_joint(seam))
            .expect("the three present perpendicular faces share every corner seam")
    };
    let joints = [between(1, 2), between(0, 2), between(0, 1)];
    if !joints.contains(&WoodBoxJoint::Mitre) {
        // Both terminal fingers and square butt seams use the through face.
        if face_axis == 0 {
            cells.push(box_cell(faces.map(|face| span(face, size, t))));
        }
        return false;
    }
    let mut changed = false;
    // The ordering of distances from the outside planes divides the cube
    // into six tetrahedra. Each pair's preference is constant in one.
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let rank: [usize; 3] =
            std::array::from_fn(|axis| order.iter().position(|&i| i == axis).unwrap());
        let wins = |a: usize, b: usize| match joints[3 - a - b] {
            WoodBoxJoint::Mitre => rank[a] < rank[b],
            WoodBoxJoint::Butt | WoodBoxJoint::Finger => a < b,
        };
        let owner = (0..3)
            .find(|&a| (0..3).all(|b| a == b || wins(a, b)))
            .unwrap_or_else(|| {
                // A mixed corner can give a cyclic preference. The largest
                // distance ends against its edge strip. Give the cell to
                // that strip's winner so it cannot make a loose fragment.
                let [a, b, _] = order;
                if wins(a, b) { a } else { b }
            });
        changed |= (owner == face_axis) != (face_axis == 0);
        if owner == face_axis {
            let point = |included: &[usize]| {
                std::array::from_fn(|axis| {
                    toward_inside(
                        faces[axis],
                        size,
                        if included.contains(&axis) { t } else { 0. },
                    )
                })
            };
            cells.push(tetrahedron([
                point(&[]),
                point(&order[2..]),
                point(&order[1..]),
                point(&order),
            ]));
        }
    }
    changed
}

fn box_cell([[x0, x1], [y0, y1], [z0, z1]]: [[f64; 2]; 3]) -> WoodBoxMaterialCell {
    vec![
        vec![[x0, y0, z0], [x0, y1, z0], [x1, y1, z0], [x1, y0, z0]],
        vec![[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
        vec![[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
        vec![[x1, y0, z0], [x1, y1, z0], [x1, y1, z1], [x1, y0, z1]],
        vec![[x1, y1, z0], [x0, y1, z0], [x0, y1, z1], [x1, y1, z1]],
        vec![[x0, y1, z0], [x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
    ]
}

fn triangular_cell(a: [Point; 3], b: [Point; 3]) -> WoodBoxMaterialCell {
    let mut faces = vec![a.to_vec(), b.to_vec()];
    for i in 0..3 {
        let next = (i + 1) % 3;
        faces.push(vec![a[i], a[next], b[next], b[i]]);
    }
    outward(faces)
}

fn tetrahedron([a, b, c, d]: [Point; 4]) -> WoodBoxMaterialCell {
    outward(vec![
        vec![a, b, c],
        vec![a, d, b],
        vec![a, c, d],
        vec![b, d, c],
    ])
}

fn outward(mut faces: WoodBoxMaterialCell) -> WoodBoxMaterialCell {
    let count = faces.iter().map(Vec::len).sum::<usize>() as f64;
    let center: Point =
        std::array::from_fn(|axis| faces.iter().flatten().map(|p| p[axis]).sum::<f64>() / count);
    for ring in &mut faces {
        let delta =
            |point: Point| std::array::from_fn::<_, 3, _>(|axis| point[axis] - ring[0][axis]);
        let [a, b, c] = [ring[1], ring[2], center].map(delta);
        if (0..3)
            .map(|i| (a[(i + 1) % 3] * b[(i + 2) % 3] - a[(i + 2) % 3] * b[(i + 1) % 3]) * c[i])
            .sum::<f64>()
            > 0.
        {
            ring.reverse();
        }
    }
    faces
}

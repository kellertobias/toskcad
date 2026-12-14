//! Cut a curved wall in plan, preserving the original circular arcs. A flight
//! has one continuous soffit but several treads, so partition its lower and
//! upper remainders separately. Each cell has two planar height limits.
use super::{PathGeometry, Point, RegionEdge, add, cross, dot, left, mul, norm, sub};
use crate::ModelError;
use multicad_core::{
    document::EntityId,
    model::{ResolvedStair, ResolvedWall, StairPiece},
    references::Origin,
    sketch_regions::{Edge, ExactCurve, PointLocation, Region, RegionQueries, extract_cells},
};
use multicad_kernel::{CurvedProfile, NativeRegionQueries, PlaneFrame, Solid};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Below,
    Above,
}

fn horizontal(z: f64) -> PlaneFrame {
    PlaneFrame {
        origin: [0., 0., z],
        ..Default::default()
    }
}

fn section_at(piece: &StairPiece, x: f64, across: f64) -> Point {
    add(
        add(piece.origin, mul(piece.along, x)),
        mul(left(piece.along), across),
    )
}

// Adjacent flights and landings can share a complete or partial boundary.
// Include each collinear interval once in the planar arrangement.
fn insert_line(edges: &mut Vec<ExactCurve>, mut a: Point, mut b: Point, tol: f64) {
    let v = sub(b, a);
    let len = norm(v);
    if len <= tol {
        return;
    }
    let dir = mul(v, 1. / len);
    edges.retain(|curve| {
        let ExactCurve::Line { a: c, b: d } = *curve else {
            return true;
        };
        let [p, q] = [c, d].map(|point| sub(point, a));
        if cross(p, dir).abs() > tol || cross(q, dir).abs() > tol {
            return true;
        }
        let (lo, hi) = if dot(p, dir) <= dot(q, dir) {
            (c, d)
        } else {
            (d, c)
        };
        if dot(sub(hi, a), dir) < -tol || dot(sub(lo, b), dir) > tol {
            return true;
        }
        if dot(sub(lo, a), dir) < 0. {
            a = lo;
        }
        if dot(sub(hi, b), dir) > 0. {
            b = hi;
        }
        false
    });
    edges.push(ExactCurve::Line { a, b });
}

fn partitions(
    piece: &StairPiece,
    side: Side,
    limits: [f64; 2],
    edges: &mut Vec<ExactCurve>,
    tol: f64,
) {
    let [a, b, c, d] = piece.plan_corners();
    insert_line(edges, a, b, tol);
    insert_line(edges, d, c, tol);
    let mut station = |x| {
        insert_line(
            edges,
            section_at(piece, x, 0.),
            section_at(piece, x, piece.width_mm),
            tol,
        );
    };
    station(0.);
    station(dot(sub(b, a), piece.along));
    if side == Side::Above {
        for pair in piece.profile.windows(2) {
            if pair[1][0] > pair[0][0] {
                station(pair[0][0]);
            }
        }
    } else {
        for pair in piece.underside.windows(2) {
            let ([x, z], [end, high]) = (pair[0], pair[1]);
            station(x);
            for level in limits {
                let t = (level - piece.base_z_mm - z) / (high - z);
                if 0. < t && t < 1. {
                    station(x + t * (end - x));
                }
            }
        }
    }
}

fn interval(
    stair: &ResolvedStair,
    at: Point,
    side: Side,
    [bottom, top]: [f64; 2],
) -> Option<[PlaneFrame; 2]> {
    let full = [horizontal(bottom), horizontal(top)];
    for piece in &stair.pieces {
        if piece
            .profile
            .iter()
            .all(|p| piece.base_z_mm + p[1] <= bottom)
        {
            continue;
        }
        let delta = sub(at, piece.origin);
        let x = dot(delta, piece.along);
        let y = cross(piece.along, delta);
        let end = dot(sub(piece.plan_corners()[1], piece.origin), piece.along);
        if x <= 0. || x >= end || y <= 0. || y >= piece.width_mm {
            continue;
        }
        if side == Side::Above {
            // The profile travels forward over the treads, then back under
            // the stair. Only positive-run edges describe a walking surface.
            let tread = piece
                .profile
                .windows(2)
                .find(|p| p[0][0] <= x && x < p[1][0])?;
            let start = bottom.max(piece.base_z_mm + tread[0][1]);
            return (start < top).then(|| [horizontal(start), full[1]]);
        }
        if piece.underside.is_empty() {
            let end = top.min(piece.base_z_mm);
            return (end > bottom).then(|| [full[0], horizontal(end)]);
        }
        let pair = piece
            .underside
            .windows(2)
            .find(|p| p[0][0] <= x && x < p[1][0])?;
        let ([x0, z0], [x1, z1]) = (pair[0], pair[1]);
        let slope = (z1 - z0) / (x1 - x0);
        let z = piece.base_z_mm + z0 + slope * (x - x0);
        if z <= bottom {
            return None;
        }
        if z >= top {
            return Some(full);
        }
        let [dx, dy] = piece.along;
        let [ox, oy] = section_at(piece, x0, 0.);
        let scale = (1. + slope * slope).sqrt();
        return Some([
            full[0],
            PlaneFrame {
                origin: [ox, oy, piece.base_z_mm + z0],
                u: [dx / scale, dy / scale, slope / scale],
                v: [-dy, dx, 0.],
            },
        ]);
    }
    // Outside the stair, the below pass already retains the entire wall.
    (side == Side::Below).then_some(full)
}

fn location(path: &PathGeometry<'_>, ring: &[Edge], p: Point) -> Result<PointLocation, ModelError> {
    path.queries
        .classify_boundary_with_control(ring, p, path.policy.linear_tolerance_mm, &path.control)
        .map_err(|e| path.fail(e))
}

// A centroid may be in the hole of an annulus. Look just inside an edge,
// accepting a witness only after an exact outer/hole membership test.
fn witness(
    path: &PathGeometry<'_>,
    region: &Region,
    profile: &CurvedProfile,
) -> Result<Point, ModelError> {
    for edge in &profile.outer {
        let [start, end] = edge.domain(path.policy).map_err(|e| path.fail(e))?;
        let mid = edge
            .evaluate(start.midpoint(end), path.policy)
            .map_err(|e| path.fail(e))?;
        let speed = norm(mid.derivative);
        let mut distance = speed * (end - start).abs() / 16.;
        while distance >= 4. * path.policy.linear_tolerance_mm {
            let p = add(mid.point, mul(left(mid.derivative), distance / speed));
            if location(path, &region.outer.edges, p)? == PointLocation::Inside {
                let mut clear = true;
                for hole in &region.holes {
                    if location(path, &hole.edges, p)? != PointLocation::Outside {
                        clear = false;
                        break;
                    }
                }
                if clear {
                    return Ok(p);
                }
            }
            distance *= 0.5;
        }
    }
    Err(path.fail("A stair edge lies too close to the curved wall to distinguish the cut"))
}

pub(super) fn build_trimmed(
    path: &PathGeometry<'_>,
    boundaries: [Vec<RegionEdge>; 2],
    wall: &ResolvedWall,
    stair: &ResolvedStair,
    fit_under: bool,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let limits = [wall.base_z_mm, wall.base_z_mm + wall.height_mm];
    let tol = path.policy.linear_tolerance_mm;
    let [outer, hole] =
        boundaries.map(|ring| ring.iter().map(RegionEdge::query_edge).collect::<Vec<_>>());
    let mut solids = Vec::new();
    for side in [Side::Below, Side::Above] {
        if side == Side::Above && fit_under {
            break;
        }
        let mut curves: Vec<_> = outer
            .iter()
            .chain(&hole)
            .map(|edge| edge.curve.clone())
            .collect();
        for piece in &stair.pieces {
            partitions(piece, side, limits, &mut curves, tol);
        }
        // The inside and outside offsets of a circular route have the same
        // source. Give the arrangement distinct, deterministic local IDs.
        let edges: Vec<_> = curves
            .into_iter()
            .enumerate()
            .map(|(i, curve)| Edge {
                authored: EntityId::from_uuid_bits(i as u128 + 1),
                reversed: false,
                fragment: None,
                curve,
            })
            .collect();
        let cells =
            extract_cells(&edges, tol, &path.queries, interrupt).map_err(|e| path.fail(e))?;
        for cell in cells.regions {
            path.control.step().map_err(|e| path.fail(e))?;
            let profile = NativeRegionQueries::profile(&cell, PlaneFrame::default());
            let point = witness(path, &cell, &profile)?;
            if location(path, &outer, point)? != PointLocation::Inside
                || (!hole.is_empty() && location(path, &hole, point)? != PointLocation::Outside)
            {
                continue;
            }
            let Some(planes) = interval(stair, point, side, limits) else {
                continue;
            };
            let names: Vec<_> = profile
                .outer
                .iter()
                .chain(profile.holes.iter().flatten())
                .enumerate()
                .map(|(i, _)| Origin {
                    source: path.wall,
                    role: format!("wall.stair.{}.edge.{i}", solids.len()),
                })
                .collect();
            let solid = Solid::rust_extrude_between_planes_named(
                &profile,
                [0., 0., 1.],
                planes,
                path.wall,
                &names,
                path.policy,
            )
            .map_err(|e| path.fail(e))?;
            solids.push(solid);
        }
    }
    match solids.len() {
        0 => Err(path.fail("The stair removes the entire curved wall")),
        1 => Ok(solids.pop().expect("one wall cell")),
        _ => Solid::compound_named_interruptible(
            &solids.iter().collect::<Vec<_>>(),
            path.wall,
            path.policy,
            interrupt,
        )
        .map_err(|e| path.fail(e)),
    }
}

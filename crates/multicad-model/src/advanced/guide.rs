//! A Loft centerline is an ordered set of stations in section order.
//! The seam fixes vertex correspondence. Interpolate the section relative
//! to its vertex mean, then place that mean at the authored guide station.
use super::*;
use multicad_kernel::CurvedEdge2d;

type Point = [f64; 3];

fn relative(p: Point, q: Point) -> Point {
    std::array::from_fn(|i| p[i] - q[i])
}
fn dot(a: Point, b: Point) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn polygon(
    profile: &CurvedProfile,
    center: Point,
    feature: EntityId,
    tolerance: f64,
) -> Result<Vec<Point>, ModelError> {
    let vertices = profile
        .outer
        .iter()
        .map(|edge| {
            let CurvedEdge2d::Line { a, .. } = edge else {
                return Err(error(
                    Some(feature),
                    "A polyline centerline needs two matching polygon profiles",
                ));
            };
            Ok(relative(profile.frame.point(*a), center))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if vertices.len() < 3
        || (0..3).any(|i| {
            vertices.iter().map(|v| v[i]).sum::<f64>().abs() > tolerance * vertices.len() as f64
        })
    {
        return Err(error(
            Some(feature),
            "Start and end the centerline at the mean of each profile’s vertices",
        ));
    }
    Ok(vertices)
}

pub(super) fn guided_loft(
    sections: &[Section],
    path: &Path,
    feature: EntityId,
    ruled: bool,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let [(first, start), (last, end)] = sections else {
        return Err(error(
            Some(feature),
            "For a centerline, choose just the start and end profiles",
        ));
    };
    let tolerance = policy.linear_tolerance_mm;
    let (points, curve_origins) = match path {
        Path::Lines(points, curve_origins) => (points, curve_origins),
        Path::Curved(path) => {
            return Solid::rust_sweep_spatial_named(
                first,
                path,
                feature,
                start,
                Some((last, end)),
                policy,
            )
            .map_err(|e| error(Some(feature), e));
        }
    };
    if points.len() > 16 || points.len() < 2 || first.outer.len() != last.outer.len() {
        return Err(error(
            Some(feature),
            "Choose matching polygons and 1–15 connected centerline segments",
        ));
    }
    let from = points[0];
    let to = points[points.len() - 1];
    let a = polygon(first, from, feature, tolerance)?;
    let b = polygon(last, to, feature, tolerance)?;
    let normal = first.frame.normal();
    let height = dot(relative(to, from), normal);
    if height.abs() <= tolerance {
        return Err(error(Some(feature), "Separate the two Loft section planes"));
    }
    let mut profiles = vec![first.clone()];
    let mut origins = vec![start.clone()];
    let mut previous = 0.;
    for (&station, curve) in points[1..points.len() - 1].iter().zip(curve_origins) {
        let t = dot(relative(station, from), normal) / height;
        if t <= previous || t >= 1. {
            return Err(error(
                Some(feature),
                "Each centerline point must advance toward the last section plane",
            ));
        }
        previous = t;
        let frame = PlaneFrame {
            origin: station,
            ..first.frame
        };
        let vertices = a
            .iter()
            .zip(&b)
            .map(|(left, right)| {
                let offset = std::array::from_fn(|i| left[i] + (right[i] - left[i]) * t);
                [dot(offset, frame.u), dot(offset, frame.v)]
            })
            .collect::<Vec<_>>();
        let outer = vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .map(|(&a, &b)| CurvedEdge2d::Line { a, b })
            .collect();
        profiles.push(CurvedProfile {
            frame,
            outer,
            holes: vec![],
        });
        origins.push(
            start
                .iter()
                .map(|edge| Origin {
                    source: curve.source,
                    role: format!("station/{}", edge.source),
                })
                .collect(),
        );
    }
    profiles.push(last.clone());
    origins.push(end.clone());
    Solid::rust_loft_profiles_named(&profiles, feature, &origins, ruled, policy)
        .map_err(|e| error(Some(feature), e))
}

/// Intersect piecewise-linear guides with every section plane. Inserting a
/// station at each bend makes each selected corner follow its rail exactly.
pub(super) fn rails(
    sections: &[Section],
    paths: &[Path],
    feature: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let fail = |s: &str| error(Some(feature), s);
    let tol = policy.linear_tolerance_mm;
    let frame = sections[0].0.frame;
    let normal = frame.normal();
    let height = |p| dot(relative(p, frame.origin), normal);
    let sign = height(sections.last().unwrap().0.frame.origin).signum();
    let z = |p| height(p) * sign;
    let n = sections[0].0.outer.len();
    let mut rings = vec![];
    let mut levels = vec![];
    for (profile, _) in sections {
        let h = z(profile.frame.origin);
        if levels.last().is_some_and(|prev: &f64| h - *prev <= tol) || profile.outer.len() != n {
            return Err(fail(
                "Rails need matching polygons on ordered parallel planes",
            ));
        }
        let mut ring = vec![];
        for edge in &profile.outer {
            let CurvedEdge2d::Line { a, .. } = edge else {
                return Err(fail("Rails need polygon sections"));
            };
            let p = profile.frame.point(*a);
            if (z(p) - h).abs() > tol {
                return Err(fail("Rail sections must be parallel"));
            }
            ring.push(p);
        }
        rings.push(ring);
        levels.push(h);
    }
    let at = |points: &[Point], h: f64| {
        let i = points
            .partition_point(|p| z(*p) < h)
            .clamp(1, points.len() - 1);
        let (a, b) = (points[i - 1], points[i]);
        let t = (h - z(a)) / (z(b) - z(a));
        std::array::from_fn(|k| a[k] + t * (b[k] - a[k]))
    };
    let mut stations = levels.clone();
    let mut by_corner = BTreeMap::new();
    for (i, path) in paths.iter().enumerate() {
        let bad = |s: &str| error(Some(feature), format!("Rail {}: {s}", i + 1));
        let Path::Lines(points, _) = path else {
            return Err(bad(
                "use straight connected segments for a boundary rail or an arc as a centerline",
            ));
        };
        if points.len() < 2
            || z(points[0]).abs() > tol
            || (z(*points.last().unwrap()) - levels.last().unwrap()).abs() > tol
            || points.windows(2).any(|p| z(p[1]) - z(p[0]) <= tol)
        {
            return Err(bad(
                "start on the first section and advance to the final section",
            ));
        }
        let matches = |a, b| {
            let v = relative(a, b);
            dot(v, v) <= tol * tol
        };
        let corner = rings[0]
            .iter()
            .position(|&p| matches(p, points[0]))
            .ok_or_else(|| bad("start at a section corner"))?;
        if by_corner.insert(corner, points).is_some() {
            return Err(bad("another rail controls this corner"));
        }
        for (j, (ring, &h)) in rings.iter().zip(&levels).enumerate() {
            if !matches(ring[corner], at(points, h)) {
                return Err(bad(&format!(
                    "misses the corresponding corner of section {}. Check the seam.",
                    j + 1
                )));
            }
        }
        stations.extend(points.iter().copied().map(z));
    }
    stations.sort_by(f64::total_cmp);
    stations.dedup_by(|a, b| (*a - *b).abs() <= tol);
    if stations.len() > 16 {
        return Err(fail("Use at most 16 distinct section and rail bend levels"));
    }
    let mut profiles = vec![];
    let mut origins = vec![];
    for (k, h) in stations.into_iter().enumerate() {
        if let Some(i) = levels.iter().position(|v| (v - h).abs() <= tol) {
            profiles.push(sections[i].0.clone());
            origins.push(sections[i].1.clone());
            continue;
        }
        let i = levels.partition_point(|&v| v < h);
        let plane = PlaneFrame {
            origin: std::array::from_fn(|j| frame.origin[j] + h * sign * normal[j]),
            ..frame
        };
        let mut vertices = vec![];
        for (corner, (&from, &to)) in rings[i - 1].iter().zip(&rings[i]).enumerate() {
            let p = match by_corner.get(&corner) {
                Some(points) => at(points, h),
                None => at(&[from, to], h),
            };
            let delta = relative(p, plane.origin);
            vertices.push([dot(delta, plane.u), dot(delta, plane.v)]);
        }
        let outer = vertices
            .iter()
            .zip(vertices.iter().cycle().skip(1))
            .map(|(&a, &b)| CurvedEdge2d::Line { a, b })
            .collect();
        profiles.push(CurvedProfile {
            frame: plane,
            outer,
            holes: vec![],
        });
        origins.push(
            (0..n)
                .map(|j| Origin {
                    source: feature,
                    role: format!("rail.station.{k}.{j}"),
                })
                .collect(),
        );
    }
    Solid::rust_loft_ruled_polygons_named(&profiles, feature, &origins, policy).map_err(|e| {
        error(
            Some(feature),
            format!("Check rail crossings and corresponding section corners: {e}"),
        )
    })
}

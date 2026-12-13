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

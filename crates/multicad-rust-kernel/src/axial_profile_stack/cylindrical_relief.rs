//! Periodic cylindrical chart. A horizontal sketch segment becomes a circular
//! arc and a vertical one a generator. Shared analytic edges close each step.
use super::{builder::Builder, *};
use multicad_precision::PortableMath as _;
use std::f64::consts::{FRAC_PI_2, TAU};

fn levels(mut v: Vec<f64>, minimum: f64) -> Result<Vec<f64>, Error> {
    v.sort_by(f64::total_cmp);
    v.dedup();
    if v.windows(2).any(|p| p[1] - p[0] < minimum) {
        return Err(Error::Invalid);
    }
    Ok(v)
}
fn segments(ring: &[Point2]) -> impl Iterator<Item = (Point2, Point2)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}
fn check(ring: &[Point2]) -> Result<(), Error> {
    if ring.len() > 128 {
        return Err(Error::Limit);
    }
    if ring.len() < 4 || !ring.iter().flatten().copied().all(valid_coordinate) {
        return Err(Error::Invalid);
    }
    // Intersection and backtracking tests below assume axis-aligned segments.
    for (a, b) in segments(ring) {
        if a == b {
            return Err(Error::Invalid);
        }
        if a[0] != b[0] && a[1] != b[1] {
            return Err(Error::Unsupported);
        }
    }
    for (i, (a, b)) in segments(ring).enumerate() {
        for (j, (c, d)) in segments(ring).enumerate().skip(i + 1) {
            if j == i + 1 || (i == 0 && j + 1 == ring.len()) {
                let incoming = if j == i + 1 { a } else { c };
                let outgoing = if j == i + 1 { d } else { b };
                let joint = if j == i + 1 { b } else { a };
                if (0..2).any(|k| (incoming[k] - joint[k]) * (outgoing[k] - joint[k]) > 0.) {
                    return Err(Error::Invalid);
                }
            } else if (0..2)
                .all(|k| a[k].min(b[k]) <= c[k].max(d[k]) && c[k].min(d[k]) <= a[k].max(b[k]))
            {
                return Err(Error::Invalid);
            }
        }
    }
    Ok(())
}

impl ProfileStack {
    /// The profile's bounding box is centered at (angle, height/2 + shift).
    /// Its horizontal coordinates measure developed length on the original radius.
    #[allow(clippy::too_many_arguments)]
    pub fn cylindrical_relief(
        radius: f64,
        height: f64,
        ring: &[Point2],
        angle: f64,
        shift: f64,
        depth: f64,
        tolerance_mm: f64,
        minimum: f64,
    ) -> Result<Self, Error> {
        check(ring)?;
        let offset = radius + depth;
        if ![radius, height, offset, depth, shift, minimum]
            .into_iter()
            .all(valid_coordinate)
            || !angle.is_finite()
            || !tolerance_mm.is_finite()
            || tolerance_mm < 0.
            || minimum <= tolerance_mm
            || radius.min(offset).min(depth.abs()).min(height) < minimum
        {
            return Err(Error::Invalid);
        }
        // A cell must be wider than the rounding error of both charts.
        // In particular a tiny step on large stock must not alias a stock vertex.
        let range = ring
            .iter()
            .flatten()
            .fold(radius.max(offset).max(height), |m, x| m.max(x.abs()));
        let minimum = minimum.max(64. * f64::EPSILON * range);
        if depth.abs() < minimum || radius.min(offset) < minimum {
            return Err(Error::Invalid);
        }
        let mut xs = levels(ring.iter().map(|p| p[0]).collect(), minimum)?;
        let mut zs = levels(ring.iter().map(|p| p[1]).collect(), minimum)?;
        let xmid = xs[0].midpoint(*xs.last().unwrap());
        let delta = height / 2. + shift - zs[0].midpoint(*zs.last().unwrap());
        if *xs.last().unwrap() - xs[0] > TAU * radius - minimum
            || zs[0] + delta < minimum
            || *zs.last().unwrap() + delta > height - minimum
        {
            return Err(Error::Unsupported);
        }
        xs.push(xs[0] + TAU * radius);
        let mut cuts = Vec::new();
        for p in xs.windows(2) {
            let span = p[1] - p[0];
            let steps = (span / (FRAC_PI_2 * radius)).ceil().max(1.) as usize;
            cuts.extend((0..steps).map(|k| p[0] + span * k as f64 / steps as f64));
        }
        let count = cuts.len();
        if count * (zs.len() + 1) > 4096 {
            return Err(Error::Limit);
        }
        cuts.push(xs[0] + TAU * radius);
        let sweeps = cuts
            .windows(2)
            .map(|p| (p[1] - p[0]) / radius)
            .collect::<Vec<_>>();
        if sweeps
            .iter()
            .any(|&s| s * radius.min(offset) < minimum || s < 1e-10)
        {
            return Err(Error::Invalid);
        }
        let dirs: Vec<_> = cuts[..count]
            .iter()
            .map(|x| {
                let (s, c) = (angle.rem_euclid(TAU) + (x - xmid) / radius).portable_sin_cos();
                [c, s]
            })
            .collect();
        let point = |i: usize, r: f64, z: f64| [r * dirs[i][0], r * dirs[i][1], z];
        let arc = |radius_mm, z, sweep_rad| Curve::Arc {
            center_mm: [0., 0., z],
            radius_mm,
            sweep_rad,
        };
        let mut b = Builder::new();
        for (z, sign, source) in [(0., -1., 0), (height, 1., 1)] {
            let indices = (0..count).map(|k| if sign < 0. { (count - k) % count } else { k });
            let points = indices
                .clone()
                .map(|i| point(i, radius, z))
                .collect::<Vec<_>>();
            let curves = indices
                .map(|i| {
                    arc(
                        radius,
                        z,
                        sign * sweeps[if sign < 0. {
                            (i + count - 1) % count
                        } else {
                            i
                        }],
                    )
                })
                .collect::<Vec<_>>();
            b.face(
                &points,
                &curves,
                Support::Plane {
                    normal: [0., 0., sign],
                },
                [0., 0., z],
                PI * radius * radius,
                source,
            );
        }
        let mut previous = vec![radius; count];
        let mut volume = PI * radius * radius * height;
        zs.insert(0, -delta);
        zs.push(height - delta);
        for (row, pair) in zs.windows(2).enumerate() {
            let z = pair[0].midpoint(pair[1]);
            let (low, high) = (
                if row == 0 { 0. } else { pair[0] + delta },
                if row == zs.len() - 2 {
                    height
                } else {
                    pair[1] + delta
                },
            );
            let values = cuts
                .windows(2)
                .map(|w| {
                    let x = w[0].midpoint(w[1]);
                    let inside = segments(ring)
                        .filter(|(a, b)| (a[1] > z) != (b[1] > z) && a[0] > x)
                        .count()
                        % 2
                        == 1;
                    if inside { offset } else { radius }
                })
                .collect::<Vec<_>>();
            for (i, &r) in values.iter().enumerate() {
                let j = (i + 1) % count;
                let sweep = sweeps[i];
                let mid = low.midpoint(high);
                let center = [
                    r * (dirs[j][1] - dirs[i][1]) / sweep,
                    r * (dirs[i][0] - dirs[j][0]) / sweep,
                    mid,
                ];
                b.face(
                    &[
                        point(i, r, low),
                        point(j, r, low),
                        point(j, r, high),
                        point(i, r, high),
                    ],
                    &[
                        arc(r, low, sweep),
                        Curve::Line,
                        arc(r, high, -sweep),
                        Curve::Line,
                    ],
                    Support::Cylinder {
                        center_mm: [0.; 2],
                        radius_mm: r,
                    },
                    center,
                    r * sweep * (high - low),
                    if r == radius { 2 } else { 3 },
                );
                if r != radius {
                    volume += sweep * (r - radius) * (r + radius) * (high - low) / 2.;
                }
                let a = values[(i + count - 1) % count];
                if a != r {
                    let [c, s] = dirs[i];
                    let sign = (r - a).signum();
                    b.face(
                        &[
                            point(i, a, low),
                            point(i, r, low),
                            point(i, r, high),
                            point(i, a, high),
                        ],
                        &[Curve::Line; 4],
                        Support::Plane {
                            normal: [sign * s, -sign * c, 0.],
                        },
                        point(i, a.midpoint(r), mid),
                        (r - a).abs() * (high - low),
                        4,
                    );
                }
                let a = previous[i];
                if a != r {
                    let factor = 2. * (a * a + a * r + r * r) / (3. * (a + r) * r);
                    b.face(
                        &[
                            point(i, a, low),
                            point(j, a, low),
                            point(j, r, low),
                            point(i, r, low),
                        ],
                        &[
                            arc(a, low, sweep),
                            Curve::Line,
                            arc(r, low, -sweep),
                            Curve::Line,
                        ],
                        Support::Plane {
                            normal: [0., 0., (a - r).signum()],
                        },
                        [factor * center[0], factor * center[1], low],
                        (a - r).abs() * (a + r) * sweep / 2.,
                        5,
                    );
                }
            }
            previous = values;
        }
        let mut bounds = [[-radius, -radius, 0.], [radius, radius, height]];
        if depth > 0. {
            for p in &b.vertices {
                for i in [0, 1] {
                    bounds[0][i] = bounds[0][i].min(p[i]);
                    bounds[1][i] = bounds[1][i].max(p[i]);
                }
            }
            for e in &b.edges {
                if let Curve::Arc {
                    radius_mm,
                    sweep_rad,
                    ..
                } = e.curve
                    && radius_mm == offset
                {
                    let [x, y, _] = b.vertices[e.vertices[0]];
                    let start = y.portable_atan2(x);
                    for (n, (side, axis)) in
                        [(1, 0), (1, 1), (0, 0), (0, 1)].into_iter().enumerate()
                    {
                        if ((n as f64 * FRAC_PI_2 - start) * sweep_rad.signum()).rem_euclid(TAU)
                            <= sweep_rad.abs()
                        {
                            bounds[side][axis] = if side == 1 { offset } else { -offset };
                        }
                    }
                }
            }
        }
        Ok(Self {
            tolerance_mm,
            bounds,
            volume,
            vertices: b.vertices,
            edges: b.edges,
            faces: b.faces,
            blind_counterbore: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_signs_close_across_seam_and_keep_developed_area() {
        let l = [[0., 0.], [8., 0.], [8., 4.], [4., 4.], [4., 8.], [0., 8.]];
        for d in [1.5, -1.5, 0.001, -0.001] {
            let s =
                ProfileStack::cylindrical_relief(10., 20., &l, 0.15, 1., d, 1e-7, 1e-5).unwrap();
            assert!((s.volume_mm3() - (2000. * PI + 48. * (d + d * d / 20.))).abs() < 1e-8);
            let mut incidence = vec![[0, 0]; s.edges.len()];
            for f in &s.faces {
                for e in &f.boundary {
                    incidence[e.edge][usize::from(e.forward)] += 1;
                }
            }
            assert!(incidence.iter().all(|n| *n == [1, 1]));
            let mesh = crate::display::axial_profile_stack(
                &s,
                crate::display::Tessellation {
                    deflection: 0.02,
                    angle: 0.3,
                    triangle_limit: 100000,
                },
            )
            .unwrap();
            let mut uses = std::collections::BTreeMap::new();
            for t in mesh.indices.as_chunks::<3>().0 {
                for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                    assert_ne!(a, b);
                    *uses.entry((a, b)).or_insert(0) += 1;
                }
            }
            assert!(
                uses.iter()
                    .all(|(&(a, b), &n)| n == 1 && uses.get(&(b, a)) == Some(&1))
            );
        }
        let sloped = [[0., 0.], [5., 0.], [4., 5.], [0., 5.]];
        assert_eq!(
            ProfileStack::cylindrical_relief(10., 20., &sloped, 0., 0., 1., 1e-7, 1e-5),
            Err(Error::Unsupported)
        );
        for (shift, d) in [(0., 0.), (0., -11.), (8., 1.)] {
            assert!(
                ProfileStack::cylindrical_relief(10., 20., &l, 0., shift, d, 1e-7, 1e-5).is_err()
            );
        }
    }
}

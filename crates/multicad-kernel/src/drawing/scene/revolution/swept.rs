//! A signed sweep of a polygonal meridian, including steps, voids and
//! profiles that cross a given level more than once.
use super::*;
use multicad_rust_kernel::revolution::Revolution as Geometry;
use std::f64::consts::{FRAC_PI_2, PI};

pub(super) struct Swept {
    origin: P3,
    axes: [P3; 3],
    bounds: [P3; 2],
    rings: Vec<Vec<P2>>,
    angle: f64,
    /// Inward normals of the two radial end planes, in local XY.
    caps: Option<[P2; 2]>,
    epsilon: f64,
}

fn edges(ring: &[P2]) -> impl Iterator<Item = (P2, P2)> + '_ {
    ring.iter()
        .copied()
        .zip(ring.iter().copied().cycle().skip(1))
}

impl Swept {
    pub(super) fn new(geometry: &Geometry, origin: P3, axes: [P3; 3]) -> Self {
        let bounds = [-1., 1.].map(|sign| {
            std::array::from_fn(|i| {
                origin[i] + sign * geometry.support(axes.map(|axis| sign * axis[i]))
            })
        });
        let angle = geometry.angle_rad();
        let caps = (!geometry.is_full()).then(|| {
            let sign = angle.signum();
            let (sin, cos) = angle.abs().portable_sin_cos();
            [[0., sign], [sin, -sign * cos]]
        });
        let scale = geometry.rings()[0]
            .iter()
            .flatten()
            .map(|x| x.abs())
            .fold(1., f64::max);
        Self {
            origin,
            axes,
            bounds,
            rings: geometry.rings().to_vec(),
            angle,
            caps,
            epsilon: scale * ANGULAR_TOLERANCE,
        }
    }

    /// The meridian's radial parity includes holes. Axis segments for a
    /// full turn lie in the interior, unlike a radial cap or a swept edge.
    fn inside(&self, [x, y, z]: P3) -> bool {
        if let Some(caps) = self.caps {
            let [a, b] = caps.map(|[u, v]| u.mul_add(x, v * y) > self.epsilon);
            let within = if self.angle.abs() <= PI {
                a && b
            } else {
                a || b
            };
            if !within {
                return false;
            }
        }
        let r = x.portable_hypot(y);
        let mut inside = false;
        for ([r0, z0], [r1, z1]) in self.rings.iter().flat_map(|ring| edges(ring)) {
            if r0 == 0. && r1 == 0. {
                continue;
            }
            let (dr, dz) = (r1 - r0, z1 - z0);
            let cross = dr.mul_add(z - z0, -dz * (r - r0));
            if cross.abs() <= self.epsilon * dr.abs().max(dz.abs())
                && r >= r0.min(r1) - self.epsilon
                && r <= r0.max(r1) + self.epsilon
                && z >= z0.min(z1) - self.epsilon
                && z <= z0.max(z1) + self.epsilon
            {
                return false;
            }
            if (z0 > z) != (z1 > z) && (cross > 0.) == (dz > 0.) {
                inside = !inside;
            }
        }
        inside
    }

    fn intervals(&self, start: P3, direction: P3) -> Vec<P2> {
        // Work over a finite chord so a remote view origin does not enter
        // the squared terms of the cone intersection.
        let mut range = [f64::NEG_INFINITY, f64::INFINITY];
        for i in 0..3 {
            if !clip(
                &mut range,
                start[i],
                direction[i],
                [self.bounds[0][i], self.bounds[1][i]],
            ) {
                return vec![];
            }
        }
        let [lo, hi] = range;
        if !lo.is_finite() || !hi.is_finite() {
            return vec![];
        }
        let begin = std::array::from_fn(|i| direction[i].mul_add(lo, start[i]) - self.origin[i]);
        let base = self.axes.map(|axis| dot3(axis, begin));
        let delta = self.axes.map(|axis| dot3(axis, direction) * (hi - lo));
        let mut stops = vec![0., 1.];
        let mut stop = |t: f64| {
            if t > 0. && t < 1. {
                stops.push(t)
            }
        };
        if let Some(caps) = self.caps {
            for [u, v] in caps {
                let rate = u.mul_add(delta[0], v * delta[1]);
                if rate != 0. {
                    stop(-u.mul_add(base[0], v * base[1]) / rate);
                }
            }
        }
        for ([r0, z0], [r1, z1]) in self.rings.iter().flat_map(|ring| edges(ring)) {
            let (dr, dz) = (r1 - r0, z1 - z0);
            if dz == 0. {
                if delta[2] != 0. {
                    stop((z0 - base[2]) / delta[2]);
                }
                continue;
            }
            if r0 == 0. && r1 == 0. {
                continue;
            }
            let mut section = [0., 1.];
            if !clip(&mut section, base[2], delta[2], [z0.min(z1), z0.max(z1)]) {
                continue;
            }
            // x² + y² = r(z)², restricted to this edge's axial span.
            // Include the ends explicitly for roots shared by two faces.
            let [a, b] = section;
            stop(a);
            stop(b);
            let p: P3 = std::array::from_fn(|i| delta[i].mul_add(a, base[i]));
            let d = scaled(delta, b - a);
            let radius = dr.mul_add((p[2] - z0) / dz, r0);
            let growth = dr * (d[2] / dz);
            quadratic_roots(
                d[0].mul_add(d[0], d[1] * d[1]) - growth * growth,
                2. * (p[0].mul_add(d[0], p[1] * d[1]) - radius * growth),
                p[0].mul_add(p[0], p[1] * p[1]) - radius * radius,
                |t| {
                    if (0.0..=1.0).contains(&t) {
                        stop((b - a).mul_add(t, a))
                    }
                },
            );
        }
        // Every possible material transition is now a stop. A single
        // interior point resolves the exact side of each open interval.
        stops.sort_unstable_by(f64::total_cmp);
        stops.dedup();
        let mut result = Vec::new();
        for pair in stops.windows(2) {
            let mid = pair[0].midpoint(pair[1]);
            if self.inside(std::array::from_fn(|i| delta[i].mul_add(mid, base[i]))) {
                result.push([pair[0], pair[1]].map(|t| (hi - lo).mul_add(t, lo)));
            }
        }
        merge(result, 0.)
    }

    fn lift(&self, z: f64) -> Lift {
        Lift {
            origin: add(self.origin, scaled(self.axes[2], z)),
            x: self.axes[0],
            y: self.axes[1],
        }
    }

    fn segment(&self, a: P2, b: P2, angle: f64, kind: Kind) -> Candidate {
        let (sin, cos) = angle.portable_sin_cos();
        let [p, q] = [a, b].map(|[r, z]| self.lift(z).point([r * cos, r * sin]));
        Candidate {
            kind,
            path: Arc::new(Segment(p, q)),
        }
    }

    fn fraction(&self, angle: f64) -> f64 {
        (angle * self.angle.signum()).rem_euclid(TAU) / TAU
    }
}

impl Member for Swept {
    fn bounds(&self) -> [P3; 2] {
        self.bounds
    }

    fn candidates(&self, _: f64) -> Result<Vec<Candidate>, GeometryError> {
        let [u, v, w] = self.axes.map(|axis| axis[2]);
        let radial = u.portable_hypot(v);
        let phase = v.portable_atan2(u);
        let end = self.angle.abs() / TAU;
        let straight = w.abs() <= ANGULAR_TOLERANCE;
        let mut seams = vec![0., end];
        // An edge-on circle reverses its paper direction at the radial
        // extrema. Keep each straight projection monotone.
        if straight {
            for angle in [phase - FRAC_PI_2, phase + FRAC_PI_2] {
                let t = self.fraction(angle);
                if t > ANGULAR_TOLERANCE && t < end - ANGULAR_TOLERANCE {
                    seams.push(t);
                }
            }
        } else if self.caps.is_none() {
            seams.push(0.5);
        }
        seams.sort_unstable_by(f64::total_cmp);
        let mut output = vec![];
        for ring in &self.rings {
            for (i, (a, b)) in edges(ring).enumerate() {
                let [r, z] = a;
                let [dr, dz] = [b[0] - r, b[1] - z];
                if r > 0. {
                    let [pr, pz] = ring[(i + ring.len() - 1) % ring.len()];
                    let cross = (r - pr).mul_add(dz, -(z - pz) * dr);
                    let kind = if cross.abs()
                        <= ANGULAR_TOLERANCE
                            * (r - pr).portable_hypot(z - pz)
                            * dr.portable_hypot(dz)
                    {
                        Kind::Smooth
                    } else {
                        Kind::Edge
                    };
                    for pair in seams.windows(2) {
                        output.push(Candidate {
                            kind,
                            path: Arc::new(ProfilePath {
                                edge: Edge::Planar(normal_sweep::Edge::Circle {
                                    center: [0.; 2],
                                    radius_mm: r,
                                    clockwise: self.angle < 0.,
                                }),
                                range: [pair[0], pair[1]],
                                lift: self.lift(z),
                                straight,
                            }),
                        });
                    }
                }
                if r == 0. && b[0] == 0. {
                    if self.caps.is_some() && self.angle.abs() != PI {
                        output.push(self.segment(a, b, 0., Kind::Edge));
                    }
                    continue;
                }
                if self.caps.is_some() {
                    for angle in [0., self.angle] {
                        output.push(self.segment(a, b, angle, Kind::Edge));
                    }
                }
                if radial <= ANGULAR_TOLERANCE || dz == 0. {
                    continue;
                }
                let crossing = dr * w / (dz * radial);
                if crossing.abs() >= 1. {
                    continue;
                }
                let offset = crossing.portable_acos();
                for angle in [phase - offset, phase + offset] {
                    let t = self.fraction(angle);
                    if self.caps.is_none() || (t > ANGULAR_TOLERANCE && t < end - ANGULAR_TOLERANCE)
                    {
                        output.push(self.segment(a, b, angle, Kind::Outline));
                    }
                }
            }
        }
        Ok(output)
    }

    fn sight(&self, [x, y]: P2) -> Result<Vec<P2>, GeometryError> {
        Ok(self.intervals([x, y, 0.], [0., 0., 1.]))
    }

    fn line(&self, start: P3, direction: P3) -> Option<Result<Vec<P2>, GeometryError>> {
        Some(Ok(self.intervals(start, direction)))
    }

    fn section(&self, _: f64, _: f64) -> Result<Vec<Loop>, GeometryError> {
        Err(unsupported(
            "Scene projection of revolutions requires an uncut view",
        ))
    }
}

#[cfg(test)]
mod tests;

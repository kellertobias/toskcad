//! A round branch (tube or bar) fitted to the outside of a receiving member
//! whose section is a rounded rectangle: the cope of a weldment branch onto
//! rounded-corner RHS/SHS, including branches that reach the corner arcs or
//! point toward a corner.
//!
//! The receiving outside, grown by the gap, is an infinite convex prism
//! along the unit axis `b`: four flat faces and four quarter cylinders of
//! radius `R` about the corners of the inset rectangle, meeting tangentially
//! along eight seam lines parallel to `b`. The branch runs along the unit
//! axis `a` (not parallel to `b`). Every generator `o + rho e(theta) + t a`
//! of a branch wall must cross the prism transversally: projected along
//! `a`, the prism is a strip whose half width is the section's support
//! along `m = a x b`, and the branch disc lies strictly inside it. A convex
//! body is left once, so the kept branch is `t0(rho, theta) <= t <= length`
//! on every generator, with `t0` the exit parameter; the material between
//! the stock end and the exit lies inside the prism.
//!
//! The boundary keeps its actual supports: the branch walls, the square end
//! plane, and the grown outside as one face on its exact extrusion (the
//! section outline as a closed rational quadratic NURBS: straight flats and
//! quarter-circle corners). A seam whose outward normal faces along `a`
//! crosses a branch wall where the seam line meets that wall's cylinder (a
//! quadratic); the wall curve changes support there. On a flat the wall
//! curve is an exact ellipse arc; on a corner cylinder it is the
//! cylinder/cylinder quartic, carried as a C2 piecewise quintic Hermite
//! curve through exact points with their exact first and second
//! derivatives, whose sampled deviation from the quartic and from both
//! cylinders stays below 1/128 of the tolerance. The boundary
//! validates and integrates itself and must reproduce the volume
//! `int int (length - t0) rho drho dtheta`, integrated by Gauss rules on
//! pieces split wherever `t0` changes support.
use super::*;
use crate::geometry::authored_sweep::{AuthoredNaming, FaceName};
use brep::{Boundary, Edge, Face, Frame, Loop, NurbsCurve, Shell};
use std::f64::consts::{FRAC_1_SQRT_2, PI, TAU};

type P = [f64; 3];

/// The grown outside of a rounded-rectangle receiving member.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundedPrism {
    /// A point on the receiving axis: the centre of the section.
    pub center_mm: P,
    /// Direction of the receiving axis.
    pub axis: P,
    /// Section direction of the first half extent, across `axis`.
    pub x: P,
    /// Half extents along `x` and along `axis x x`, corners included.
    pub half_extents_mm: [f64; 2],
    pub corner_radius_mm: f64,
}

/// A round branch coped to a rounded-rectangle prism.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrismCopedTube {
    /// A point on the branch axis.
    pub origin_mm: P,
    /// Direction from the cope toward the square far end.
    pub axis: P,
    pub outer_radius_mm: f64,
    /// `None` for a solid round bar.
    pub inner_radius_mm: Option<f64>,
    /// Distance along `axis` from `origin_mm` to the square far end.
    pub length_mm: f64,
    pub envelope: RoundedPrism,
}

const SAMPLES: usize = 8;
const MAX_SEGMENTS: usize = 1 << 12;
/// Gauss-Legendre order of each volume panel.
const GAUSS: usize = 24;

fn dot(a: P, b: P) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: P, b: P) -> P {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn mix(a: P, s: f64, b: P) -> P {
    std::array::from_fn(|i| a[i] + s * b[i])
}
fn sub(a: P, b: P) -> P {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: P, s: f64) -> P {
    a.map(|x| x * s)
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P) -> Option<P> {
    let n = norm(a);
    (n.is_finite() && n > 0.).then(|| scale(a, 1. / n))
}

fn rejected(message: &str) -> GeometryError {
    error("cope", GeometryErrorKind::Unsupported, message)
}

fn invalid_result(message: &str) -> GeometryError {
    error("cope", GeometryErrorKind::InvalidResult, message)
}

/// Gauss-Legendre nodes and weights on `[-1, 1]`.
fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    (0..n)
        .map(|i| {
            let mut x = (PI * (i as f64 + 0.75) / (n as f64 + 0.5)).portable_cos();
            let mut derivative = 1.;
            for _ in 0..100 {
                let (mut p0, mut p1) = (1., x);
                for k in 2..=n {
                    let k = k as f64;
                    (p0, p1) = (p1, ((2. * k - 1.) * x * p1 - (k - 1.) * p0) / k);
                }
                derivative = n as f64 * (x * p1 - p0) / (x * x - 1.);
                let step = p1 / derivative;
                x -= step;
                if step.abs() <= 1e-16 {
                    break;
                }
            }
            (x, 2. / ((1. - x * x) * derivative * derivative))
        })
        .collect()
}

/// The receiving prism in its section chart. Patches run counterclockwise
/// about `b`: 0 the `+x` flat, 1 the `(+, +)` corner, 2 the `+y` flat, and
/// so on; seam `k` joins patch `k` to patch `k + 1`.
struct Prism {
    c: P,
    b: P,
    x: P,
    y: P,
    half: [f64; 2],
    inset: [f64; 2],
    r: f64,
    slack: f64,
}

/// Unit section directions of the flats and the signs of the corners.
const FLATS: [[f64; 2]; 4] = [[1., 0.], [0., 1.], [-1., 0.], [0., -1.]];
const CORNERS: [[f64; 2]; 4] = [[1., 1.], [-1., 1.], [-1., -1.], [1., -1.]];

impl Prism {
    fn section(&self, q: P) -> [f64; 2] {
        let d = sub(q, self.c);
        [dot(d, self.x), dot(d, self.y)]
    }

    fn world(&self, s: [f64; 2]) -> P {
        mix(mix(self.c, s[0], self.x), s[1], self.y)
    }

    fn lift(&self, s: [f64; 2]) -> P {
        mix(scale(self.x, s[0]), s[1], self.y)
    }

    fn corner_center(&self, patch: usize) -> [f64; 2] {
        let sign = CORNERS[patch / 2];
        [sign[0] * self.inset[0], sign[1] * self.inset[1]]
    }

    /// The flat's offset from the centre along its normal.
    fn flat_offset(&self, patch: usize) -> f64 {
        self.half[patch / 2 % 2]
    }

    /// Parameter where the section line `p + t d` leaves the support of
    /// `patch`, ignoring the patch's extent.
    fn leaves(&self, patch: usize, p: [f64; 2], d: [f64; 2]) -> Option<f64> {
        if patch.is_multiple_of(2) {
            let n = FLATS[patch / 2];
            let along = n[0] * d[0] + n[1] * d[1];
            (along > 0.).then(|| (self.flat_offset(patch) - n[0] * p[0] - n[1] * p[1]) / along)
        } else {
            let c = self.corner_center(patch);
            let q = [p[0] - c[0], p[1] - c[1]];
            let a = d[0] * d[0] + d[1] * d[1];
            let half_b = q[0] * d[0] + q[1] * d[1];
            let disc = half_b * half_b - a * (q[0] * q[0] + q[1] * q[1] - self.r * self.r);
            (disc >= 0.).then(|| (-half_b + disc.sqrt()) / a)
        }
    }

    /// Whether the section point lies on the extent of `patch`.
    fn covers(&self, patch: usize, s: [f64; 2]) -> bool {
        if patch.is_multiple_of(2) {
            let across = (patch / 2 + 1) % 2;
            s[across].abs() <= self.inset[across] + self.slack
        } else {
            let c = self.corner_center(patch);
            let sign = CORNERS[patch / 2];
            (s[0] - c[0]) * sign[0] >= -self.slack && (s[1] - c[1]) * sign[1] >= -self.slack
        }
    }

    /// Where the section line leaves the rounded rectangle, and on which
    /// patch.
    fn exit(&self, p: [f64; 2], d: [f64; 2]) -> Option<(f64, usize)> {
        (0..8)
            .filter_map(|patch| {
                let t = self.leaves(patch, p, d)?;
                self.covers(patch, [p[0] + t * d[0], p[1] + t * d[1]])
                    .then_some((t, patch))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    }

    /// Seam `k`: a point on it and its outward normal.
    fn seam(&self, k: usize) -> (P, P) {
        let flat = if k.is_multiple_of(2) { k } else { (k + 1) % 8 };
        let n = FLATS[flat / 2];
        let corner = self.corner_center(if k.is_multiple_of(2) { k + 1 } else { k });
        let s = [corner[0] + self.r * n[0], corner[1] + self.r * n[1]];
        (self.world(s), self.lift(n))
    }

    /// The whole grown outside: the section outline as an exact closed
    /// rational quadratic NURBS (each flat a straight span, each corner a
    /// quarter circle), extruded along the receiving axis. Its normal
    /// `curve' x b` points out of the prism.
    fn surface(&self, tolerance: f64) -> Result<Surface, GeometryError> {
        let [w, h] = self.half;
        let [iw, ih] = self.inset;
        let section = [
            [w, -ih],
            [w, 0.],
            [w, ih],
            [w, h],
            [iw, h],
            [0., h],
            [-iw, h],
            [-w, h],
            [-w, ih],
            [-w, 0.],
            [-w, -ih],
            [-w, -h],
            [-iw, -h],
            [0., -h],
            [iw, -h],
            [w, -h],
            [w, -ih],
        ];
        let points = section.iter().map(|&s| self.world(s)).collect();
        let weights = (0..section.len())
            .map(|k| if k % 4 == 3 { FRAC_1_SQRT_2 } else { 1. })
            .collect();
        let mut multiplicities = vec![2; 9];
        multiplicities[0] = 3;
        multiplicities[8] = 3;
        let outline = NurbsCurve::new(
            2,
            points,
            Some(weights),
            (0..9).map(f64::from).collect(),
            multiplicities,
        )
        .map_err(failure)?;
        Ok(Surface::Extrusion {
            curve: Curve::nurbs(outline, tolerance),
            direction: self.b,
        })
    }
}

/// The branch chart: generators of the wall at radius `rho` and angle
/// `theta`.
struct Chart {
    o: P,
    a: P,
    e1: P,
    e2: P,
    sin: f64,
    /// The branch direction in the section chart.
    d: [f64; 2],
    prism: Prism,
}

impl Chart {
    fn radial(&self, theta: f64) -> (P, P) {
        let (s, c) = theta.portable_sin_cos();
        (
            mix(scale(self.e1, c), s, self.e2),
            mix(scale(self.e1, -s), c, self.e2),
        )
    }

    fn theta(&self, q: P) -> f64 {
        let d = sub(q, self.o);
        dot(d, self.e2)
            .portable_atan2(dot(d, self.e1))
            .rem_euclid(TAU)
    }

    /// Exit parameter of a generator and the patch it leaves through.
    fn exit(&self, rho: f64, theta: f64) -> Option<(f64, usize)> {
        let p0 = mix(self.o, rho, self.radial(theta).0);
        self.prism.exit(self.prism.section(p0), self.d)
    }

    /// Deviation of a point from the wall at `rho` and from the corner
    /// cylinder of `patch`.
    fn residual(&self, patch: usize, rho: f64, point: P) -> f64 {
        let d = sub(point, self.o);
        let wall = (norm(mix(d, -dot(d, self.a), self.a)) - rho).abs();
        let s = self.prism.section(point);
        let c = self.prism.corner_center(patch);
        let corner = (((s[0] - c[0]).powi(2) + (s[1] - c[1]).powi(2)).sqrt() - self.prism.r).abs();
        wall.max(corner)
    }

    /// Where seam `k` crosses the wall cylinder at `rho`, as parameters
    /// along the seam from its point `s` (ascending), or `None` if it
    /// passes clear.
    fn crossings(&self, s: P, rho: f64, tolerance: f64) -> Result<Option<[f64; 2]>, GeometryError> {
        let d = sub(s, self.o);
        let d0 = mix(d, -dot(d, self.a), self.a);
        let bp = mix(self.prism.b, -dot(self.prism.b, self.a), self.a);
        let s2 = self.sin * self.sin;
        let k = dot(d0, bp);
        let distance2 = (dot(d0, d0) - k * k / s2).max(0.);
        let distance = distance2.sqrt();
        if (distance - rho).abs() <= 16. * tolerance {
            return Err(rejected(
                "A corner seam of the receiving member grazes the branch wall",
            ));
        }
        if distance > rho {
            return Ok(None);
        }
        let root = ((rho * rho - distance2) * s2).sqrt();
        Ok(Some([(-k - root) / s2, (-k + root) / s2]))
    }

    /// The exact ellipse where the wall at `rho` meets flat `patch`,
    /// parameterised as `theta - phase`.
    fn ellipse(&self, patch: usize, rho: f64) -> Curve {
        let n = self.prism.lift(FLATS[patch / 2]);
        let na = dot(n, self.a);
        let level = dot(n, self.prism.c) + self.prism.flat_offset(patch);
        let center = mix(self.o, (level - dot(n, self.o)) / na, self.a);
        let u = mix(scale(self.e1, rho), -rho * dot(n, self.e1) / na, self.a);
        let v = mix(scale(self.e2, rho), -rho * dot(n, self.e2) / na, self.a);
        let phase = 0.5 * (2. * dot(u, v)).portable_atan2(dot(u, u) - dot(v, v));
        let (s, c) = phase.portable_sin_cos();
        let major = mix(scale(u, c), s, v);
        let minor = mix(scale(u, -s), c, v);
        let (a, b) = (norm(major), norm(minor));
        let (x, y) = (scale(major, 1. / a), scale(minor, 1. / b));
        Curve::Ellipse {
            frame: Frame {
                origin: center,
                x,
                y,
                z: cross(x, y),
            },
            semiaxes: [a, b],
        }
    }

    /// The exit point on corner `patch` with its first and second theta
    /// derivatives. With `w = X - c` in the section chart and `X = s0 + t d`,
    /// `w.w = R^2` gives `t' = -(w.s0') / (w.d)` and
    /// `t'' = -(X'.X' + w.s0'') / (w.d)`.
    fn corner_jet(&self, patch: usize, rho: f64, theta: f64) -> Option<[P; 3]> {
        let (r, tangent) = self.radial(theta);
        let p0 = mix(self.o, rho, r);
        let (dp, ddp) = (scale(tangent, rho), scale(r, -rho));
        let prism = &self.prism;
        let s0 = prism.section(p0);
        let t = prism.leaves(patch, s0, self.d)?;
        let c = prism.corner_center(patch);
        let w = [s0[0] + t * self.d[0] - c[0], s0[1] + t * self.d[1] - c[1]];
        let flat = |v: P| [dot(v, prism.x), dot(v, prism.y)];
        let (ds, dds) = (flat(dp), flat(ddp));
        let wd = w[0] * self.d[0] + w[1] * self.d[1];
        let dt = -(w[0] * ds[0] + w[1] * ds[1]) / wd;
        let dx = [ds[0] + dt * self.d[0], ds[1] + dt * self.d[1]];
        let ddt = -(dx[0] * dx[0] + dx[1] * dx[1] + w[0] * dds[0] + w[1] * dds[1]) / wd;
        Some([
            mix(p0, t, self.a),
            mix(dp, dt, self.a),
            mix(ddp, ddt, self.a),
        ])
    }

    /// The wall curve at `rho` on corner `patch` over `[from, to]` as C2
    /// quintic Bezier pieces through exact points with their exact first
    /// and second derivatives.
    fn hermite(
        &self,
        patch: usize,
        rho: f64,
        [from, to]: [f64; 2],
        tolerance: f64,
    ) -> Result<NurbsCurve, GeometryError> {
        let span = to - from;
        let mut segments = ((span / (PI / 32.)).ceil() as usize).max(2);
        let exact = |theta: f64| {
            self.corner_jet(patch, rho, theta)
                .ok_or_else(|| invalid_result("A cope wall curve leaves its corner cylinder"))
        };
        loop {
            let h = span / segments as f64;
            let nodes = (0..=segments)
                .map(|k| exact(from + h * k as f64))
                .collect::<Result<Vec<_>, _>>()?;
            let mut points = Vec::with_capacity(5 * segments + 1);
            let mut worst: f64 = 0.;
            for k in 0..segments {
                let [[p0, d0, a0], [p1, d1, a1]] = [nodes[k], nodes[k + 1]];
                let control = [
                    p0,
                    mix(p0, h / 5., d0),
                    mix(mix(p0, 2. * h / 5., d0), h * h / 20., a0),
                    mix(mix(p1, -2. * h / 5., d1), h * h / 20., a1),
                    mix(p1, -h / 5., d1),
                    p1,
                ];
                if k == 0 {
                    points.push(p0);
                }
                points.extend_from_slice(&control[1..]);
                for j in 1..SAMPLES {
                    let u = j as f64 / SAMPLES as f64;
                    let v = 1. - u;
                    let w = [
                        v.powi(5),
                        5. * u * v.powi(4),
                        10. * u * u * v.powi(3),
                        10. * u.powi(3) * v * v,
                        5. * u.powi(4) * v,
                        u.powi(5),
                    ];
                    let bezier: P =
                        std::array::from_fn(|i| (0..6).map(|n| w[n] * control[n][i]).sum());
                    let point = exact(from + h * (k as f64 + u))?[0];
                    worst = worst
                        .max(norm(sub(bezier, point)))
                        .max(self.residual(patch, rho, bezier));
                }
            }
            if worst.is_finite() && worst <= tolerance / 128. {
                let distinct = (0..=segments).map(|k| from + h * k as f64).collect();
                let mut multiplicities = vec![5; segments + 1];
                multiplicities[0] = 6;
                multiplicities[segments] = 6;
                return NurbsCurve::new(5, points, None, distinct, multiplicities).map_err(failure);
            }
            segments *= 2;
            if segments > MAX_SEGMENTS {
                return Err(rejected(
                    "The cope meets a corner of the receiving member too close to tangency for an exact Rust boundary",
                ));
            }
        }
    }

    /// `int int (length - t0) rho drho dtheta` over the wall annulus, split
    /// where `t0` changes support.
    fn volume(&self, [inner, outer]: [f64; 2], length: f64, events: &[f64]) -> Option<f64> {
        let rule = gauss_legendre(GAUSS);
        let seams: Vec<P> = (0..8).map(|k| self.prism.seam(k).0).collect();
        let integrate = |[a, b]: [f64; 2], f: &mut dyn FnMut(f64) -> Option<f64>| {
            let (mid, half) = ((a + b) / 2., (b - a) / 2.);
            rule.iter()
                .map(|&(x, w)| f(mid + half * x).map(|y| w * half * y))
                .sum::<Option<f64>>()
        };
        let mut cuts = vec![0., PI, TAU];
        cuts.extend_from_slice(events);
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= 1e-15);
        let mut total = 0.;
        for pair in cuts.windows(2) {
            let panels = ((pair[1] - pair[0]) / (PI / 16.)).ceil().max(1.) as usize;
            let h = (pair[1] - pair[0]) / panels as f64;
            for panel in 0..panels {
                let from = pair[0] + h * panel as f64;
                total += integrate([from, from + h], &mut |theta| {
                    let (r, _) = self.radial(theta);
                    let plane = cross(self.a, r);
                    let mut radii = vec![inner, outer];
                    for &s in &seams {
                        let across = dot(self.prism.b, plane);
                        if across.abs() > 1e-12 {
                            let u = -dot(sub(s, self.o), plane) / across;
                            let rho = dot(sub(mix(s, u, self.prism.b), self.o), r);
                            if rho > inner && rho < outer {
                                radii.push(rho);
                            }
                        }
                    }
                    radii.sort_by(f64::total_cmp);
                    let mut sum = 0.;
                    for band in radii.windows(2) {
                        sum += integrate([band[0], band[1]], &mut |rho| {
                            self.exit(rho, theta).map(|(t, _)| (length - t) * rho)
                        })?;
                    }
                    Some(sum)
                })?;
            }
        }
        Some(total)
    }
}

/// A point where a wall ring crosses a seam of the prism.
#[derive(Clone, Copy)]
struct Event {
    ring: usize,
    theta: f64,
    vertex: usize,
}

impl Solid {
    /// The exact retained boundary of a round branch coped to the grown
    /// outside of a rounded-rectangle member; see the module notes.
    pub fn rust_coped_tube_on_rounded_prism(
        tube: &PrismCopedTube,
        names: &CopedTubeNames,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Self, GeometryError> {
        policy.validate()?;
        let tolerance = policy.linear_tolerance_mm;
        let PrismCopedTube {
            origin_mm: o,
            outer_radius_mm: outer,
            inner_radius_mm: inner,
            length_mm: length,
            envelope,
            ..
        } = *tube;
        policy.point(o)?;
        policy.point(envelope.center_mm)?;
        for value in [outer, length, envelope.corner_radius_mm]
            .into_iter()
            .chain(envelope.half_extents_mm)
        {
            policy.length(value)?;
        }
        if let Some(inner) = inner {
            policy.length(inner)?;
            policy.length(outer - inner)?;
        }
        if feature.is_nil() {
            return Err(input("A cope needs its feature"));
        }
        let (Some(a), Some(b)) = (unit(tube.axis), unit(envelope.axis)) else {
            return Err(input("A cope needs two axis directions"));
        };
        let x = unit(mix(envelope.x, -dot(envelope.x, b), b))
            .ok_or_else(|| input("A rounded prism needs a section direction across its axis"))?;
        let y = cross(b, x);
        let [w, h] = envelope.half_extents_mm;
        let r = envelope.corner_radius_mm;
        let inset = [w - r, h - r];
        for side in inset {
            policy.length(side).map_err(|_| {
                rejected("A rounded prism needs flat sides between its corner arcs")
            })?;
        }
        let cos = dot(a, b);
        let across = mix(b, -cos, a);
        let sin = norm(across);
        if sin.is_nan() || sin < 0.1 {
            return Err(rejected("The cope axes are too close to parallel"));
        }
        let e1 = scale(across, 1. / sin);
        let magnitude = o
            .into_iter()
            .chain(envelope.center_mm)
            .map(f64::abs)
            .fold(w.max(h).max(outer), f64::max);
        let prism = Prism {
            c: envelope.center_mm,
            b,
            x,
            y,
            half: [w, h],
            inset,
            r,
            slack: 64. * f64::EPSILON * magnitude,
        };
        let chart = Chart {
            o,
            a,
            e1,
            e2: cross(a, e1),
            sin,
            d: [dot(a, x), dot(a, y)],
            prism,
        };
        let prism = &chart.prism;
        // Projected along the branch, the prism is a strip of half width
        // `support` across `m`; the branch disc must lie inside it, clear of
        // the silhouette where the cope would be tangent.
        let m = scale(cross(a, b), 1. / sin);
        let support = dot(m, x).abs() * inset[0] + dot(m, y).abs() * inset[1] + r;
        let offset = dot(sub(o, prism.c), m).abs();
        if support - offset - outer <= 16. * tolerance {
            return Err(rejected(
                "The branch reaches past the side of the receiving member, where the cope would be tangent",
            ));
        }
        // Points inside both the branch and the prism lie within
        // `sqrt((r + Rp)^2 - delta^2) / sin` of the common perpendicular
        // along the branch axis, `Rp` the prism's circumradius.
        let w0 = sub(o, prism.c);
        let (aw, bw) = (dot(a, w0), dot(b, w0));
        let foot = (cos * bw - aw) / (sin * sin);
        let delta = norm(mix(mix(w0, foot, a), -((bw - cos * aw) / (sin * sin)), b));
        let circumradius = (inset[0] * inset[0] + inset[1] * inset[1]).sqrt() + r;
        let reach = ((outer + circumradius).powi(2) - delta * delta)
            .max(0.)
            .sqrt()
            / sin;
        policy.length(length - foot - reach).map_err(|_| {
            rejected("The coped branch is too short to keep its square end clear of the cope")
        })?;

        let rings: Vec<f64> = std::iter::once(outer).chain(inner).collect();
        let mut vertices: Vec<P> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let add = |edges: &mut Vec<Edge>, curve: Curve, ends: [usize; 2], vertices: &[P]| {
            let points = ends.map(|v| vertices[v]);
            edges.push(Edge::new(curve, ends, points, tolerance).map_err(failure)?);
            Ok::<_, GeometryError>(edges.len() - 1)
        };

        // Where the wall rings cross the seams that face the branch: the
        // ring curves change support there.
        let mut events: Vec<Event> = Vec::new();
        for k in 0..8 {
            let (s, n) = prism.seam(k);
            if dot(n, a) <= 0. {
                continue;
            }
            for (ring, &rho) in rings.iter().enumerate() {
                let Some(roots) = chart.crossings(s, rho, tolerance)? else {
                    continue;
                };
                for u in roots {
                    let point = mix(s, u, b);
                    let theta = chart.theta(point);
                    // The seam point is where its generator leaves the
                    // prism.
                    let (t, _) = chart.exit(rho, theta).ok_or_else(|| {
                        invalid_result("A cope generator misses the receiving member")
                    })?;
                    let generator = mix(mix(o, rho, chart.radial(theta).0), t, a);
                    if norm(sub(generator, point)) > tolerance / 16. {
                        return Err(invalid_result(
                            "A cope seam crossing is not where its generator leaves the receiving member",
                        ));
                    }
                    vertices.push(point);
                    events.push(Event {
                        ring,
                        theta,
                        vertex: vertices.len() - 1,
                    });
                }
            }
        }

        // Wall rings: pieces between consecutive events, each on one patch.
        let mut order: Vec<Vec<usize>> = vec![Vec::new(); rings.len()];
        for (index, event) in events.iter().enumerate() {
            order[event.ring].push(index);
        }
        let mut pieces: Vec<Vec<usize>> = Vec::with_capacity(rings.len());
        for (ring, &rho) in rings.iter().enumerate() {
            let list = &mut order[ring];
            list.sort_by(|&i, &j| events[i].theta.total_cmp(&events[j].theta));
            let spans: Vec<([usize; 2], [f64; 2])> = if list.is_empty() {
                let (t, _) = chart.exit(rho, 0.).ok_or_else(|| {
                    invalid_result("A cope generator misses the receiving member")
                })?;
                vertices.push(mix(mix(o, rho, e1), t, a));
                let v = vertices.len() - 1;
                vec![([v, v], [0., TAU])]
            } else {
                (0..list.len())
                    .map(|k| {
                        let [from, to] = [list[k], list[(k + 1) % list.len()]];
                        let start = events[from].theta;
                        let mut end = events[to].theta;
                        if end <= start {
                            end += TAU;
                        }
                        ([events[from].vertex, events[to].vertex], [start, end])
                    })
                    .collect()
            };
            let mut ring_pieces = Vec::with_capacity(spans.len());
            for (ends, range) in spans {
                let (_, patch) = chart.exit(rho, (range[0] + range[1]) / 2.).ok_or_else(|| {
                    invalid_result("A cope generator misses the receiving member")
                })?;
                let curve = if patch.is_multiple_of(2) {
                    chart.ellipse(patch, rho)
                } else {
                    Curve::nurbs(chart.hermite(patch, rho, range, tolerance)?, tolerance)
                };
                ring_pieces.push(add(&mut edges, curve, ends, &vertices)?);
            }
            pieces.push(ring_pieces);
        }

        // The square far end.
        let end = mix(o, length, a);
        let top_frame = Frame {
            origin: end,
            x: e1,
            y: chart.e2,
            z: a,
        };
        let mut circles = Vec::with_capacity(rings.len());
        for &radius in &rings {
            vertices.push(mix(end, radius, e1));
            let v = vertices.len() - 1;
            circles.push(add(
                &mut edges,
                Curve::Circle {
                    frame: top_frame,
                    radius,
                },
                [v, v],
                &vertices,
            )?);
        }

        let wall_frame = Frame {
            origin: o,
            x: e1,
            y: chart.e2,
            z: a,
        };
        let reversed = |uses: &[(usize, bool)]| -> Vec<(usize, bool)> {
            uses.iter().rev().map(|&(e, f)| (e, !f)).collect()
        };
        let mut faces = vec![Face {
            surface: Surface::Cylinder {
                frame: wall_frame,
                radius: outer,
            },
            same_sense: true,
            loops: vec![
                Loop {
                    uses: pieces[0].iter().map(|&e| (e, true)).collect(),
                    vertex: None,
                },
                Loop {
                    uses: vec![(circles[0], false)],
                    vertex: None,
                },
            ],
        }];
        let mut naming = vec![FaceName {
            origins: vec![names.outer.clone()],
            support: None,
            anchor: None,
        }];
        if let Some(inner) = inner {
            let forward: Vec<_> = pieces[1].iter().map(|&e| (e, true)).collect();
            faces.push(Face {
                surface: Surface::Cylinder {
                    frame: wall_frame,
                    radius: inner,
                },
                same_sense: false,
                loops: vec![
                    Loop {
                        uses: reversed(&forward),
                        vertex: None,
                    },
                    Loop {
                        uses: vec![(circles[1], true)],
                        vertex: None,
                    },
                ],
            });
            naming.push(FaceName {
                origins: vec![names.inner.clone()],
                support: None,
                anchor: None,
            });
        }
        let mut end_loops = vec![Loop {
            uses: vec![(circles[0], true)],
            vertex: None,
        }];
        if inner.is_some() {
            end_loops.push(Loop {
                uses: vec![(circles[1], false)],
                vertex: None,
            });
        }
        faces.push(Face {
            surface: Surface::Plane(top_frame),
            same_sense: true,
            loops: end_loops,
        });
        let cap = ReferenceFrame {
            origin_mm: end,
            u: e1,
            v: chart.e2,
        };
        naming.push(FaceName {
            origins: vec![names.end.clone()],
            support: Some(cap),
            anchor: Some(cap),
        });
        // One cope face on the whole grown outside: the outer ring against
        // the wall's direction, the inner ring along it.
        let mut cope_loops = vec![Loop {
            uses: reversed(&pieces[0].iter().map(|&e| (e, true)).collect::<Vec<_>>()),
            vertex: None,
        }];
        if inner.is_some() {
            cope_loops.push(Loop {
                uses: pieces[1].iter().map(|&e| (e, true)).collect(),
                vertex: None,
            });
        }
        faces.push(Face {
            surface: prism.surface(tolerance)?,
            same_sense: false,
            loops: cope_loops,
        });
        naming.push(FaceName {
            origins: vec![names.saddle.clone()],
            support: None,
            anchor: None,
        });
        let boundary = Boundary {
            vertices,
            edges,
            shells: vec![Shell {
                faces: (0..faces.len()).collect(),
                reversed: false,
            }],
            faces,
        };
        let solid = brep::Solid::new(boundary, tolerance, None).map_err(failure)?;
        let thetas: Vec<f64> = events.iter().map(|e| e.theta).collect();
        let expected = chart
            .volume([inner.unwrap_or(0.), outer], length, &thetas)
            .ok_or_else(|| invalid_result("A cope generator misses the receiving member"))?;
        if (solid.volume_mm3() - expected).abs() > solid.volume_error_mm3().max(1e-9 * expected) {
            return Err(invalid_result(
                "Rust coped branch boundary does not reproduce its integrated volume",
            ));
        }
        Self::from_retained_brep(
            solid,
            feature,
            Rc::new(AuthoredNaming { faces: naming }),
            policy,
        )
    }
}

#[cfg(test)]
mod tests;

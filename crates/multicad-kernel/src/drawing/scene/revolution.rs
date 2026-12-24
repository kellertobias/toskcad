//! Orthographic projection of straight-profile revolutions through their exact
//! circle rims, conical generators, and line-of-sight material intervals.
use super::paths::{Lift, ProfilePath, Segment, add, dot3, scaled};
use super::{profile::merge, *};
use multicad_precision::PortableMath as _;
use multicad_rust_kernel::{normal_sweep, spur_gear::Edge, step::supports_conical_revolution};
use std::f64::consts::TAU;

mod swept;

const ANGULAR_TOLERANCE: f64 = 64. * f64::EPSILON;

struct Revolution {
    origin: P3,
    axes: [P3; 3],
    stations: Vec<P2>,
    maximum_radius: f64,
}

pub(super) fn member(solid: &Solid, view: &View) -> Option<Box<dyn Member>> {
    let (body, frame) = solid.revolution_body()?;
    if solid.rust_cylindrical_blind_pocket_geometry().is_some() {
        return None;
    }
    let origin = view.point(frame.origin);
    let axes = [frame.u, frame.v, frame.normal()].map(|axis| view.vector(axis));
    if !supports_conical_revolution(&body.geometry, solid.geometry_policy().linear_tolerance_mm) {
        return Some(Box::new(swept::Swept::new(&body.geometry, origin, axes)));
    }
    let [ring] = body.geometry.rings() else {
        unreachable!("certified solid meridian")
    };
    let mut stations: Vec<_> = ring
        .iter()
        .copied()
        .filter(|&[r, z]| r > 0. || !ring.iter().any(|&[other, level]| level == z && other > 0.))
        .collect();
    stations.sort_unstable_by(|a, b| a[1].total_cmp(&b[1]));
    Some(Box::new(Revolution {
        origin,
        axes,
        maximum_radius: stations.iter().map(|p| p[0]).fold(0., f64::max),
        stations,
    }))
}

impl Revolution {
    fn axial_bounds(&self) -> P2 {
        [
            self.stations[0][1],
            self.stations.last().expect("profile top")[1],
        ]
    }

    fn place(&self, point: P3) -> P3 {
        std::array::from_fn(|i| {
            point[0] * self.axes[0][i]
                + point[1] * self.axes[1][i]
                + point[2] * self.axes[2][i]
                + self.origin[i]
        })
    }

    fn intervals(&self, start: P3, direction: P3) -> Vec<P2> {
        let local = self
            .axes
            .map(|axis| dot3(axis, add(start, scaled(self.origin, -1.))));
        let mut rate = self.axes.map(|axis| dot3(axis, direction));
        let maximum_rate = rate.into_iter().map(f64::abs).fold(0., f64::max);
        if maximum_rate == 0. {
            return Vec::new();
        }
        for component in &mut rate {
            if component.abs() <= maximum_rate * ANGULAR_TOLERANCE {
                *component = 0.;
            }
        }
        let axial = self.axial_bounds();
        if rate[2] == 0. && (local[2] <= axial[0] || local[2] >= axial[1]) {
            return Vec::new();
        }
        let radial = [-self.maximum_radius, self.maximum_radius];
        let mut range = [f64::NEG_INFINITY, f64::INFINITY];
        for (index, bounds) in [radial, radial, axial].into_iter().enumerate() {
            if !clip(&mut range, local[index], rate[index], bounds) {
                return Vec::new();
            }
        }
        let mut result = Vec::new();
        for pair in self.stations.windows(2) {
            let [[r0, z0], [r1, z1]] = [pair[0], pair[1]];
            let mut section = range;
            if !clip(&mut section, local[2], rate[2], [z0, z1]) {
                continue;
            }
            // Normalize to the finite band span before forming the quadratic.
            let [from, to] = section;
            let delta = to - from;
            let slope = (r1 - r0) / (z1 - z0);
            let initial = std::array::from_fn::<_, 3, _>(|i| rate[i].mul_add(from, local[i]));
            let x = [initial[0], rate[0] * delta];
            let y = [initial[1], rate[1] * delta];
            let radius = [slope.mul_add(initial[2] - z0, r0), slope * rate[2] * delta];
            for [start, finish] in radial_intervals(x, y, radius) {
                result.push([delta.mul_add(start, from), delta.mul_add(finish, from)]);
            }
        }
        merge(result, 0.)
    }

    fn rim(
        &self,
        level: f64,
        radius: f64,
        kind: Kind,
        view: P3,
        radial_view: f64,
    ) -> [Candidate; 2] {
        let [x, y] = if radial_view <= ANGULAR_TOLERANCE {
            [self.axes[0], self.axes[1]]
        } else {
            let [u, v] = [view[0] / radial_view, view[1] / radial_view];
            [
                add(scaled(self.axes[0], -v), scaled(self.axes[1], u)),
                add(scaled(self.axes[0], u), scaled(self.axes[1], v)),
            ]
        };
        let lift = Lift {
            origin: self.place([0., 0., level]),
            x,
            y,
        };
        [[0., 0.5], [0.5, 1.]].map(|range| Candidate {
            kind,
            path: Arc::new(ProfilePath {
                edge: Edge::Planar(normal_sweep::Edge::Circle {
                    center: [0.; 2],
                    radius_mm: radius,
                    clockwise: false,
                }),
                range,
                lift,
                straight: view[2].abs() <= 1e-9,
            }),
        })
    }
}

impl Member for Revolution {
    fn bounds(&self) -> [P3; 2] {
        [-1., 1.].map(|sign| {
            std::array::from_fn(|i| {
                let radial = self.axes[0][i].portable_hypot(self.axes[1][i]);
                self.origin[i]
                    + sign
                        * self
                            .stations
                            .iter()
                            .map(|&[r, z]| radial.mul_add(r, sign * self.axes[2][i] * z))
                            .fold(f64::NEG_INFINITY, f64::max)
            })
        })
    }

    fn candidates(&self, _: f64) -> Result<Vec<Candidate>, GeometryError> {
        let toward = self.axes.map(|axis| axis[2]);
        let radial_view = toward[0].portable_hypot(toward[1]);
        let mut output = Vec::new();
        for (i, &[radius, level]) in self.stations.iter().enumerate() {
            if radius > 0. {
                let kind = if i > 0 && i < self.stations.len() - 1 {
                    let [before, after] = [self.stations[i - 1], self.stations[i + 1]];
                    let slopes = [
                        (radius - before[0]) / (level - before[1]),
                        (after[0] - radius) / (after[1] - level),
                    ];
                    if (slopes[0] - slopes[1]).abs() <= ANGULAR_TOLERANCE * slopes[0].abs().max(1.)
                    {
                        Kind::Smooth
                    } else {
                        Kind::Edge
                    }
                } else {
                    Kind::Edge
                };
                output.extend(self.rim(level, radius, kind, toward, radial_view));
            }
        }
        if radial_view > ANGULAR_TOLERANCE {
            let phase = toward[1].portable_atan2(toward[0]);
            for pair in self.stations.windows(2) {
                let [[r0, z0], [r1, z1]] = [pair[0], pair[1]];
                // A conical band's normal is proportional to [cos a, sin a, -slope].
                let crossing = (r1 - r0) / (z1 - z0) * toward[2] / radial_view;
                if crossing.abs() >= 1. {
                    continue;
                }
                let offset = crossing.portable_acos();
                for angle in [phase - offset, phase + offset] {
                    let (sin, cos) = angle.rem_euclid(TAU).portable_sin_cos();
                    let [a, b] = [pair[0], pair[1]].map(|[r, z]| self.place([r * cos, r * sin, z]));
                    output.push(Candidate {
                        kind: Kind::Outline,
                        path: Arc::new(Segment(a, b)),
                    });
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
            "Scene projection of tapered revolutions requires an uncut view",
        ))
    }
}

fn clip(range: &mut P2, start: f64, rate: f64, bounds: P2) -> bool {
    if rate == 0. {
        return (bounds[0]..=bounds[1]).contains(&start);
    }
    let [a, b] = bounds.map(|bound| (bound - start) / rate);
    range[0] = range[0].max(a.min(b));
    range[1] = range[1].min(a.max(b));
    range[0] < range[1]
}

fn radial_intervals(x: P2, y: P2, r: P2) -> Vec<P2> {
    let product = |a: usize, b: usize| x[a].mul_add(x[b], y[a] * y[b]) - r[a] * r[b];
    let [a, b, c] = [product(1, 1), 2. * product(0, 1), product(0, 0)];
    let mut stops = vec![0., 1.];
    let stop = |t| {
        if 0. < t && t < 1. {
            stops.push(t);
        }
    };
    quadratic_roots(a, b, c, stop);
    stops.sort_unstable_by(f64::total_cmp);
    stops
        .windows(2)
        .filter_map(|pair| {
            let [from, to] = [pair[0], pair[1]];
            let t = from.midpoint(to);
            (to > from && a.mul_add(t, b).mul_add(t, c) < 0.).then_some([from, to])
        })
        .collect()
}

fn quadratic_roots(a: f64, b: f64, c: f64, mut stop: impl FnMut(f64)) {
    if a == 0. {
        if b != 0. {
            stop(-c / b);
        }
    } else {
        let discriminant = b.mul_add(b, -4. * a * c);
        if discriminant > 0. {
            let root = -0.5 * (b + discriminant.sqrt().copysign(b));
            stop(root / a);
            stop(c / root);
        } else if discriminant == 0. {
            stop(-0.5 * b / a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conical_sight_intersects_the_true_radius_at_each_station() {
        let solid = Revolution {
            origin: [40., 60., 8.],
            axes: [[1., 0., 0.], [0., 0., -1.], [0., 1., 0.]],
            stations: vec![[2., 0.], [4., 2.], [1., 5.]],
            maximum_radius: 4.,
        };
        let expected = 8_f64.sqrt();
        let intervals = solid.sight([41., 61.]).unwrap();
        let [[a, b]] = intervals.as_slice() else {
            panic!("expected one material span")
        };
        assert!((a - (8. - expected)).abs() < 1e-12);
        assert!((b - (8. + expected)).abs() < 1e-12);
        assert!(solid.sight([43., 61.]).unwrap().is_empty());
        assert!(solid.sight([40., 60.]).unwrap().is_empty());
        assert_eq!(solid.sight([40., 62.]).unwrap(), vec![[4., 12.]]);
        let outlines: Vec<_> = solid
            .candidates(0.01)
            .unwrap()
            .into_iter()
            .filter(|candidate| candidate.kind == Kind::Outline)
            .map(|candidate| [candidate.path.point(0.), candidate.path.point(1.)])
            .collect();
        assert_eq!(outlines.len(), 4);
        for (pair, radii) in outlines.as_chunks::<2>().0.iter().zip([[2., 4.], [4., 1.]]) {
            for sides in pair {
                for (&[x, _, z], radius) in sides.iter().zip(radii) {
                    assert!(((x - 40.).abs() - radius).abs() < 1e-12);
                    assert!((z - 8.).abs() < 1e-12);
                }
            }
        }
    }

    #[test]
    fn conical_skin_hides_the_same_witness_only_when_it_is_in_front() {
        use multicad_core::{document::EntityId, references::Origin};
        use multicad_rust_kernel::Rational;
        let policy = GeometryPolicy::default();
        let feature = EntityId::new();
        let solid = Solid::rust_revolve_circle_loft(
            PlaneFrame::default(),
            &[[2., 0.], [4., 2.], [1., 5.]],
            feature,
            &(0..3)
                .map(|station| Origin {
                    source: EntityId::new(),
                    role: format!("section {station}"),
                })
                .collect::<Vec<_>>(),
            false,
            policy,
        )
        .unwrap();
        let view = PlaneFrame {
            origin: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        };
        let options = DrawingProjection {
            frame: view,
            hidden_lines: true,
            ..Default::default()
        };
        for (projected_depth, expected) in [(6., VectorRole::Hidden), (-7., VectorRole::Visible)] {
            let witness = Solid::rust_box(
                2,
                [
                    Rational::new(10, 1).unwrap(),
                    Rational::new(1, 1).unwrap(),
                    Rational::new(1, 5).unwrap(),
                ],
                PlaneFrame {
                    origin: [-5., projected_depth, 1.9],
                    ..Default::default()
                },
                policy,
            )
            .unwrap();
            let vectors = project_drawing(
                &[
                    DrawingSolid {
                        solid: &solid,
                        hatch: None,
                    },
                    DrawingSolid {
                        solid: &witness,
                        hatch: None,
                    },
                ],
                options,
            )
            .unwrap();
            assert!(vectors.iter().any(|vector| {
                if vector.source_index != 1 || vector.role != expected {
                    return false;
                }
                let VectorCurve::Line { a: start, b: end } = vector.curve else {
                    return false;
                };
                [start[1], end[1]]
                    .into_iter()
                    .all(|y| (y - 1.9).abs() < 1e-8)
                    && start[0].min(end[0]) <= 0.
                    && start[0].max(end[0]) >= 0.
            }));
        }
        let (sin, cos) = 0.35_f64.portable_sin_cos();
        let oblique = View::new(PlaneFrame {
            v: [0., sin, cos],
            ..view
        });
        let member = member(&solid, &oblique).unwrap();
        let outlines: Vec<_> = member
            .candidates(0.01)
            .unwrap()
            .into_iter()
            .filter(|candidate| candidate.kind == Kind::Outline)
            .collect();
        assert_eq!(outlines.len(), 4);
        let fore = -cos;
        for (pair, (slope, first, last)) in outlines
            .as_chunks::<2>()
            .0
            .iter()
            .zip([(1., 0., 2.), (-1., 2., 5.)])
        {
            for candidate in pair {
                for (p, z) in [
                    (candidate.path.point(0.), first),
                    (candidate.path.point(1.), last),
                ] {
                    let y = sin.mul_add(p[1], fore * p[2]);
                    let actual_z = cos.mul_add(p[1], sin * p[2]);
                    let expected_radius = if z <= 2. { 2. + z } else { 6. - z };
                    assert!((actual_z - z).abs() < 1e-12);
                    assert!((p[0].portable_hypot(y) - expected_radius).abs() < 1e-12);
                    assert!((fore * y / expected_radius - slope * sin).abs() < 1e-12);
                }
            }
        }
    }
}

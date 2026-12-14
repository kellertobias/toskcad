//! Exact rectangular apertures on perpendicular cylinder sides and a guided
//! rational Bézier transition. Both parent shells and all four walls share
//! the same eight aperture edges and the same four longitudinal rails.
use super::*;
use crate::{CurvedEdge2d, CurvedProfile};
use multicad_core::{
    model::{
        Continuity,
        spatial::{Bend, Sketch},
    },
    sketch::cylinder::Cylinder,
};
use multicad_rust_kernel::brep::{
    self, Boundary, Curve, Edge, Face, Frame, Loop, NurbsCurve, NurbsSurface, Point, Shell, Surface,
};
type Uv = [f64; 2];

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: Point, k: f64) -> Point {
    a.map(|x| x * k)
}
fn len(a: Point) -> f64 {
    dot(a, a).sqrt()
}
fn ring(uses: Vec<(usize, bool)>) -> Loop {
    Loop { uses, vertex: None }
}
fn invalid(cause: brep::Error) -> GeometryError {
    error(
        "Cylinder loft",
        GeometryErrorKind::InvalidResult,
        format!(
            "The guided walls could not be sewn into a closed solid ({cause:?}). Check the arc and reduce the profile size."
        ),
    )
}
fn edge(
    b: &mut Boundary,
    curve: Curve,
    vertices: [usize; 2],
    tol: f64,
) -> Result<usize, GeometryError> {
    let id = b.edges.len();
    b.edges
        .push(Edge::new(curve, vertices, vertices.map(|i| b.vertices[i]), tol).map_err(invalid)?);
    Ok(id)
}

struct Rim {
    cyl: Cylinder,
    center: Point,
    mid: Uv,
    corners: [Uv; 4],
    reverse: bool,
    continuity: Continuity,
}
impl Rim {
    fn new(
        cyl: Cylinder,
        profile: &CurvedProfile,
        continuity: Continuity,
        tol: f64,
    ) -> Result<Self, GeometryError> {
        let bad = || {
            input(
                "Select a closed axis-aligned rectangle inside each cylindrical side, spanning less than half the circumference",
            )
        };
        if profile.outer.len() != 4 || !profile.holes.is_empty() {
            return Err(bad());
        }
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for (curve, next) in profile
            .outer
            .iter()
            .zip(profile.outer.iter().cycle().skip(1))
        {
            let (CurvedEdge2d::Line { a, b }, CurvedEdge2d::Line { a: q, .. }) = (curve, next)
            else {
                return Err(bad());
            };
            if !cyl.contains(*a)
                || (a[0] - b[0]).abs().min((a[1] - b[1]).abs()) > tol
                || (0..2).any(|i| (b[i] - q[i]).abs() > tol)
            {
                return Err(bad());
            }
            for i in 0..2 {
                lo[i] = lo[i].min(a[i]);
                hi[i] = hi[i].max(a[i]);
            }
        }
        let [l, d] = lo;
        let [r, t] = hi;
        if r - l <= tol
            || t - d <= tol
            || r - l >= std::f64::consts::PI * cyl.radius
            || t.max(-d) >= cyl.height * 0.5 - tol
        {
            return Err(bad());
        }
        let corners = [[l, d], [r, d], [r, t], [l, t]];
        if corners.iter().any(|p|!profile.outer.iter().any(|e|matches!(e,CurvedEdge2d::Line{a,..} if (a[0]-p[0]).abs()<=tol && (a[1]-p[1]).abs()<=tol))){return Err(bad())}
        let mid = [(l + r) / 2., (d + t) / 2.];
        let center = add(
            sub(cyl.frame.origin, mul(cyl.frame.n, cyl.radius)),
            mul(cyl.frame.v, mid[1]),
        );
        Ok(Self {
            cyl,
            center,
            mid,
            corners,
            reverse: false,
            continuity,
        })
    }
    fn radial(&self, p: Point) -> Point {
        let d = sub(p, self.center);
        sub(d, mul(self.cyl.frame.v, dot(d, self.cyl.frame.v)))
    }
    fn frame(&self, z: f64) -> Frame {
        let f = self.cyl.frame;
        Frame {
            origin: add(self.center, mul(f.v, z - self.mid[1])),
            x: f.n,
            y: f.u,
            z: f.v,
        }
    }
    fn append(
        &self,
        b: &mut Boundary,
        tol: f64,
    ) -> Result<([usize; 4], [usize; 4]), GeometryError> {
        let radius = self.cyl.radius;
        let mut loops = vec![];
        for top in [false, true] {
            let frame = self.frame(if top { 0.5 } else { -0.5 } * self.cyl.height);
            let vertex = b.vertices.len();
            b.vertices.push(add(frame.origin, mul(frame.x, radius)));
            let id = edge(b, Curve::Circle { frame, radius }, [vertex; 2], tol)?;
            b.faces.push(Face {
                surface: Surface::Plane(frame),
                same_sense: top,
                loops: vec![ring(vec![(id, top)])],
            });
            loops.push(ring(vec![(id, !top)]));
        }
        let vertices = self.corners.map(|p| {
            let v = b.vertices.len();
            b.vertices.push(self.cyl.point(p));
            v
        });
        let mut aperture = [0; 4];
        for (i, id) in aperture.iter_mut().enumerate() {
            let j = (i + 1) % 4;
            let [a, c] = [self.corners[i], self.corners[j]];
            let [v, w] = [vertices[i], vertices[j]];
            let curve = if a[0] == c[0] {
                Curve::Line {
                    origin: b.vertices[v],
                    direction: mul(self.cyl.frame.v, (c[1] - a[1]).signum()),
                }
            } else {
                let mut frame = self.frame(a[1]);
                if c[0] < a[0] {
                    frame.z = mul(frame.z, -1.);
                    frame.y = mul(frame.y, -1.);
                }
                Curve::Circle { frame, radius }
            };
            *id = edge(b, curve, [v, w], tol)?;
        }
        let mut hole: Vec<_> = aperture.iter().map(|&id| (id, self.reverse)).collect();
        if !self.reverse {
            hole.reverse()
        }
        loops.push(ring(hole));
        b.faces.push(Face {
            surface: Surface::Cylinder {
                frame: self.frame(0.),
                radius,
            },
            same_sense: true,
            loops,
        });
        Ok((vertices, aperture))
    }
}

struct Jet {
    p: Point,
    v: Point,
    a: Point,
    weight: f64,
}
impl Rim {
    /// Multiply a rational quadratic rim by two linear Bernstein factors.
    /// The inward axial and angular velocities are linear in the rim
    /// parameter. Their product gives the cylinder's normal acceleration.
    /// Elevating to degree four keeps position, tangent and curvature exact
    /// along the whole edge, including the corners shared by two walls.
    fn jet(&self, side: usize, k: usize) -> Jet {
        let uv = [self.corners[side], self.corners[(side + 1) % 4]];
        let mid = std::array::from_fn(|i| (uv[0][i] + uv[1][i]) / 2.);
        let w = ((uv[1][0] - uv[0][0]) / (2. * self.cyl.radius))
            .portable_sin_cos()
            .1;
        let middle = self.cyl.point(mid);
        let poles = [
            self.cyl.point(uv[0]),
            add(middle, mul(self.radial(middle), 1. / w - 1.)),
            self.cyl.point(uv[1]),
        ];
        let axis = self.cyl.frame.v;
        let mut p = [0.; 3];
        let mut v = p;
        let mut a = p;
        let mut weight = 0.;
        let omega = uv.map(|q| (self.mid[0] - q[0]) / self.cyl.radius);
        for (j, pole) in poles.into_iter().enumerate() {
            for l in 0..2 {
                for m in 0..2 {
                    if j + l + m != k {
                        continue;
                    }
                    let f = [1., 2. * w, 1.][j] / [1., 4., 6., 4., 1.][k];
                    let radial = self.radial(pole);
                    let velocity = add(
                        mul(axis, self.mid[1] - uv[l][1]),
                        mul(cross(axis, radial), omega[l]),
                    );
                    p = add(p, mul(pole, f));
                    v = add(v, mul(velocity, f));
                    a = add(a, mul(radial, -omega[l] * omega[m] * f));
                    weight += f;
                }
            }
        }
        Jet {
            p: mul(p, 1. / weight),
            v: mul(v, 1. / weight),
            a: mul(a, 1. / weight),
            weight,
        }
    }
}
const N: usize = 7;
struct Guide {
    arc: Bend,
    start: Point,
}
impl Guide {
    fn rotate(&self, p: Point, t: f64) -> Point {
        let (s, c) = (self.arc.radians * t).portable_sin_cos();
        let n = self.arc.axis;
        add(
            add(mul(p, c), mul(cross(n, p), s)),
            mul(n, dot(p, n) * (1. - c)),
        )
    }
    fn along(&self, p: Point, t: f64) -> Point {
        add(self.arc.point(self.start, t), self.rotate(p, t))
    }
    fn wall(
        &self,
        rims: &[Rim; 2],
        side: usize,
        tol: f64,
    ) -> Result<(Surface, Curve), GeometryError> {
        let mut points = vec![];
        let mut weights = vec![];
        for k in 0..=4 {
            let [a, b] = rims.each_ref().map(|r| r.jet(side, k));
            let transverse = |r: &Rim, p| {
                let d = sub(p, r.center);
                let normal = mul(r.radial(r.cyl.point(r.mid)), 1. / r.cyl.radius);
                sub(d, mul(normal, dot(d, normal)))
            };
            let x = transverse(&rims[0], a.p);
            let y = self.rotate(transverse(&rims[1], b.p), -1.);
            for j in 0..=N {
                let (jet, r, d) = if j <= N / 2 {
                    (&a, &rims[0], j)
                } else {
                    (&b, &rims[1], N - j)
                };
                let (point, weight) = match (d, r.continuity) {
                    (0, _) => (jet.p, jet.weight),
                    (1, Continuity::G1 | Continuity::G2) => {
                        (add(jet.p, mul(jet.v, 1. / N as f64)), jet.weight)
                    }
                    (2, Continuity::G2) => (
                        add(
                            add(jet.p, mul(jet.v, 2. / N as f64)),
                            mul(jet.a, 1. / (N * (N - 1)) as f64),
                        ),
                        jet.weight,
                    ),
                    _ => {
                        let t = j as f64 / N as f64;
                        let start = self.along(x, t);
                        let end = self.along(y, t);
                        let w = (1. - t) * a.weight + t * b.weight;
                        (
                            add(
                                mul(start, (1. - t) * a.weight / w),
                                mul(end, t * b.weight / w),
                            ),
                            w,
                        )
                    }
                };
                points.push(point);
                weights.push(weight);
            }
        }
        let rail = NurbsCurve::new(
            N,
            points[..=N].to_vec(),
            Some(weights[..=N].to_vec()),
            vec![0., 1.],
            vec![N + 1; 2],
        )
        .map_err(invalid)?;
        let wall = NurbsSurface::new(
            [4, N],
            [5, N + 1],
            points,
            Some(weights),
            [vec![0., 1.], vec![0., 1.]],
            [vec![5; 2], vec![N + 1; 2]],
        )
        .map_err(invalid)?;
        Ok((Surface::nurbs(wall, tol), Curve::nurbs(rail, tol)))
    }
}
fn boundary(mut rims: [Rim; 2], path: &Sketch, tol: f64) -> Result<Boundary, GeometryError> {
    let bad = || {
        input(
            "Use a single quarter-circle from the first cylinder axis to the second, centered between perpendicular axes and tangent to both profile normals",
        )
    };
    let [segment] = path.segments.as_slice() else {
        return Err(bad());
    };
    let arc = segment
        .bend(path.start)
        .map_err(|_| bad())?
        .ok_or_else(bad)?;
    if (arc.radians - std::f64::consts::FRAC_PI_2).abs() > 1e-6 {
        return Err(bad());
    }
    let guide = Guide {
        arc,
        start: path.start,
    };
    let radius = len(sub(path.start, arc.center));
    for (i, r) in rims.iter().enumerate() {
        let center = if i == 0 { path.start } else { segment.end };
        let axis = mul(sub(center, arc.center), 1. / radius);
        let normal = mul(cross(arc.axis, axis), if i == 0 { 1. } else { -1. });
        if len(sub(r.center, center)) > tol
            || len(cross(r.cyl.frame.v, axis)) > 1e-6
            || len(sub(r.radial(r.cyl.point(r.mid)), mul(normal, r.cyl.radius))) > tol
        {
            return Err(bad());
        }
        if r.cyl.radius * 4. >= radius
            || r.cyl.height / 2. + r.mid[1].abs() + r.cyl.radius >= radius
            || r.corners.iter().any(|q| {
                (q[0] - r.mid[0]).abs() > r.cyl.radius * 0.9
                    || (q[1] - r.mid[1]).abs() > radius * 0.2
            })
        {
            return Err(input(
                "Increase the guide radius or reduce the cylinder and opening sizes to keep the bridge clear",
            ));
        }
    }
    let from = sub(rims[0].cyl.point(rims[0].corners[0]), rims[0].center);
    let target = guide.rotate(from, 1.);
    let r = &mut rims[1];
    let score = |q: Uv| dot(target, sub(r.cyl.point(q), r.center));
    let best = (0..4)
        .max_by(|&i, &j| score(r.corners[i]).total_cmp(&score(r.corners[j])))
        .unwrap();
    r.corners = std::array::from_fn(|i| r.corners[(best + 4 - i) % 4]);
    r.reverse = true;
    let mut b = Boundary::default();
    let (a, base) = rims[0].append(&mut b, tol)?;
    let (z, top) = rims[1].append(&mut b, tol)?;
    let mut rails = [0; 4];
    let mut walls = vec![];
    for i in 0..4 {
        let (wall, rail) = guide.wall(&rims, i, tol)?;
        rails[i] = edge(&mut b, rail, [a[i], z[i]], tol)?;
        walls.push(wall);
    }
    for (i, surface) in walls.into_iter().enumerate() {
        b.faces.push(Face {
            surface,
            same_sense: true,
            loops: vec![ring(vec![
                (base[i], true),
                (rails[(i + 1) % 4], true),
                (top[i], false),
                (rails[i], false),
            ])],
        });
    }
    b.shells.push(Shell {
        faces: (0..b.faces.len()).collect(),
        reversed: false,
    });
    Ok(b)
}
impl Solid {
    pub fn cylinder_bridge(
        sections: [(Cylinder, &CurvedProfile, Continuity); 2],
        guide: &Sketch,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Self, GeometryError> {
        policy.validate()?;
        let tol = policy.linear_tolerance_mm;
        let [a, b] = sections.map(|(c, p, k)| Rim::new(c, p, k, tol));
        let shell = boundary([a?, b?], guide, tol)?;
        for &p in &shell.vertices {
            policy.point(p)?;
        }
        let solid = brep::Solid::new(shell, tol, None).map_err(invalid)?;
        Self::from_assembled_brep(solid, feature, policy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{model::spatial::Segment, sketch::Frame as Chart};
    fn example() -> ([Cylinder; 2], CurvedProfile, Sketch) {
        let x = [1., 0., 0.];
        let y = [0., 1., 0.];
        let z = [0., 0., 1.];
        let cylinders = [
            Chart {
                origin: [10., 0., 50.],
                u: y,
                v: z,
                n: x,
            },
            Chart {
                origin: [50., 0., 10.],
                u: mul(y, -1.),
                v: x,
                n: z,
            },
        ]
        .map(|frame| Cylinder {
            frame,
            radius: 10.,
            height: 40.,
        });
        let corners = [[-4., -5.], [4., -5.], [4., 5.], [-4., 5.]];
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: [0.; 3],
                u: x,
                v: y,
            },
            outer: (0..4)
                .map(|i| CurvedEdge2d::Line {
                    a: corners[i],
                    b: corners[(i + 1) % 4],
                })
                .collect(),
            holes: vec![],
        };
        let guide = Sketch {
            start: [0., 0., 50.],
            segments: vec![Segment::new(Some([30., 0., 40.]), [50., 0., 0.])],
        };
        (cylinders, profile, guide)
    }
    #[test]
    fn exact_tangent_join_has_one_closed_shell_and_round_trips() {
        let ([a, b], profile, path) = example();
        let policy = GeometryPolicy::default();
        let tol = policy.linear_tolerance_mm;
        let shell = boundary(
            [
                Rim::new(a, &profile, Continuity::G1, tol).unwrap(),
                Rim::new(b, &profile, Continuity::G2, tol).unwrap(),
            ],
            &path,
            tol,
        )
        .unwrap();
        for face in &shell.faces[6..] {
            for u in [0., 0.25, 0.5, 0.75, 1.] {
                for (v, c) in [(0., a), (1., b)] {
                    let (p, [du, dv]) = face.surface.evaluate([u, v]);
                    let q = add(sub(p, c.frame.origin), mul(c.frame.n, c.radius));
                    let radial = sub(q, mul(c.frame.v, dot(q, c.frame.v)));
                    assert!((len(radial) - c.radius).abs() < tol);
                    let n = cross(du, dv);
                    assert!(dot(n, radial) > 0.999999 * len(n) * c.radius);
                    if v == 1. {
                        let (_, [_, next]) = face.surface.evaluate([u, v - 1e-6]);
                        let accel = mul(sub(dv, next), 1e6);
                        let tangent = sub(dv, mul(c.frame.v, dot(dv, c.frame.v)));
                        assert!((dot(radial, accel) + dot(tangent, tangent)).abs() < 0.1);
                    }
                }
            }
        }
        let solid = Solid::cylinder_bridge(
            [(a, &profile, Continuity::G1), (b, &profile, Continuity::G2)],
            &path,
            EntityId::new(),
            policy,
        )
        .unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        let volume = solid.volume_mm3().unwrap();
        assert!(volume > 8000. * std::f64::consts::PI);
        let mesh = solid.manufacturing_mesh(MeshOptions::default()).unwrap();
        assert!(!mesh.indices.is_empty());
        let step = step_model_text(&[&solid], &[]).unwrap();
        let reopened = Solid::import_rust_step(&step, EntityId::new(), policy).unwrap();
        assert!((reopened.volume_mm3().unwrap() - volume).abs() < volume * 1e-6);
    }
}

//! Evaluate two native support surfaces along one shared B-rep trim.
//! No display edge samples or tessellation normals enter the calculation.
use super::{Solid, cross, dot};
use multicad_core::{
    document::EntityId,
    inspection::continuity::{STATIONS, SeamSample, validate_samples},
    references::{AnalyticGeometry as A, TopologyKey, TopologyKind},
};
use multicad_precision::PortableMath as _;
use multicad_rust_kernel::brep::{self, Curve, Surface};
type P = [f64; 3];
fn sub(a: P, b: P) -> P {
    std::array::from_fn(|i| a[i] - b[i])
}
fn norm(a: P) -> f64 {
    dot(a, a).sqrt()
}
fn unit(a: P) -> Option<P> {
    let n = norm(a);
    (n > 1e-14 && n.is_finite()).then(|| a.map(|x| x / n))
}

// STEP retention may reorder or reverse edges. Match the exact primitive
// and several witnesses on its trimmed interval, refusing ambiguous matches.
fn matches_edge(edge: &brep::Edge, source: A, tol: f64) -> bool {
    let [a, b] = edge.range;
    let mut reversed = false;
    for fraction in [0., 1., 0.5, 0.25, 0.75] {
        let p = match (&edge.curve, source) {
            (Curve::Line { .. }, A::Line { a_mm, b_mm }) => {
                std::array::from_fn(|i| a_mm[i] + fraction * (b_mm[i] - a_mm[i]))
            }
            (
                Curve::Circle { .. },
                A::CircularArc {
                    frame,
                    radius_mm,
                    start_rad,
                    sweep_rad,
                },
            ) => {
                let (s, c) = (start_rad + sweep_rad * fraction).portable_sin_cos();
                std::array::from_fn(|i| {
                    frame.origin_mm[i] + radius_mm * (c * frame.u[i] + s * frame.v[i])
                })
            }
            _ => return false,
        };
        let distance = |f: f64| norm(sub(edge.curve.evaluate(a + f * (b - a)).0, p));
        if fraction == 0. {
            reversed = distance(1.) < distance(0.);
        }
        if distance(if reversed { 1. - fraction } else { fraction }) > tol {
            return false;
        }
    }
    true
}

fn limited(surface: &Surface, axis: usize) -> Option<[f64; 2]> {
    match surface {
        Surface::Nurbs { surface, .. } => Some(surface.range(axis)),
        Surface::Extrusion {
            curve: Curve::Nurbs { curve, .. },
            ..
        } if axis == 0 => Some(curve.range()),
        Surface::Revolution {
            curve: Curve::Nurbs { curve, .. },
            ..
        } if axis == 1 => Some(curve.range()),
        _ => None,
    }
}

struct Probe {
    point: P,
    normal: P,
    curvature: f64,
}
fn probe(surface: &Surface, flip: bool, point: P, tangent: P) -> Option<Probe> {
    let uv = surface.invert(point, None);
    let (projected, [u, v]) = surface.evaluate(uv);
    let normal = |du, dv| unit(if flip { cross(dv, du) } else { cross(du, dv) });
    let n = normal(u, v)?;
    let transverse = unit(cross(n, tangent))?;
    let area = norm(cross(u, v));
    if area < 1e-10 * norm(u) * norm(v) {
        return None;
    }
    // Solve J * rates = transverse in the tangent plane. Differentiate
    // oriented support normals along this direction, across the seam.
    let rates = [dot(cross(transverse, v), n), dot(cross(u, transverse), n)]
        .map(|x| x / if flip { -area } else { area });
    let mut curvature = 0.;
    for axis in 0..2 {
        if rates[axis] == 0. {
            continue;
        }
        let mut h = 0.001 / norm([u, v][axis]);
        if let Some([a, b]) = limited(surface, axis) {
            h = h.min((b - a) * 0.001);
            if uv[axis] > (a + b) * 0.5 {
                h = -h;
            }
        }
        let offset = |d: f64| {
            let mut q = uv;
            q[axis] += d;
            if q[axis] == uv[axis] {
                return None;
            }
            let (_, [du, dv]) = surface.evaluate(q);
            Some(dot(sub(normal(du, dv)?, n), transverse))
        };
        // One-sided stencils also work at a spline's end knot. Check
        // convergence before accepting a small mismatch as continuity.
        let derivative = |h: f64| -> Option<f64> {
            Some(rates[axis] * (4. * offset(h)? - offset(2. * h)?) / (2. * h))
        };
        let fine = derivative(h * 0.5)?;
        if (fine - derivative(h)?).abs() > 1e-5 {
            return None;
        }
        curvature -= fine;
    }
    Some(Probe {
        point: projected,
        normal: n,
        curvature,
    })
}

impl Solid {
    pub fn inspect_seam(&self, key: TopologyKey) -> Result<Vec<SeamSample>, String> {
        if key.kind != TopologyKind::Edge {
            return Err("Select a shared edge".into());
        }
        let retained = self
            .retained_boundary()
            .ok_or("This solid has no supported exact boundary for inspection")?;
        let boundary = retained
            .imported_brep_body()
            .ok_or("No retained boundary")?
            .solid
            .boundary();
        let tolerance = self.policy.linear_tolerance_mm.max(1e-7);
        let index = if self.imported_brep_body().is_some() {
            key.ordinal as usize
        } else {
            let snapshot = self
                .topology_snapshot(EntityId::new(), 0)
                .map_err(|e| e.to_string())?;
            let geometry = snapshot
                .elements
                .iter()
                .find(|e| e.key == key)
                .and_then(|e| e.geometry)
                .ok_or("Missing or unsupported native seam curve")?;
            let mut matches = boundary
                .edges
                .iter()
                .enumerate()
                .filter(|(_, e)| matches_edge(e, geometry, tolerance));
            let (index, _) = matches
                .next()
                .ok_or("No matching retained line or arc for this seam")?;
            if matches.next().is_some() {
                return Err("Ambiguous retained seam".into());
            }
            index
        };
        let edge = boundary.edges.get(index).ok_or("Missing seam edge")?;
        let mut sides = Vec::new();
        for shell in &boundary.shells {
            for &i in &shell.faces {
                let face = &boundary.faces[i];
                if face
                    .loops
                    .iter()
                    .any(|r| r.uses.iter().any(|(e, _)| *e == index))
                {
                    sides.push((&face.surface, face.same_sense == shell.reversed));
                }
            }
        }
        let [a, b] = sides.as_slice() else {
            return Err("The seam needs two distinct adjacent faces".into());
        };
        let [lo, hi] = edge.range;
        let mut samples = Vec::with_capacity(STATIONS);
        for i in 0..STATIONS {
            let t = lo + (hi - lo) * (i as f64 + 0.5) / STATIONS as f64;
            let (p, d) = edge.curve.evaluate(t);
            let tangent = unit(d).ok_or("Singular seam tangent")?;
            let sample = |(surface, flip)| {
                probe(surface, flip, p, tangent)
                    .ok_or("Surface derivatives are singular or do not converge at this seam")
            };
            let (a, b) = (sample(*a)?, sample(*b)?);
            let gap_mm = norm(sub(a.point, b.point))
                .max(norm(sub(a.point, p)))
                .max(norm(sub(b.point, p)));
            let angle_deg = norm(cross(a.normal, b.normal))
                .portable_atan2(dot(a.normal, b.normal))
                .to_degrees();
            samples.push(SeamSample {
                point_mm: p,
                gap_mm,
                angle_deg,
                curvature_per_mm: (a.curvature - b.curvature).abs(),
            });
        }
        validate_samples(&samples)?;
        Ok(samples)
    }
}

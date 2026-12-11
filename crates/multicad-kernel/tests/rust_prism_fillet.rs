//! CAD-411: fillets and chamfers on selected edges of extruded profiles.
//!
//! The reported body is a circle around a box face corner, clipped by the
//! face to two straight edges and one arc, then extruded as a new body.
//!
//! Every volume is checked against an independent slice oracle written in
//! this file. A horizontal section of a cap-treated prism at depth `delta`
//! below the start of the blend is the profile with each treated edge offset
//! inward by `delta`. Consecutive offset curves meet at their intersection
//! nearest the original vertex. The oracle takes the exact area of that
//! section by Green's theorem on lines and arcs and integrates it over the
//! blend height with Gauss-Legendre quadrature. The kernel instead integrates
//! its trimmed boundary surfaces, so the two share no construction code.
use multicad_core::{document::EntityId, references::*};
use multicad_kernel::{rust_kernel::Rational, *};
use multicad_precision::PortableMath as _;
use std::f64::consts::{FRAC_PI_2, PI};

#[derive(Clone, Copy, Debug)]
enum Seg {
    Line {
        a: [f64; 2],
        b: [f64; 2],
    },
    Arc {
        c: [f64; 2],
        a: [f64; 2],
        b: [f64; 2],
        cw: bool,
    },
}

impl Seg {
    fn start(self) -> [f64; 2] {
        match self {
            Seg::Line { a, .. } | Seg::Arc { a, .. } => a,
        }
    }
    fn curved(self) -> CurvedEdge2d {
        match self {
            Seg::Line { a, b } => CurvedEdge2d::Line { a, b },
            Seg::Arc { c, a, b, cw } => CurvedEdge2d::Arc {
                center: c,
                a,
                b,
                clockwise: cw,
            },
        }
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn len(a: [f64; 2]) -> f64 {
    a[0].portable_hypot(a[1])
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

/// The test body: the part of the circle about `(2, 3)` with radius 8 that
/// lies inside the face quadrant `x, y >= 0` of a box whose corner is the
/// origin.
fn corner_segment() -> Vec<Seg> {
    let (c, r): ([f64; 2], f64) = ([2., 3.], 8.);
    let x = c[0] + (r * r - c[1] * c[1]).sqrt();
    let y = c[1] + (r * r - c[0] * c[0]).sqrt();
    vec![
        Seg::Line {
            a: [0., 0.],
            b: [x, 0.],
        },
        Seg::Arc {
            c,
            a: [x, 0.],
            b: [0., y],
            cw: false,
        },
        Seg::Line {
            a: [0., y],
            b: [0., 0.],
        },
    ]
}

fn rectangle(w: f64, d: f64) -> Vec<Seg> {
    let p = [[0., 0.], [w, 0.], [w, d], [0., d]];
    (0..4)
        .map(|i| Seg::Line {
            a: p[i],
            b: p[(i + 1) % 4],
        })
        .collect()
}

/// Inward offset curve of one profile edge: a line (point, direction) or a
/// circle (center, radius).
#[derive(Clone, Copy)]
enum Offset {
    Line([f64; 2], [f64; 2]),
    Circle([f64; 2], f64),
}

fn offset(seg: Seg, delta: f64) -> Offset {
    match seg {
        Seg::Line { a, b } => {
            let d = sub(b, a);
            let n = [-d[1] / len(d), d[0] / len(d)];
            Offset::Line([a[0] + delta * n[0], a[1] + delta * n[1]], d)
        }
        Seg::Arc { c, a, cw, .. } => {
            let r = len(sub(a, c));
            Offset::Circle(c, if cw { r + delta } else { r - delta })
        }
    }
}

/// Intersections of two offset curves.
fn meet(p: Offset, q: Offset) -> Vec<[f64; 2]> {
    match (p, q) {
        (Offset::Line(a, d), Offset::Line(b, e)) => {
            let det = cross(d, e);
            if det.abs() < 1e-14 {
                return vec![];
            }
            let t = cross(sub(b, a), e) / det;
            vec![[a[0] + t * d[0], a[1] + t * d[1]]]
        }
        (Offset::Line(a, d), Offset::Circle(c, r)) | (Offset::Circle(c, r), Offset::Line(a, d)) => {
            let u = [d[0] / len(d), d[1] / len(d)];
            let w = sub(a, c);
            let along = w[0] * u[0] + w[1] * u[1];
            let disc = along * along - (w[0] * w[0] + w[1] * w[1] - r * r);
            if disc < 0. {
                return vec![];
            }
            [-1., 1.]
                .map(|s| {
                    let t = -along + s * disc.sqrt();
                    [a[0] + t * u[0], a[1] + t * u[1]]
                })
                .to_vec()
        }
        (Offset::Circle(c0, r0), Offset::Circle(c1, r1)) => {
            let d = sub(c1, c0);
            let l = len(d);
            let a = (r0 * r0 - r1 * r1 + l * l) / (2. * l);
            let h2 = r0 * r0 - a * a;
            if h2 < 0. {
                return vec![];
            }
            let m = [c0[0] + a * d[0] / l, c0[1] + a * d[1] / l];
            [-1., 1.]
                .map(|s| {
                    let h = s * h2.sqrt();
                    [m[0] - h * d[1] / l, m[1] + h * d[0] / l]
                })
                .to_vec()
        }
    }
}

/// Area of the profile with each edge `i` offset inward by `deltas[i]`.
fn section_area(profile: &[Seg], deltas: &[f64]) -> f64 {
    let n = profile.len();
    let corners: Vec<[f64; 2]> = (0..n)
        .map(|k| {
            let previous = (k + n - 1) % n;
            let vertex = profile[k].start();
            let candidates = meet(
                offset(profile[previous], deltas[previous]),
                offset(profile[k], deltas[k]),
            );
            if candidates.is_empty() {
                // Tangent continuation: both offsets touch at the shifted
                // vertex.
                let step = deltas[k].max(deltas[previous]);
                let normal = match offset(profile[k], 0.) {
                    Offset::Line(_, d) => [-d[1] / len(d), d[0] / len(d)],
                    Offset::Circle(c, _) => {
                        let s = if let Seg::Arc { cw: true, .. } = profile[k] {
                            -1.
                        } else {
                            1.
                        };
                        let r = sub(c, vertex);
                        [s * r[0] / len(r), s * r[1] / len(r)]
                    }
                };
                return [vertex[0] + step * normal[0], vertex[1] + step * normal[1]];
            }
            *candidates
                .iter()
                .min_by(|a, b| len(sub(**a, vertex)).total_cmp(&len(sub(**b, vertex))))
                .unwrap()
        })
        .collect();
    let mut twice = 0.;
    for k in 0..n {
        let [p, q] = [corners[k], corners[(k + 1) % n]];
        twice += match (profile[k], offset(profile[k], deltas[k])) {
            (Seg::Arc { cw, .. }, Offset::Circle(c, r)) => {
                let angle = |x: [f64; 2]| (x[1] - c[1]).portable_atan2(x[0] - c[0]);
                let mut sweep = angle(q) - angle(p);
                if cw {
                    sweep = -(-sweep).rem_euclid(2. * PI);
                } else {
                    sweep = sweep.rem_euclid(2. * PI);
                }
                if r < 1e-12 {
                    sweep = 0.;
                }
                r * r * sweep + c[0] * (q[1] - p[1]) - c[1] * (q[0] - p[0])
            }
            _ => p[0] * q[1] - q[0] * p[1],
        };
    }
    twice / 2.
}

fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    (1..=n)
        .map(|i| {
            let mut x = (PI * (i as f64 - 0.25) / (n as f64 + 0.5)).portable_cos();
            loop {
                let (mut p0, mut p1) = (1., x);
                for k in 2..=n {
                    let k = k as f64;
                    (p0, p1) = (p1, ((2. * k - 1.) * x * p1 - (k - 1.) * p0) / k);
                }
                let dp = n as f64 * (x * p1 - p0) / (x * x - 1.);
                let step = p1 / dp;
                x -= step;
                if step.abs() < 1e-16 {
                    let w = 2. / ((1. - x * x) * dp * dp);
                    return (x, w);
                }
            }
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Fillet,
    Chamfer,
}

/// Oracle volume: `top[i]` / `bottom[i]` mark treated cap edges.
fn oracle(
    profile: &[Seg],
    height: f64,
    size: f64,
    kind: Kind,
    top: &[bool],
    bottom: &[bool],
) -> f64 {
    let base = section_area(profile, &vec![0.; profile.len()]);
    let band = |mask: &[bool]| {
        if !mask.contains(&true) {
            return base * size;
        }
        let nodes = gauss_legendre(64);
        nodes
            .iter()
            .map(|&(x, w)| {
                let (delta, weight) = match kind {
                    Kind::Fillet => {
                        let theta = FRAC_PI_2 * (x + 1.) / 2.;
                        (
                            size * (1. - theta.portable_cos()),
                            size * theta.portable_cos() * FRAC_PI_2 / 2.,
                        )
                    }
                    Kind::Chamfer => (size * (x + 1.) / 2., size / 2.),
                };
                let deltas: Vec<_> = mask.iter().map(|&m| if m { delta } else { 0. }).collect();
                w * weight * section_area(profile, &deltas)
            })
            .sum()
    };
    base * (height - 2. * size) + band(top) + band(bottom)
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-7 * expected.abs().max(1.),
        "{actual} != {expected} (difference {})",
        actual - expected
    );
}

fn prism(profile: &[Seg], height: f64) -> (Solid, EntityId) {
    let id = EntityId::new();
    let origins: Vec<_> = (0..profile.len())
        .map(|i| Origin {
            source: id,
            role: format!("edge/{i}"),
        })
        .collect();
    let solid = Solid::rust_extrude_normal_profile_named(
        &CurvedProfile {
            frame: PlaneFrame::default(),
            outer: profile.iter().map(|s| s.curved()).collect(),
            holes: vec![],
        },
        height,
        id,
        &origins,
        Default::default(),
    )
    .unwrap();
    (solid, id)
}

/// Cap edges at height `z` whose midpoint lies on profile edge `i`, and the
/// vertical edge through profile vertex `k`.
enum Pick {
    Cap(f64, usize),
    Side(usize),
}

fn on_segment(seg: Seg, p: [f64; 3]) -> bool {
    let q = [p[0], p[1]];
    match seg {
        Seg::Line { a, b } => {
            let d = sub(b, a);
            let t = ((q[0] - a[0]) * d[0] + (q[1] - a[1]) * d[1]) / (d[0] * d[0] + d[1] * d[1]);
            (0. ..=1.).contains(&t) && cross(d, sub(q, a)).abs() / len(d) < 1e-6
        }
        Seg::Arc { c, a, .. } => (len(sub(q, c)) - len(sub(a, c))).abs() < 1e-6,
    }
}

fn midpoint(geometry: AnalyticGeometry) -> Option<[f64; 3]> {
    match geometry {
        AnalyticGeometry::Line { a_mm, b_mm } => {
            Some(std::array::from_fn(|i| (a_mm[i] + b_mm[i]) / 2.))
        }
        AnalyticGeometry::CircularArc {
            frame,
            radius_mm,
            start_rad,
            sweep_rad,
        } => {
            let t = start_rad + sweep_rad / 2.;
            Some(std::array::from_fn(|i| {
                frame.origin_mm[i]
                    + radius_mm * (t.portable_cos() * frame.u[i] + t.portable_sin() * frame.v[i])
            }))
        }
        _ => None,
    }
}

fn select(
    solid: &Solid,
    owner: EntityId,
    profile: &[Seg],
    picks: &[Pick],
) -> (Vec<TreatmentEdge>, EntityId) {
    let snapshot = solid.topology_snapshot(owner, 0).unwrap();
    let feature = EntityId::new();
    let edges = picks
        .iter()
        .enumerate()
        .map(|(n, pick)| {
            let found = snapshot.elements.iter().find(|e| {
                e.key.kind == TopologyKind::Edge
                    && e.geometry.is_some_and(|g| match (pick, g) {
                        (Pick::Cap(z, i), g) => midpoint(g).is_some_and(|m| {
                            (m[2] - z).abs() < 1e-9
                                && on_segment(profile[*i], m)
                                && match g {
                                    AnalyticGeometry::Line { a_mm, b_mm } => {
                                        (a_mm[2] - z).abs() < 1e-9 && (b_mm[2] - z).abs() < 1e-9
                                    }
                                    _ => true,
                                }
                        }),
                        (Pick::Side(k), AnalyticGeometry::Line { a_mm, b_mm }) => {
                            let v = profile[*k].start();
                            [a_mm, b_mm]
                                .iter()
                                .all(|p| len(sub([p[0], p[1]], v)) < 1e-9)
                                && (a_mm[2] - b_mm[2]).abs() > 1e-6
                        }
                        _ => false,
                    })
            });
            TreatmentEdge {
                key: found.expect("selected edge").key,
                origin: Origin {
                    source: feature,
                    role: format!("treated/{n}"),
                },
            }
        })
        .collect();
    (edges, feature)
}

fn treat(
    solid: &Solid,
    owner: EntityId,
    profile: &[Seg],
    picks: &[Pick],
    treatment: EdgeTreatment,
) -> Result<Solid, GeometryError> {
    let (edges, feature) = select(solid, owner, profile, picks);
    solid.treat_edges_named(&edges, treatment, feature, Default::default())
}

fn step_text(solid: &Solid) -> (String, Solid) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("treated.step");
    solid.write_step(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let imported = Solid::import_rust_step(&text, EntityId::new(), Default::default()).unwrap();
    (text, imported)
}

fn closed_mesh(solid: &Solid) {
    let receipt = solid
        .manufacturing_mesh_with_receipt(MeshOptions {
            linear_deflection_mm: 0.01,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(receipt.edge_pairs as usize * 2, receipt.mesh.indices.len());
}

fn fillet(radius_mm: f64) -> EdgeTreatment {
    EdgeTreatment::Fillet { radius_mm }
}

fn chamfer(distance_mm: f64) -> EdgeTreatment {
    EdgeTreatment::Chamfer { distance_mm }
}

#[test]
fn reported_corner_segment_top_edges_fillet_is_exact_and_round_trips_step() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    let all = [Pick::Cap(5., 0), Pick::Cap(5., 1), Pick::Cap(5., 2)];
    let result = treat(&solid, owner, &profile, &all, fillet(1.)).unwrap();
    assert_eq!(result.solid_count().unwrap(), 1);
    let expected = oracle(&profile, 5., 1., Kind::Fillet, &[true; 3], &[false; 3]);
    near(result.volume_mm3().unwrap(), expected);
    closed_mesh(&result);
    let (text, imported) = step_text(&result);
    assert!(
        text.contains("TOROIDAL_SURFACE"),
        "arc edge blend is a torus"
    );
    assert_eq!(
        text.matches("CYLINDRICAL_SURFACE").count(),
        3,
        "two line blends and the arc side"
    );
    assert_eq!(imported.solid_count().unwrap(), 1);
    near(imported.volume_mm3().unwrap(), expected);
}

#[test]
fn reported_corner_segment_top_edges_chamfer_is_exact_and_round_trips_step() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    let all = [Pick::Cap(5., 0), Pick::Cap(5., 1), Pick::Cap(5., 2)];
    let result = treat(&solid, owner, &profile, &all, chamfer(1.)).unwrap();
    assert_eq!(result.solid_count().unwrap(), 1);
    let expected = oracle(&profile, 5., 1., Kind::Chamfer, &[true; 3], &[false; 3]);
    near(result.volume_mm3().unwrap(), expected);
    closed_mesh(&result);
    let (text, imported) = step_text(&result);
    assert!(
        text.contains("CONICAL_SURFACE"),
        "arc edge chamfer is a cone"
    );
    near(imported.volume_mm3().unwrap(), expected);
}

#[test]
fn corner_segment_single_and_partial_cap_edges() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    let cases: [(&[usize], f64); 4] = [(&[1], 1.), (&[0], 1.5), (&[2, 1], 0.75), (&[0, 2], 1.)];
    for (edges, size) in cases {
        let picks: Vec<_> = edges.iter().map(|&i| Pick::Cap(5., i)).collect();
        let mut mask = [false; 3];
        edges.iter().for_each(|&i| mask[i] = true);
        for kind in [Kind::Fillet, Kind::Chamfer] {
            let treatment = match kind {
                Kind::Fillet => fillet(size),
                Kind::Chamfer => chamfer(size),
            };
            let result = treat(&solid, owner, &profile, &picks, treatment)
                .unwrap_or_else(|e| panic!("{edges:?}: {e}"));
            let expected = oracle(&profile, 5., size, kind, &mask, &[false; 3]);
            near(result.volume_mm3().unwrap(), expected);
            closed_mesh(&result);
            let (_, imported) = step_text(&result);
            near(imported.volume_mm3().unwrap(), expected);
        }
    }
}

#[test]
fn corner_segment_both_caps_and_bottom_only() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    let both: Vec<_> = (0..3)
        .flat_map(|i| [Pick::Cap(5., i), Pick::Cap(0., i)])
        .collect();
    let result = treat(&solid, owner, &profile, &both, fillet(1.)).unwrap();
    near(
        result.volume_mm3().unwrap(),
        oracle(&profile, 5., 1., Kind::Fillet, &[true; 3], &[true; 3]),
    );
    closed_mesh(&result);
    let bottom = treat(&solid, owner, &profile, &[Pick::Cap(0., 1)], chamfer(0.5)).unwrap();
    near(
        bottom.volume_mm3().unwrap(),
        oracle(
            &profile,
            5.,
            0.5,
            Kind::Chamfer,
            &[false; 3],
            &[false, true, false],
        ),
    );
}

#[test]
fn vertical_segment_edge_rounds_the_profile_exactly() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    // The 90 degree corner at the box corner.
    let result = treat(&solid, owner, &profile, &[Pick::Side(0)], fillet(1.)).unwrap();
    let base = section_area(&profile, &[0.; 3]) * 5.;
    near(result.volume_mm3().unwrap(), base - (1. - PI / 4.) * 5.);
    let cut = treat(&solid, owner, &profile, &[Pick::Side(0)], chamfer(1.)).unwrap();
    near(cut.volume_mm3().unwrap(), base - 0.5 * 5.);
}

fn box_solid(size: [i64; 3]) -> (Solid, EntityId) {
    let id = EntityId::new();
    let solid = Solid::rust_box(
        id.uuid_bits(),
        size.map(|s| Rational::new(s, 1).unwrap()),
        PlaneFrame::default(),
        Default::default(),
    )
    .unwrap();
    (solid, id)
}

#[test]
fn box_single_partial_and_corner_edge_sets() {
    let (solid, owner) = box_solid([30, 20, 10]);
    let rect = rectangle(30., 20.);
    let cases: [&[usize]; 4] = [&[0], &[0, 1], &[0, 1, 2], &[0, 1, 2, 3]];
    for edges in cases {
        let picks: Vec<_> = edges.iter().map(|&i| Pick::Cap(10., i)).collect();
        let mut mask = [false; 4];
        edges.iter().for_each(|&i| mask[i] = true);
        for (kind, treatment) in [(Kind::Fillet, fillet(2.)), (Kind::Chamfer, chamfer(2.))] {
            let result = treat(&solid, owner, &rect, &picks, treatment)
                .unwrap_or_else(|e| panic!("{edges:?}: {e}"));
            assert_eq!(result.solid_count().unwrap(), 1);
            let expected = oracle(&rect, 10., 2., kind, &mask, &[false; 4]);
            near(result.volume_mm3().unwrap(), expected);
            closed_mesh(&result);
            let (_, imported) = step_text(&result);
            near(imported.volume_mm3().unwrap(), expected);
        }
    }
}

#[test]
fn vertically_rounded_box_accepts_exact_top_rim_fillets() {
    let (stock, owner) = box_solid([30, 20, 10]);
    let vertical = treat(
        &stock,
        owner,
        &rectangle(30., 20.),
        &[Pick::Side(0), Pick::Side(1), Pick::Side(2), Pick::Side(3)],
        fillet(3.),
    )
    .unwrap();
    let source = vertical.topology_snapshot(owner, 0).unwrap();
    let rim: Vec<_> = source
        .elements
        .iter()
        .filter(|element| {
            element.key.kind == TopologyKind::Edge
                && match element.geometry {
                    Some(AnalyticGeometry::Line { a_mm, b_mm }) => {
                        [a_mm, b_mm].iter().all(|p| p[2] == 10.)
                    }
                    Some(AnalyticGeometry::CircularArc { frame, .. }) => frame.origin_mm[2] == 10.,
                    _ => false,
                }
        })
        .collect();
    assert_eq!(rim.len(), 8);
    assert_eq!(
        rim.iter()
            .filter(|element| matches!(
                element.geometry,
                Some(AnalyticGeometry::CircularArc { .. })
            ))
            .count(),
        4
    );
    let feature = EntityId::new();
    let edges: Vec<_> = rim
        .iter()
        .enumerate()
        .map(|(index, element)| TreatmentEdge {
            key: element.key,
            origin: Origin {
                source: feature,
                role: format!("rim.{index}"),
            },
        })
        .collect();
    // Steiner's area formula for a section inset by the circular blend.
    let profile_area = 600. - (4. - PI) * 9.;
    let perimeter = 100. - 6. * (4. - PI);
    let assert_retained = |result: &Solid| {
        let retained = result.topology_snapshot(owner, 1).unwrap();
        for face in source
            .elements
            .iter()
            .filter(|element| element.key.kind == TopologyKind::Face)
        {
            for anchor in &face.frames {
                assert!(
                    retained
                        .elements
                        .iter()
                        .any(|element| element.frames.contains(anchor)),
                    "lost source frame {anchor:?}"
                );
            }
        }
        retained
    };
    for (radius, corner_surface) in [(1_f64, "TOROIDAL_SURFACE"), (3., "SPHERICAL_SURFACE")] {
        let result = vertical
            .treat_edges_named(&edges, fillet(radius), feature, Default::default())
            .unwrap();
        let expected = 10. * profile_area - perimeter * radius.powi(2) * (1. - PI / 4.)
            + PI * radius.powi(3) * (5. / 3. - PI / 2.);
        assert_eq!(result.solid_count().unwrap(), 1);
        near(result.volume_mm3().unwrap(), expected);
        closed_mesh(&result);
        let (text, imported) = step_text(&result);
        assert_eq!(text.matches(corner_surface).count(), 4);
        near(imported.volume_mm3().unwrap(), expected);
        assert_retained(&result);
    }
    let unchanged = vertical.volume_mm3().unwrap();
    let straight_at = |geometry, y| {
        matches!(geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
            if [a_mm, b_mm].iter().all(|p| p[1] == y && p[2] == 10.))
    };
    let straight = rim
        .iter()
        .position(|edge| straight_at(edge.geometry, 0.))
        .unwrap();
    let corner = rim.iter().position(|edge| matches!(
        edge.geometry,
        Some(AnalyticGeometry::CircularArc { frame, .. }) if frame.origin_mm == [27., 3., 10.]
    )).unwrap();
    let straight_only = [edges[straight].clone()];
    let with_corner = [edges[straight].clone(), edges[corner].clone()];
    // At inset d, removal along the straight has area 24*d. The adjacent
    // R3 quarter arc adds (pi/2)*(3*d - d*d/2). The stopping faces are radial.
    let inset = 1. - PI / 4.;
    let inset_squared = 5. / 3. - PI / 2.;
    for (selected, removed, tori) in [
        (&straight_only[..], 24. * inset, 0),
        (
            &with_corner[..],
            (24. + 3. * PI / 2.) * inset - PI / 4. * inset_squared,
            1,
        ),
    ] {
        let result = vertical
            .treat_edges_named(selected, fillet(1.), feature, Default::default())
            .unwrap();
        let expected = 10. * profile_area - removed;
        assert_eq!(result.solid_count().unwrap(), 1);
        near(result.volume_mm3().unwrap(), expected);
        closed_mesh(&result);
        let retained = assert_retained(&result);
        let opposite = rim
            .iter()
            .find(|edge| straight_at(edge.geometry, 20.))
            .unwrap();
        let opposite_length = |geometry| match geometry {
            Some(AnalyticGeometry::Line { a_mm, b_mm }) => (a_mm[0] - b_mm[0]).abs(),
            _ => 0.,
        };
        assert!(retained.elements.iter().any(|edge| {
            straight_at(edge.geometry, 20.)
                && opposite_length(edge.geometry) == opposite_length(opposite.geometry)
        }));
        let (text, imported) = step_text(&result);
        assert_eq!(text.matches("TOROIDAL_SURFACE").count(), tori);
        near(imported.volume_mm3().unwrap(), expected);
    }
    let oversized = vertical.treat_edges_named(&edges, fillet(4.), feature, Default::default());
    assert!(matches!(oversized, Err(error) if error.message.contains("too large for the radius")));
    let smooth = vertical
        .fillet_edges_with_smooth_runout_named(
            &straight_only,
            1.,
            feature,
            Default::default(),
            None,
        )
        .unwrap();
    let smooth_expected = unchanged - inset * (20. + 4. * 181. / 462.);
    assert_eq!(smooth.solid_count().unwrap(), 1);
    near(smooth.volume_mm3().unwrap(), smooth_expected);
    closed_mesh(&smooth);
    let retained = assert_retained(&smooth);
    for region in ["start", "middle", "end"] {
        let origin = Origin {
            source: feature,
            role: format!("smooth-runout/{region}"),
        };
        let face = retained
            .elements
            .iter()
            .find(|element| {
                element.key.kind == TopologyKind::Face && element.origins.contains(&origin)
            })
            .expect("individually named fillet face");
        let intent = GeometryIntent::capture(&retained, face.key).unwrap();
        assert!(
            matches!(resolve(&intent, &retained, 1), Resolution::Resolved { key, .. } if key == face.key)
        );
    }
    for (center, radius, sweep) in rim.iter().filter_map(|edge| match edge.geometry {
        Some(AnalyticGeometry::CircularArc {
            frame,
            radius_mm,
            sweep_rad,
            ..
        }) => Some((frame.origin_mm, radius_mm, sweep_rad.abs())),
        _ => None,
    }) {
        assert!(
            retained.elements.iter().any(|edge| matches!(
                edge.geometry,
                Some(AnalyticGeometry::CircularArc { frame, radius_mm, sweep_rad, .. })
                    if frame.origin_mm == center && (radius_mm - radius).abs() < 1e-8
                        && (sweep_rad.abs() - sweep).abs() < 1e-8
            )),
            "lost untreated arc at {center:?}"
        );
    }
    let (step, reopened) = step_text(&smooth);
    assert_eq!(step.matches("RATIONAL_B_SPLINE_SURFACE").count(), 2);
    near(reopened.volume_mm3().unwrap(), smooth_expected);
    let bottom_edge = source
        .elements
        .iter()
        .find(|edge| {
            matches!(
                edge.geometry,
                Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if [a_mm, b_mm].iter().all(|p| p[1] == 0. && p[2] == 0.)
            )
        })
        .unwrap();
    let bottom = vertical
        .fillet_edges_with_smooth_runout_named(
            &[TreatmentEdge {
                key: bottom_edge.key,
                origin: straight_only[0].origin.clone(),
            }],
            1.,
            feature,
            Default::default(),
            None,
        )
        .unwrap();
    near(bottom.volume_mm3().unwrap(), smooth_expected);
    closed_mesh(&bottom);
    let smooth_corner = vertical
        .fillet_edges_with_smooth_runout_named(&with_corner, 1., feature, Default::default(), None)
        .unwrap();
    assert_eq!(smooth_corner.solid_count().unwrap(), 1);
    closed_mesh(&smooth_corner);
    let equal_radius = vertical
        .treat_edges_named(&with_corner, fillet(3.), feature, Default::default())
        .unwrap();
    assert_eq!(equal_radius.solid_count().unwrap(), 1);
    assert!(equal_radius.volume_mm3().unwrap() < smooth_corner.volume_mm3().unwrap());
    closed_mesh(&equal_radius);
    let (text, imported) = step_text(&equal_radius);
    assert!(text.contains("B_SPLINE_SURFACE_WITH_KNOTS"));
    near(
        equal_radius.volume_mm3().unwrap(),
        imported.volume_mm3().unwrap(),
    );
    let bottom_corner = source
        .elements
        .iter()
        .find(|edge| {
            matches!(
                edge.geometry,
                Some(AnalyticGeometry::CircularArc { frame, .. }) if frame.origin_mm == [3., 3., 0.]
            )
        })
        .unwrap();
    let bottom_corner = vertical
        .treat_edges_named(
            &[
                TreatmentEdge {
                    key: bottom_corner.key,
                    origin: with_corner[1].origin.clone(),
                },
                TreatmentEdge {
                    key: bottom_edge.key,
                    origin: with_corner[0].origin.clone(),
                },
            ],
            fillet(3.),
            feature,
            Default::default(),
        )
        .unwrap();
    near(
        bottom_corner.volume_mm3().unwrap(),
        equal_radius.volume_mm3().unwrap(),
    );
    closed_mesh(&bottom_corner);
    assert_eq!(vertical.volume_mm3().unwrap(), unchanged);
}

#[test]
fn box_corner_with_vertical_and_both_top_edges_meets_in_a_sphere() {
    let (solid, owner) = box_solid([30, 20, 10]);
    let rect = rectangle(30., 20.);
    // Vertex 1 is (30, 0): its vertical edge and the two top edges there.
    let picks = [Pick::Side(1), Pick::Cap(10., 0), Pick::Cap(10., 1)];
    let result = treat(&solid, owner, &rect, &picks, fillet(2.)).unwrap();
    let rounded = vec![
        Seg::Line {
            a: [0., 0.],
            b: [28., 0.],
        },
        Seg::Arc {
            c: [28., 2.],
            a: [28., 0.],
            b: [30., 2.],
            cw: false,
        },
        Seg::Line {
            a: [30., 2.],
            b: [30., 20.],
        },
        Seg::Line {
            a: [30., 20.],
            b: [0., 20.],
        },
        Seg::Line {
            a: [0., 20.],
            b: [0., 0.],
        },
    ];
    let expected = oracle(
        &rounded,
        10.,
        2.,
        Kind::Fillet,
        &[true, true, true, false, false],
        &[false; 5],
    );
    near(result.volume_mm3().unwrap(), expected);
    let (text, imported) = step_text(&result);
    assert!(text.contains("SPHERICAL_SURFACE"));
    near(imported.volume_mm3().unwrap(), expected);
}

#[test]
fn unsupported_selections_refuse_in_plain_language() {
    let profile = corner_segment();
    let (solid, owner) = prism(&profile, 5.);
    let all = [Pick::Cap(5., 0), Pick::Cap(5., 1), Pick::Cap(5., 2)];
    // Larger than the body is tall.
    let error = treat(&solid, owner, &profile, &all, fillet(6.))
        .err()
        .unwrap();
    assert!(error.to_string().contains("too large"), "{error}");
    // An L-shaped profile has a concave corner between the two top edges.
    let l = {
        let p = [
            [0., 0.],
            [20., 0.],
            [20., 8.],
            [8., 8.],
            [8., 20.],
            [0., 20.],
        ];
        (0..6)
            .map(|i| Seg::Line {
                a: p[i],
                b: p[(i + 1) % 6],
            })
            .collect::<Vec<_>>()
    };
    let (solid, owner) = prism(&l, 5.);
    let error = treat(
        &solid,
        owner,
        &l,
        &[Pick::Cap(5., 2), Pick::Cap(5., 3)],
        fillet(1.),
    )
    .err()
    .unwrap();
    assert_eq!(error.kind, GeometryErrorKind::Unsupported);
    assert!(error.to_string().contains("concave"), "{error}");
    assert!(!error.to_string().contains("Rust"), "{error}");
}

/// A rectangle whose top side is a concave scallop: a clockwise arc about a
/// center above the profile.
fn scalloped() -> Vec<Seg> {
    let c = [10., 20.];
    vec![
        Seg::Line {
            a: [0., 0.],
            b: [20., 0.],
        },
        Seg::Line {
            a: [20., 0.],
            b: [20., 10.],
        },
        Seg::Arc {
            c,
            a: [20., 10.],
            b: [0., 10.],
            cw: true,
        },
        Seg::Line {
            a: [0., 10.],
            b: [0., 0.],
        },
    ]
}

#[test]
fn concave_arc_cap_edge_blends_outside_its_circle() {
    let profile = scalloped();
    let (solid, owner) = prism(&profile, 6.);
    for picks in [vec![2], vec![1, 2, 3], vec![0, 1, 2, 3]] {
        let mut mask = [false; 4];
        picks.iter().for_each(|&i| mask[i] = true);
        let selection: Vec<_> = picks.iter().map(|&i| Pick::Cap(6., i)).collect();
        for (kind, treatment) in [(Kind::Fillet, fillet(1.5)), (Kind::Chamfer, chamfer(1.5))] {
            let result = treat(&solid, owner, &profile, &selection, treatment)
                .unwrap_or_else(|e| panic!("{picks:?}: {e}"));
            let expected = oracle(&profile, 6., 1.5, kind, &mask, &[false; 4]);
            near(result.volume_mm3().unwrap(), expected);
            closed_mesh(&result);
            let (_, imported) = step_text(&result);
            near(imported.volume_mm3().unwrap(), expected);
        }
    }
}

/// CAD-458: a plate with round holes. The holes are full circles, each a
/// profile loop of its own.
const HOLES: [([f64; 2], f64); 2] = [([10., 10.], 4.), ([30., 10.], 3.)];

fn holed_plate(height: f64) -> (Solid, EntityId, Vec<Seg>) {
    let outer = rectangle(40., 20.);
    let id = EntityId::new();
    let origins: Vec<_> = (0..outer.len() + HOLES.len())
        .map(|i| Origin {
            source: id,
            role: format!("edge/{i}"),
        })
        .collect();
    let solid = Solid::rust_extrude_normal_profile_named(
        &CurvedProfile {
            frame: PlaneFrame::default(),
            outer: outer.iter().map(|s| s.curved()).collect(),
            holes: HOLES
                .iter()
                .map(|&(center, radius_mm)| vec![CurvedEdge2d::Circle { center, radius_mm }])
                .collect(),
        },
        height,
        id,
        &origins,
        Default::default(),
    )
    .unwrap();
    (solid, id, outer)
}

/// The volume of a round hole of radius `r` through height `height` whose
/// rim is treated at `rims` caps. The removed rim material is a ring swept
/// about the hole axis; by Pappus it is the section area times the path of
/// its centroid. The fillet section is a square of side `size` less a
/// quarter disc, whose centroid lies `size (10 - 3 pi) / (12 - 3 pi)` from
/// the hole wall; the chamfer section is a right triangle with its centroid
/// a third of the way out.
fn hole_volume(r: f64, height: f64, size: f64, kind: Kind, rims: usize) -> f64 {
    let (area, centroid) = match kind {
        Kind::Fillet => (
            size * size * (1. - PI / 4.),
            size * (10. - 3. * PI) / (12. - 3. * PI),
        ),
        Kind::Chamfer => (size * size / 2., size / 3.),
    };
    PI * r * r * height + rims as f64 * area * 2. * PI * (r + centroid)
}

/// Every closed circular edge of the topology about `center` at height `z`.
fn rim(solid: &Solid, owner: EntityId, center: [f64; 2], radius: f64, z: f64) -> TopologyKey {
    let snapshot = solid.topology_snapshot(owner, 0).unwrap();
    snapshot
        .elements
        .iter()
        .find(|e| {
            e.key.kind == TopologyKind::Edge
                && matches!(e.geometry, Some(AnalyticGeometry::CircularArc { frame, radius_mm, sweep_rad, .. })
                    if (frame.origin_mm[0] - center[0]).abs() < 1e-9
                        && (frame.origin_mm[1] - center[1]).abs() < 1e-9
                        && (frame.origin_mm[2] - z).abs() < 1e-9
                        && (radius_mm - radius).abs() < 1e-9
                        && (sweep_rad.abs() - 2. * PI).abs() < 1e-9)
        })
        .expect("hole rim")
        .key
}

/// Hole rims as `(hole, z)`.
type Rims<'a> = &'a [(usize, f64)];

/// Treat outer profile picks and hole rims together.
fn treat_with_rims(
    solid: &Solid,
    owner: EntityId,
    profile: &[Seg],
    picks: &[Pick],
    rims: Rims,
    treatment: EdgeTreatment,
) -> Result<Solid, GeometryError> {
    let (mut edges, feature) = select(solid, owner, profile, picks);
    for (n, &(hole, z)) in rims.iter().enumerate() {
        let (center, radius) = HOLES[hole];
        edges.push(TreatmentEdge {
            key: rim(solid, owner, center, radius, z),
            origin: Origin {
                source: feature,
                role: format!("rim/{n}"),
            },
        });
    }
    solid.treat_edges_named(&edges, treatment, feature, Default::default())
}

fn check_exact(result: &Solid, expected: f64) -> String {
    assert_eq!(result.solid_count().unwrap(), 1);
    near(result.volume_mm3().unwrap(), expected);
    closed_mesh(result);
    let (text, imported) = step_text(result);
    assert_eq!(imported.solid_count().unwrap(), 1);
    near(imported.volume_mm3().unwrap(), expected);
    text
}

#[test]
fn plate_with_round_holes_outer_cap_edges_fillet_and_chamfer() {
    let (solid, owner, outer) = holed_plate(10.);
    let top: Vec<_> = (0..4).map(|i| Pick::Cap(10., i)).collect();
    let both: Vec<_> = (0..4)
        .flat_map(|i| [Pick::Cap(10., i), Pick::Cap(0., i)])
        .collect();
    for (picks, bottom) in [(&top, [false; 4]), (&both, [true; 4])] {
        for (kind, treatment) in [(Kind::Fillet, fillet(2.)), (Kind::Chamfer, chamfer(2.))] {
            let result = treat(&solid, owner, &outer, picks, treatment).unwrap();
            let holes: f64 = HOLES
                .iter()
                .map(|&(_, r)| hole_volume(r, 10., 2., kind, 0))
                .sum();
            let expected = oracle(&outer, 10., 2., kind, &[true; 4], &bottom) - holes;
            let text = check_exact(&result, expected);
            if kind == Kind::Fillet && !bottom[0] {
                // Four line blends and the two untouched hole walls.
                assert_eq!(text.matches("CYLINDRICAL_SURFACE").count(), 6, "{text}");
            }
        }
    }
}

#[test]
fn round_hole_rims_fillet_as_tori_and_chamfer_as_cones() {
    let (solid, owner, outer) = holed_plate(10.);
    let none = [false; 4];
    let cases: [(Rims, [usize; 2]); 3] = [
        (&[(0, 10.)], [1, 0]),
        (&[(0, 10.), (0, 0.)], [2, 0]),
        (&[(0, 10.), (1, 10.), (1, 0.)], [1, 2]),
    ];
    for (rims, counts) in cases {
        for (kind, treatment, surface) in [
            (Kind::Fillet, fillet(1.5), "TOROIDAL_SURFACE"),
            (Kind::Chamfer, chamfer(1.5), "CONICAL_SURFACE"),
        ] {
            let result = treat_with_rims(&solid, owner, &outer, &[], rims, treatment)
                .unwrap_or_else(|e| panic!("{rims:?}: {e}"));
            let holes: f64 = HOLES
                .iter()
                .zip(counts)
                .map(|(&(_, r), count)| hole_volume(r, 10., 1.5, kind, count))
                .sum();
            let expected = oracle(&outer, 10., 1.5, kind, &none, &none) - holes;
            let text = check_exact(&result, expected);
            assert_eq!(text.matches(surface).count(), rims.len(), "{rims:?}");
        }
    }
}

#[test]
fn round_hole_rim_and_outer_cap_edges_together() {
    let (solid, owner, outer) = holed_plate(10.);
    let top: Vec<_> = (0..4).map(|i| Pick::Cap(10., i)).collect();
    for (kind, treatment) in [(Kind::Fillet, fillet(1.)), (Kind::Chamfer, chamfer(1.))] {
        let result = treat_with_rims(
            &solid,
            owner,
            &outer,
            &top,
            &[(0, 10.), (1, 10.)],
            treatment,
        )
        .unwrap();
        let holes: f64 = HOLES
            .iter()
            .map(|&(_, r)| hole_volume(r, 10., 1., kind, 1))
            .sum();
        check_exact(
            &result,
            oracle(&outer, 10., 1., kind, &[true; 4], &[false; 4]) - holes,
        );
    }
}

#[test]
fn plate_with_round_holes_vertical_outer_edges_round_and_bevel() {
    let (solid, owner, outer) = holed_plate(10.);
    let sides: Vec<_> = (0..4).map(Pick::Side).collect();
    let holes: f64 = HOLES.iter().map(|&(_, r)| PI * r * r * 10.).sum();
    let result = treat(&solid, owner, &outer, &sides, fillet(3.)).unwrap();
    let text = check_exact(&result, (800. - 4. * (1. - PI / 4.) * 9.) * 10. - holes);
    // Four rounded corners and the two untouched hole walls.
    assert_eq!(text.matches("CYLINDRICAL_SURFACE").count(), 6, "{text}");
    let result = treat(&solid, owner, &outer, &sides[..2], chamfer(2.)).unwrap();
    check_exact(&result, (800. - 2. * 2.) * 10. - holes);
    // Rounded corners with filleted top edges and a filleted hole rim.
    let mut picks = sides;
    picks.extend((0..4).map(|i| Pick::Cap(10., i)));
    let result = treat_with_rims(&solid, owner, &outer, &picks, &[(0, 10.)], fillet(2.)).unwrap();
    assert_eq!(result.solid_count().unwrap(), 1);
    closed_mesh(&result);
    let (text, imported) = step_text(&result);
    assert!(text.contains("SPHERICAL_SURFACE") && text.contains("TOROIDAL_SURFACE"));
    near(imported.volume_mm3().unwrap(), result.volume_mm3().unwrap());
}

#[test]
fn round_hole_treatments_that_do_not_fit_refuse_in_plain_language() {
    let (solid, owner, outer) = holed_plate(10.);
    // The 4 mm hole is 6 mm from the plate's front, back and left sides.
    for treatment in [fillet(6.5), chamfer(6.5)] {
        let error = treat_with_rims(&solid, owner, &outer, &[], &[(0, 10.)], treatment)
            .err()
            .expect("the rim treatment reaches the plate sides");
        assert_eq!(error.kind, GeometryErrorKind::Unsupported);
        assert!(error.message.contains("round hole too close"), "{error}");
        assert!(!error.message.contains("Rust"), "{error}");
    }
    // The outer blends close in on an untreated hole from the other side.
    let top: Vec<_> = (0..4).map(|i| Pick::Cap(10., i)).collect();
    let error = treat(&solid, owner, &outer, &top, fillet(6.5))
        .err()
        .unwrap();
    assert!(error.message.contains("round hole too close"), "{error}");
    // Taller than the plate.
    let error = treat_with_rims(
        &solid,
        owner,
        &outer,
        &[],
        &[(1, 10.), (1, 0.)],
        fillet(5.5),
    )
    .err()
    .unwrap();
    assert!(error.message.contains("too large"), "{error}");
}

/// CAD-455 refused this body because its profile has a round hole; CAD-458
/// treats it, and the hole stays untouched.
#[test]
fn a_profile_with_a_round_hole_fillets_its_cap_edge() {
    let outer = rectangle(40., 20.);
    let id = EntityId::new();
    let origins: Vec<_> = (0..outer.len() + 1)
        .map(|i| Origin {
            source: id,
            role: format!("edge/{i}"),
        })
        .collect();
    let solid = Solid::rust_extrude_normal_profile_named(
        &CurvedProfile {
            frame: PlaneFrame::default(),
            outer: outer.iter().map(|s| s.curved()).collect(),
            holes: vec![vec![CurvedEdge2d::Circle {
                center: [20., 10.],
                radius_mm: 4.,
            }]],
        },
        10.,
        id,
        &origins,
        Default::default(),
    )
    .unwrap();
    let result = treat(&solid, id, &outer, &[Pick::Cap(10., 0)], fillet(2.)).unwrap();
    let mask = [true, false, false, false];
    check_exact(
        &result,
        oracle(&outer, 10., 2., Kind::Fillet, &mask, &[false; 4]) - PI * 16. * 10.,
    );
}

/// The holed plate as the exact polygon prism that the Extrude command
/// builds from straight sketch edges and whole circles, swept up from
/// z = 0 or down from it.
fn polygon_plate(reverse: bool) -> (Solid, EntityId) {
    use multicad_kernel::rust_kernel::{Circle, polygon::PolygonPrism};
    let exact = |n| Rational::new(n, 1).unwrap();
    let prism = PolygonPrism::with_circular_holes(
        vec![
            [[0, 0], [40, 0], [40, 20], [0, 20]]
                .map(|p| p.map(exact))
                .to_vec(),
        ],
        vec![
            Circle::new([exact(10), exact(10)], exact(4)).unwrap(),
            Circle::new([exact(30), exact(10)], exact(3)).unwrap(),
        ],
        exact(10),
    )
    .unwrap();
    let id = EntityId::new();
    let origins: Vec<_> = (0..6)
        .map(|i| Origin {
            source: id,
            role: format!("edge/{i}"),
        })
        .collect();
    let solid = Solid::from_polygon_prism_sweep(
        prism,
        PlaneFrame::default(),
        reverse,
        id,
        &origins,
        &[false; 6],
        Default::default(),
    )
    .unwrap();
    (solid, id)
}

#[test]
fn polygon_prism_with_round_holes_treats_caps_rims_and_sides() {
    let outer = rectangle(40., 20.);
    let none = [false; 4];
    for reverse in [false, true] {
        let (solid, owner) = polygon_plate(reverse);
        let top = if reverse { 0. } else { 10. };
        let picks: Vec<_> = (0..4).map(|i| Pick::Cap(top, i)).collect();
        for (kind, treatment) in [(Kind::Fillet, fillet(1.5)), (Kind::Chamfer, chamfer(1.5))] {
            let result = treat_with_rims(&solid, owner, &outer, &picks, &[(0, top)], treatment)
                .unwrap_or_else(|e| panic!("reverse {reverse}: {e}"));
            let holes = hole_volume(4., 10., 1.5, kind, 1) + hole_volume(3., 10., 1.5, kind, 0);
            check_exact(
                &result,
                oracle(&outer, 10., 1.5, kind, &[true; 4], &none) - holes,
            );
        }
        let sides: Vec<_> = (0..4).map(Pick::Side).collect();
        let result = treat(&solid, owner, &outer, &sides, fillet(3.)).unwrap();
        let holes: f64 = HOLES.iter().map(|&(_, r)| PI * r * r * 10.).sum();
        check_exact(&result, (800. - 4. * (1. - PI / 4.) * 9.) * 10. - holes);
    }
}

use super::*;
use std::f64::consts::FRAC_1_SQRT_2;

const AXIAL: [P3; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
fn member_for(rings: Vec<Vec<P2>>, angle: f64, axes: [P3; 3]) -> Swept {
    Swept::new(&Geometry::new(rings, angle).unwrap(), [0.; 3], axes)
}

fn spans(actual: Vec<P2>, expected: &[P2]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?} vs {expected:?}");
    for (a, e) in actual.iter().flatten().zip(expected.iter().flatten()) {
        assert!((a - e).abs() < 1e-10, "{actual:?} vs {expected:?}");
    }
}

#[test]
fn signed_sweeps_clip_rays_to_both_cap_planes() {
    let cylinder = |angle| {
        member_for(
            vec![vec![[1., 0.], [5., 0.], [5., 4.], [1., 4.]]],
            angle,
            AXIAL,
        )
    };
    let narrow = cylinder(-9_f64.to_radians());
    let (sin, cos) = 9_f64.to_radians().portable_sin_cos();
    let line = |member: &Swept, x| member.line([x, 0., 2.], [0., 1., 0.]).unwrap().unwrap();
    spans(line(&narrow, 4.), &[[-4. * sin / cos, 0.]]);
    spans(narrow.sight([4., -0.1]).unwrap(), &[[0., 4.]]);
    assert!(narrow.sight([4., 0.1]).unwrap().is_empty());
    assert!(narrow.sight([4., 0.]).unwrap().is_empty());
    let reflex = cylinder(3. * FRAC_PI_2);
    spans(line(&reflex, 4.), &[[0., 3.]]);
    spans(line(&reflex, -4.), &[[-3., 3.]]);
    spans(
        line(&reflex, -0.5),
        &[
            [-24.75_f64.sqrt(), -0.75_f64.sqrt()],
            [0.75_f64.sqrt(), 24.75_f64.sqrt()],
        ],
    );
}

#[test]
fn full_steps_and_meridian_voids_leave_disjoint_material_spans() {
    let part = member_for(
        vec![
            vec![
                [0., 0.],
                [8., 0.],
                [8., 2.],
                [6., 2.],
                [6., 6.],
                [8., 6.],
                [8., 8.],
                [0., 8.],
            ],
            vec![[2., 1.], [2., 7.], [4., 7.], [4., 1.]],
        ],
        TAU,
        AXIAL,
    );
    spans(part.sight([0., 0.]).unwrap(), &[[0., 8.]]);
    spans(part.sight([7., 0.]).unwrap(), &[[0., 2.], [6., 8.]]);
    spans(part.sight([3., 0.]).unwrap(), &[[0., 1.], [7., 8.]]);
    // A ray in the plane of the shoulder only passes through the material
    // common to the sections immediately below and above it.
    spans(
        part.intervals([0., 0., 2.], [1., 0., 0.]),
        &[[-6., -4.], [-2., 2.], [4., 6.]],
    );
}

#[test]
fn oblique_partial_cone_has_one_interior_generator_and_four_elliptic_arcs() {
    let q = FRAC_1_SQRT_2;
    let part = member_for(
        vec![vec![[1., 0.], [4., 0.], [6., 4.], [1., 4.]]],
        FRAC_PI_2,
        [[q, 0., q], [0., 1., 0.], [-q, 0., q]],
    );
    // x = z+3, y = 1. The conical exit solves (z+3)^2+1 = (4+z/2)^2.
    let z = (22_f64.sqrt() - 2.) / 1.5;
    spans(
        part.sight([3. * q, 1.]).unwrap(),
        &[[3. * q, (2. * z + 3.) * q]],
    );
    let paths = part.candidates(0.01).unwrap();
    let mut outlines = 0;
    let mut arcs = 0;
    for candidate in &paths {
        if candidate.kind == Kind::Outline {
            outlines += 1;
            for (t, r) in [(0., 4.), (1., 6.)] {
                let [x, _, depth] = candidate.path.point(t);
                assert!(((x + depth) * q - r / 2.).abs() < 1e-10);
            }
        }
        if let Some(Curve::Ellipse(arc)) = candidate.path.paper([0., 1.]) {
            arcs += 1;
            assert!((arc.trim[1] - arc.trim[0] - FRAC_PI_2).abs() < 1e-10);
            assert!((arc.minor / arc.major - q).abs() < 1e-10);
        }
    }
    assert_eq!((outlines, arcs, paths.len()), (1, 4, 13));
}

#[test]
fn partial_revolution_in_a_mixed_scene_hides_only_its_occupied_sector() {
    use crate::{CurvedEdge2d, CurvedProfile, RevolutionAxis};
    use multicad_core::{document::EntityId, references::Origin};
    use multicad_rust_kernel::Rational;
    let policy = GeometryPolicy::default();
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        },
        outer: edges(&[[1., 0.], [5., 0.], [5., 2.], [1., 2.]])
            .map(|(a, b)| CurvedEdge2d::Line { a, b })
            .collect(),
        holes: vec![],
    };
    let origins: Vec<_> = (0..4)
        .map(|i| Origin {
            source: EntityId::new(),
            role: format!("side {i}"),
        })
        .collect();
    let part = Solid::rust_revolve_curved_profile_named(
        &profile,
        RevolutionAxis {
            origin_mm: [0.; 3],
            direction: [0., 0., 1.],
        },
        FRAC_PI_2,
        EntityId::new(),
        &origins,
        policy,
    )
    .unwrap();
    let witness = Solid::rust_box(
        2,
        [8, 1, 1].map(|n| Rational::new(n, 1).unwrap()),
        PlaneFrame {
            origin: [-4., 2., -3.],
            ..Default::default()
        },
        policy,
    )
    .unwrap();
    let inputs = [&part, &witness].map(|solid| DrawingSolid { solid, hatch: None });
    let vectors = project_drawing(
        &inputs,
        DrawingProjection {
            hidden_lines: true,
            ..Default::default()
        },
    )
    .unwrap();
    for (x, expected) in [(-2., VectorRole::Visible), (2., VectorRole::Hidden)] {
        assert!(vectors.iter().any(|v| {
            let VectorCurve::Line { a, b } = v.curve else {
                return false;
            };
            v.source_index == 1
                && v.role == expected
                && (a[1] - 2.).abs() < 1e-8
                && (b[1] - 2.).abs() < 1e-8
                && a[0].min(b[0]) < x
                && a[0].max(b[0]) > x
        }));
    }
}

#[test]
fn edge_on_reflex_rims_split_at_projected_extrema() {
    // Looking along +X, the paper coordinate r sin(theta) reverses at pi/2.
    let part = member_for(
        vec![vec![[2., 0.], [5., 0.], [5., 2.], [2., 2.]]],
        3. * FRAC_PI_2,
        [[0., 0., 1.], [1., 0., 0.], [0., 1., 0.]],
    );
    spans(part.sight([3., 1.]).unwrap(), &[[-4., 4.]]);
    spans(part.sight([-3., 1.]).unwrap(), &[[-4., 0.]]);
    let paths = part.candidates(0.01).unwrap();
    // Two pieces for each of the four rims, eight cap edges and two
    // generators (the opposite pair coincides with the end cap).
    assert_eq!(paths.len(), 18);
    for c in paths {
        let Some(Curve::Line([a, b])) = c.path.paper([0., 1.]) else {
            panic!("edge-on segment")
        };
        let mid = c.path.point(0.5);
        for i in 0..2 {
            assert!(mid[i] >= a[i].min(b[i]) - 1e-12 && mid[i] <= a[i].max(b[i]) + 1e-12);
        }
    }
}

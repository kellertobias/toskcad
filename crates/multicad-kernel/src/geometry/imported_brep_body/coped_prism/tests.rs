use super::*;

/// CHS 33.7 x 2.6 onto SHS 40 x 40 R4: wider than the 32 mm flat.
const RO: f64 = 33.7 / 2.;
const WALL: f64 = 2.6;

fn policy() -> GeometryPolicy {
    GeometryPolicy::default()
}

fn rel(actual: f64, expected: f64, bound: f64) {
    assert!(
        (actual - expected).abs() <= bound * expected.abs(),
        "{actual} != {expected} (rel {})",
        (actual - expected).abs() / expected.abs()
    );
}

fn names(feature: EntityId) -> CopedTubeNames {
    let origin = |role: &str| Origin {
        source: feature,
        role: role.into(),
    };
    CopedTubeNames {
        outer: origin("member.outer.0"),
        inner: origin("member.inner.0"),
        end: origin("member.end"),
        saddle: origin("connection.cope"),
    }
}

/// The SHS 40 R4 outside grown by `grow`, along x through the origin, its
/// first half extent along y.
fn shs(grow: f64) -> RoundedPrism {
    RoundedPrism {
        center_mm: [0.; 3],
        axis: [1., 0., 0.],
        x: [0., 1., 0.],
        half_extents_mm: [20. + grow; 2],
        corner_radius_mm: 4. + grow,
    }
}

fn square_branch(
    outer: f64,
    inner: Option<f64>,
    grow: f64,
    length: f64,
) -> Result<Solid, GeometryError> {
    let feature = EntityId::new();
    Solid::rust_coped_tube_on_rounded_prism(
        &PrismCopedTube {
            origin_mm: [0.; 3],
            axis: [0., 1., 0.],
            outer_radius_mm: outer,
            inner_radius_mm: inner,
            length_mm: length,
            envelope: shs(grow),
        },
        &names(feature),
        feature,
        policy(),
    )
}

/// The manufacturing mesh of the boundary certifies as closed.
fn closes(solid: &Solid) {
    solid
        .manufacturing_mesh_with_receipt(crate::MeshOptions::default())
        .unwrap();
}

/// Double-exponential quadrature on `[a, b]`; exact enough for the square
/// root end behaviour of the slice areas.
fn tanh_sinh(a: f64, b: f64, f: &dyn Fn(f64) -> f64) -> f64 {
    let (mid, half) = ((a + b) / 2., (b - a) / 2.);
    let h = 1. / 64.;
    let mut sum = 0.;
    for k in -224..=224 {
        let t = k as f64 * h;
        let u = FRAC_PI_2_F * t.portable_sinh();
        let x = u.portable_tanh();
        let w = FRAC_PI_2_F * t.portable_cosh() / u.portable_cosh().powi(2);
        if w > 0. && x.abs() < 1. {
            sum += w * f(mid + half * x);
        }
    }
    sum * h * half
}
const FRAC_PI_2_F: f64 = std::f64::consts::FRAC_PI_2;

/// Independent oracle for a branch along +y onto the prism `shs(grow)`:
/// slices across the receiving axis. At `x`, the branch wall occupies
/// `ri^2 <= x^2 + z^2 <= ro^2` and the kept part of each `z` line runs from
/// the rounded top `y(z)` of the grown section to the far end.
fn square_oracle(outer: f64, inner: f64, grow: f64, length: f64) -> f64 {
    let (top, inset, r) = (20. + grow, 16., 4. + grow);
    // Antiderivative of the section top along z >= 0.
    let rise = |z: f64| {
        if z <= inset {
            top * z
        } else {
            let s = (z - inset).min(r);
            top * inset
                + inset * (z - inset)
                + (s * (r * r - s * s).max(0.).sqrt() + r * r * (s / r).portable_asin()) / 2.
        }
    };
    let slice = |x: f64| {
        let zo = (outer * outer - x * x).max(0.).sqrt();
        let zi = (inner * inner - x * x).max(0.).sqrt();
        2. * (length * (zo - zi) - (rise(zo) - rise(zi)))
    };
    let mut cuts = vec![0., outer];
    if inner > 0. {
        cuts.push(inner);
    }
    for z in [inset] {
        for rho in [outer, inner] {
            if rho > z {
                cuts.push((rho * rho - z * z).sqrt());
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    2. * cuts
        .windows(2)
        .map(|w| tanh_sinh(w[0], w[1], &slice))
        .sum::<f64>()
}

#[test]
fn a_branch_wider_than_the_flat_wraps_onto_both_corner_arcs() {
    for grow in [0., 1.] {
        let coped = square_branch(RO, Some(RO - WALL), grow, 500.).unwrap();
        assert_eq!(coped.solid_count().unwrap(), 1);
        closes(&coped);
        // Both walls, the far end and one cope face on the grown outside.
        assert_eq!(coped.faces().unwrap().len(), 4);
        rel(
            coped.volume_mm3().unwrap(),
            square_oracle(RO, RO - WALL, grow, 500.),
            1e-9,
        );
        let r = 4. + grow;
        let low = 16. + (r * r - (RO - 16.).powi(2)).sqrt();
        let bounds = coped.bounds().unwrap();
        assert!((bounds.min[1] - low).abs() <= 1e-6, "{}", bounds.min[1]);
        assert!((bounds.max[1] - 500.).abs() <= 1e-6);
        assert!((bounds.max[2] - RO).abs() <= 1e-6);
    }
}

#[test]
fn a_solid_round_bar_copes_across_the_corner_seams() {
    let coped = square_branch(18., None, 0., 300.).unwrap();
    assert_eq!(coped.solid_count().unwrap(), 1);
    closes(&coped);
    // Wall, far end and the cope face.
    assert_eq!(coped.faces().unwrap().len(), 3);
    rel(
        coped.volume_mm3().unwrap(),
        square_oracle(18., 0., 0., 300.),
        1e-9,
    );
}

#[test]
fn a_branch_inside_the_flat_builds_the_same_boundary() {
    let coped = square_branch(13.45, Some(10.85), 0., 400.).unwrap();
    closes(&coped);
    assert_eq!(coped.faces().unwrap().len(), 4);
    rel(
        coped.volume_mm3().unwrap(),
        square_oracle(13.45, 10.85, 0., 400.),
        1e-9,
    );
}

#[test]
fn angled_branches_aimed_at_a_corner_build_and_integrate_themselves() {
    // Toward the (+y, +z) corner, then tilted along the receiving axis.
    for (tilt, aim) in [(90f64, 45f64), (60., 45.), (60., 30.), (75., 0.)] {
        let (st, ct) = tilt.to_radians().portable_sin_cos();
        let (sa, ca) = aim.to_radians().portable_sin_cos();
        let feature = EntityId::new();
        let coped = Solid::rust_coped_tube_on_rounded_prism(
            &PrismCopedTube {
                origin_mm: [0.; 3],
                axis: [ct, st * ca, st * sa],
                outer_radius_mm: RO,
                inner_radius_mm: Some(RO - WALL),
                length_mm: 400.,
                envelope: shs(0.),
            },
            &names(feature),
            feature,
            policy(),
        )
        .unwrap_or_else(|e| panic!("{tilt}° {aim}°: {e:?}"));
        assert_eq!(coped.solid_count().unwrap(), 1);
        closes(&coped);
        let area = PI * (RO * RO - (RO - WALL).powi(2));
        let volume = coped.volume_mm3().unwrap();
        assert!(volume < area * 400. && volume > area * (400. - 60.));
    }
}

#[test]
fn branches_past_the_side_short_or_parallel_are_refused() {
    let refused = |result: Result<Solid, GeometryError>| {
        let error = result.err().unwrap();
        assert_eq!(error.kind, GeometryErrorKind::Unsupported, "{error:?}");
        error.message
    };
    // CHS 42.4 is wider than the SHS 40 it would saddle.
    assert!(refused(square_branch(21.2, Some(18.6), 0., 500.)).contains("past the side"),);
    assert!(refused(square_branch(RO, Some(RO - WALL), 0., 30.)).contains("too short"));
    let feature = EntityId::new();
    assert!(
        refused(Solid::rust_coped_tube_on_rounded_prism(
            &PrismCopedTube {
                origin_mm: [0.; 3],
                axis: [1., 0.05, 0.],
                outer_radius_mm: RO,
                inner_radius_mm: None,
                length_mm: 500.,
                envelope: shs(0.),
            },
            &names(feature),
            feature,
            policy(),
        ))
        .contains("parallel")
    );
}

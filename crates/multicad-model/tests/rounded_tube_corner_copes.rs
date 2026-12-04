//! CAD-449: round branches coped onto rounded-corner rectangular tubes
//! where the branch does not fit one flat face: it reaches the corner arcs,
//! or it is aimed toward a corner. The Rust kernel fits the branch exactly
//! to the grown receiving outside (flats and corner cylinders); the native
//! solid is measured against independent volume oracles.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, AxisAnchor, BodyOutput, ConnectionDefinition, ConnectionKind, MemberDefinition,
        MemberPath, MemberRequest, length,
    },
};
use multicad_kernel::{GeometryPolicy, MeshOptions, Solid};
use multicad_model::{Compiler, Model};
use multicad_precision::PortableMath as _;

const PI: f64 = std::f64::consts::PI;
/// SHS 40×40×2 R4: half side and the inset of its corner arcs.
const HALF: f64 = 20.;
const INSET: f64 = 16.;
const CORNER: f64 = 4.;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn rel(a: f64, b: f64) {
    assert!(
        (a - b).abs() <= 1e-7 * b.abs().max(1.),
        "{a} != {b} (rel {:e})",
        (a - b).abs() / b.abs()
    );
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} != {b}");
}
fn profile(
    material: EntityId,
    name: &str,
    shape: ProfileShape,
    [width_mm, height_mm, wall]: [f64; 3],
    radius: Option<f64>,
) -> Entity {
    LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification: StockKind::Profile {
            saw_kerf_mm: None,
            standard_size: None,
            designation: name.into(),
            length_mm: 6000.,
            width_mm,
            height_mm,
            wall_mm: Some(wall),
            shape,
            section: None,
            corner_radius_mm: radius,
            web_mm: None,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap()
}
fn rounded_area(w: f64, h: f64, t: f64, r: f64) -> f64 {
    let ri = r - t;
    (w * h - (4. - PI) * r * r) - ((w - 2. * t) * (h - 2. * t) - (4. - PI) * ri * ri)
}

struct Fixture {
    s: Session,
    shs: EntityId,
    chs: EntityId,
}
fn fixture() -> Fixture {
    let mut s = Session::new(Document::new("Corner copes").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let shs = profile(
        steel.id,
        "SHS 40×40×2 R4",
        ProfileShape::Rectangular,
        [40., 40., 2.],
        Some(CORNER),
    );
    // Wider than the 32 mm flat of the SHS face: it reaches the arcs.
    let chs = profile(
        steel.id,
        "CHS 33.7×2.6",
        ProfileShape::Round,
        [33.7, 33.7, 2.6],
        None,
    );
    let ids = (shs.id, chs.id);
    s.commit(prepare_library(&s, 0, actor(), &[steel, shs, chs]).unwrap())
        .unwrap();
    Fixture {
        s,
        shs: ids.0,
        chs: ids.1,
    }
}
fn member(stock: EntityId, a: [f64; 3], b: [f64; 3]) -> MemberDefinition {
    MemberDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        stock,
        path: MemberPath::Points {
            start: a.map(length),
            end: b.map(length),
        },
        anchor: [AxisAnchor::Center; 2],
        rotation: None,
        extend_start: None,
        extend_end: None,
    }
}
fn create(s: &mut Session, requests: &[MemberRequest]) {
    let p = model::prepare_members(s, s.revision(), actor(), requests, None).unwrap();
    s.commit(p.prepared).unwrap();
}
fn cope(
    s: &mut Session,
    members: [EntityId; 2],
    gap: f64,
) -> (EntityId, Result<Model, multicad_model::ModelError>) {
    let (id, prepared) = model::prepare_connection(
        s,
        s.revision(),
        actor(),
        "Joint",
        &ConnectionDefinition {
            trim_to_stock: false,
            kind: ConnectionKind::Cope,
            members,
            gap: Some(length(gap)),
        },
    )
    .unwrap();
    let compiled = Compiler::default().compile(prepared.document(), s.revision() + 1);
    if compiled.is_ok() {
        s.commit(prepared).unwrap();
    }
    (id, compiled)
}
fn body(m: &Model, part: EntityId) -> &Solid {
    m.solid(m.snapshot().bodies[&part]).unwrap()
}
/// One closed solid whose manufacturing mesh closes and which survives a
/// STEP write and an independent re-import with the same volume.
fn assert_valid(solid: &Solid, volume: f64) {
    assert_eq!(solid.solid_count().unwrap(), 1);
    rel(solid.volume_mm3().unwrap(), volume);
    solid
        .manufacturing_mesh_with_receipt(MeshOptions::default())
        .unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("member.step");
    solid.write_step(&path).unwrap();
    let imported = Solid::import_rust_step(
        &std::fs::read_to_string(&path).unwrap(),
        EntityId::new(),
        GeometryPolicy::default(),
    )
    .unwrap();
    rel(imported.volume_mm3().unwrap(), volume);
}
/// Distance from a section point `(y, z)` of the rail (along x, centred on
/// the x axis) to the inset rectangle of its corner arcs.
fn inset_distance(y: f64, z: f64) -> f64 {
    let (dy, dz) = ((y.abs() - INSET).max(0.), (z.abs() - INSET).max(0.));
    (dy * dy + dz * dz).sqrt()
}
/// The least clearance of the solid's manufacturing-mesh vertices, which
/// lie on its exact faces, outside the rail section grown by `gap`.
fn clearance(solid: &Solid, gap: f64) -> f64 {
    let mesh = solid
        .manufacturing_mesh_with_receipt(MeshOptions::default())
        .unwrap()
        .mesh;
    mesh.vertices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| inset_distance(v[1], v[2]) - (CORNER + gap))
        .fold(f64::INFINITY, f64::min)
}

/// Double-exponential quadrature on `[a, b]`; exact enough for the square
/// root end behaviour of the slice areas.
fn tanh_sinh(a: f64, b: f64, f: &dyn Fn(f64) -> f64) -> f64 {
    let (mid, half) = ((a + b) / 2., (b - a) / 2.);
    let h = 1. / 64.;
    let mut sum = 0.;
    for k in -224..=224 {
        let t = f64::from(k) * h;
        let u = PI / 2. * t.portable_sinh();
        let x = u.portable_tanh();
        let w = PI / 2. * t.portable_cosh() / u.portable_cosh().powi(2);
        if w > 0. && x.abs() < 1. {
            sum += w * f(mid + half * x);
        }
    }
    sum * h * half
}

/// Oracle for a branch square to the rail along +y: slice across the rail
/// axis. At `x` from the branch axis the wall occupies
/// `ri^2 <= x^2 + z^2 <= ro^2`, and each `z` line keeps the branch from the
/// rounded top `y(z)` of the grown section to the far end at `length`.
pub(crate) fn square_oracle(outer: f64, inner: f64, gap: f64, length: f64) -> f64 {
    let (top, r) = (HALF + gap, CORNER + gap);
    let rise = |z: f64| {
        if z <= INSET {
            top * z
        } else {
            let s = (z - INSET).min(r);
            top * INSET
                + INSET * (z - INSET)
                + (s * (r * r - s * s).max(0.).sqrt() + r * r * (s / r).portable_asin()) / 2.
        }
    };
    let slice = |x: f64| {
        let zo = (outer * outer - x * x).max(0.).sqrt();
        let zi = (inner * inner - x * x).max(0.).sqrt();
        2. * (length * (zo - zi) - (rise(zo) - rise(zi)))
    };
    let mut cuts = vec![0., inner, outer];
    if outer > INSET {
        cuts.push((outer * outer - INSET * INSET).sqrt());
    }
    cuts.sort_by(f64::total_cmp);
    2. * cuts
        .windows(2)
        .map(|w| tanh_sinh(w[0], w[1], &slice))
        .sum::<f64>()
}

/// Composite 5-point Gauss-Legendre over `panels` equal panels.
fn composite(f: &dyn Fn(f64) -> f64, a: f64, b: f64, panels: u32) -> f64 {
    const X: [f64; 5] = [
        -0.906_179_845_938_664,
        -0.538_469_310_105_683,
        0.,
        0.538_469_310_105_683,
        0.906_179_845_938_664,
    ];
    const W: [f64; 5] = [
        0.236_926_885_056_189,
        0.478_628_670_499_366,
        0.568_888_888_888_889,
        0.478_628_670_499_366,
        0.236_926_885_056_189,
    ];
    let h = (b - a) / f64::from(panels);
    (0..panels)
        .map(|k| {
            let m = a + h * (f64::from(k) + 0.5);
            (0..5).map(|i| W[i] * f(m + h / 2. * X[i])).sum::<f64>() * h / 2.
        })
        .sum()
}

/// Where the section line `p + t d` leaves the grown SHS section: the
/// larger root of `dist(p + t d, inset square) = R`, a convex function of
/// `t`, found by golden-section search for its minimum and bisection.
fn leaves(p: [f64; 2], d: [f64; 2], r: f64) -> f64 {
    let f = |t: f64| inset_distance(p[0] + t * d[0], p[1] + t * d[1]) - r;
    let (mut lo, mut hi) = (-400., 400.);
    let g = (5f64.sqrt() - 1.) / 2.;
    while hi - lo > 1e-9 {
        let (a, b) = (hi - g * (hi - lo), lo + g * (hi - lo));
        if f(a) <= f(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    let (mut lo, mut hi) = ((lo + hi) / 2., 400.);
    assert!(f(lo) < 0., "the generator misses the rail");
    while hi - lo > 1e-12 * hi.abs().max(1.) {
        let m = (lo + hi) / 2.;
        if f(m) < 0. {
            lo = m;
        } else {
            hi = m;
        }
    }
    (lo + hi) / 2.
}

/// Oracle for any branch from `origin` along the unit `axis` to its far
/// end at `length`: `int int (length - t0) rho drho dtheta` with the exit
/// parameter `t0` of every wall generator found numerically.
fn generic_oracle(
    origin: [f64; 3],
    axis: [f64; 3],
    [inner, outer]: [f64; 2],
    gap: f64,
    length: f64,
) -> f64 {
    let pick = if axis[0].abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let d = (0..3).map(|i| pick[i] * axis[i]).sum::<f64>();
    let e1: [f64; 3] = {
        let v: [f64; 3] = std::array::from_fn(|i| pick[i] - d * axis[i]);
        let l = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        v.map(|x| x / l)
    };
    let e2 = [
        axis[1] * e1[2] - axis[2] * e1[1],
        axis[2] * e1[0] - axis[0] * e1[2],
        axis[0] * e1[1] - axis[1] * e1[0],
    ];
    let r = CORNER + gap;
    let t0 = |rho: f64, theta: f64| {
        let (s, c) = theta.portable_sin_cos();
        let p: [f64; 3] = std::array::from_fn(|i| origin[i] + rho * (c * e1[i] + s * e2[i]));
        leaves([p[1], p[2]], [axis[1], axis[2]], r)
    };
    // `t0` is C1 with kinks where it changes support, so the rule is
    // refined once and both results must agree far below the 1e-7 check.
    let integral = |[theta_panels, rho_panels]: [u32; 2]| {
        composite(
            &|theta| {
                composite(
                    &|rho| (length - t0(rho, theta)) * rho,
                    inner,
                    outer,
                    rho_panels,
                )
            },
            0.,
            2. * PI,
            theta_panels,
        )
    };
    let (coarse, fine) = (integral([128, 32]), integral([256, 64]));
    assert!(
        (coarse - fine).abs() <= 1e-9 * fine,
        "the oracle has not converged: {coarse} against {fine}"
    );
    fine
}

fn rail_and_branch(f: &mut Fixture, end: [f64; 3]) -> (EntityId, EntityId) {
    let rail = MemberRequest::new("Rail", member(f.shs, [0.; 3], [800., 0., 0.]));
    let branch = MemberRequest::new("Branch", member(f.chs, [400., 0., 0.], end));
    let ids = (rail.body, branch.body);
    create(&mut f.s, &[rail, branch]);
    ids
}

fn assert_cut_list(m: &Model, f: &Fixture, connection: EntityId, volume: f64) {
    let list = m.member_cut_list(f.s.document()).unwrap();
    let record = list.iter().find(|r| r.name == "Branch").unwrap();
    assert!(record.issues.is_empty(), "{:?}", record.issues);
    rel(record.volume_mm3, volume);
    assert_eq!(record.ends[0].kind, Some(ConnectionKind::Cope));
    assert_eq!(record.ends[0].connection, Some(connection));
}

#[test]
fn a_wide_round_branch_copes_onto_the_corner_arcs_of_a_rounded_shs() {
    let (outer, inner) = (33.7 / 2., 33.7 / 2. - 2.6);
    for gap in [0., 1.] {
        let mut f = fixture();
        let (pr, pb) = rail_and_branch(&mut f, [400., 500., 0.]);
        let (connection, compiled) = cope(&mut f.s, [pb, pr], gap);
        let m = compiled.unwrap_or_else(|e| panic!("gap {gap}: {e:?}"));
        let solid = body(&m, pb);
        let volume = square_oracle(outer, inner, gap, 500.);
        assert_valid(solid, volume);
        // The second oracle agrees: both are independent of the boundary.
        rel(
            generic_oracle([400., 0., 0.], [0., 1., 0.], [inner, outer], gap, 500.),
            volume,
        );
        // The wall's lowest points sit on the grown corner arcs.
        let r = CORNER + gap;
        let bounds = solid.bounds().unwrap();
        near(
            bounds.min[1],
            INSET + (r * r - (outer - INSET).powi(2)).sqrt(),
        );
        near(bounds.max[1], 500.);
        // Both walls, the far end and one cope face on the grown outside.
        assert_eq!(solid.faces().unwrap().len(), 4);
        // The rail is unchanged, and the branch stays outside its section
        // grown by the gap: it touches it, or clears it by the gap.
        rel(
            body(&m, pr).volume_mm3().unwrap(),
            rounded_area(40., 40., 2., 4.) * 800.,
        );
        assert!(clearance(solid, gap) >= -1e-9);
        assert_cut_list(&m, &f, connection, volume);
    }
}

#[test]
fn round_branches_aimed_at_a_corner_cope_onto_the_flats_and_the_arc() {
    let (outer, inner) = (33.7 / 2., 33.7 / 2. - 2.6);
    // Aimed toward the (+y, +z) corner, square to the rail and tilted.
    for (tilt, aim, gap) in [(90f64, 45f64, 0.), (60., 45., 1.), (70., 25., 0.)] {
        let (st, ct) = tilt.to_radians().portable_sin_cos();
        let (sa, ca) = aim.to_radians().portable_sin_cos();
        let axis = [ct, st * ca, st * sa];
        let mut f = fixture();
        let (pr, pb) = rail_and_branch(
            &mut f,
            std::array::from_fn(|i| [400., 0., 0.][i] + 500. * axis[i]),
        );
        let (connection, compiled) = cope(&mut f.s, [pb, pr], gap);
        let m = compiled.unwrap_or_else(|e| panic!("{tilt}° {aim}° gap {gap}: {e:?}"));
        let solid = body(&m, pb);
        let volume = generic_oracle([400., 0., 0.], axis, [inner, outer], gap, 500.);
        assert_valid(solid, volume);
        rel(
            body(&m, pr).volume_mm3().unwrap(),
            rounded_area(40., 40., 2., 4.) * 800.,
        );
        assert!(clearance(solid, gap) >= -1e-9);
        assert_cut_list(&m, &f, connection, volume);
    }
}

#[test]
fn a_wide_cope_at_the_end_of_a_rounded_rail_is_refused_at_the_connection() {
    // The rail ends at the branch: part of the cope would lie past its end.
    let mut f = fixture();
    let rail = MemberRequest::new("Rail", member(f.shs, [0.; 3], [400., 0., 0.]));
    let branch = MemberRequest::new("Branch", member(f.chs, [400., 0., 0.], [400., 500., 0.]));
    let (pr, pb) = (rail.body, branch.body);
    create(&mut f.s, &[rail, branch]);
    let before = f.s.document().clone();
    let (connection, compiled) = cope(&mut f.s, [pb, pr], 0.);
    let error = compiled
        .err()
        .expect("the cope past the rail end is refused");
    assert_eq!(error.entity, Some(connection));
    assert!(error.message.contains("run past"), "{}", error.message);
    assert_eq!(f.s.document(), &before);
}

//! CAD-447: mitre and cope cuts on rectangular tubes with rounded corners
//! (outside radius R, inside radius R − wall), built by the Rust kernel as
//! exact solids and measured on the native boundary.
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

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn rel(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-7 * b.abs().max(1.), "{a} != {b}");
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
            designation: name.into(),
            length_mm: 6000.,
            width_mm,
            height_mm,
            wall_mm: Some(wall),
            shape,
            section: None,
            corner_radius_mm: radius,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap()
}
/// Area of a rectangular tube whose outside corners have radius `r` and
/// inside corners `r − t`.
fn rounded_area(w: f64, h: f64, t: f64, r: f64) -> f64 {
    let ri = r - t;
    (w * h - (4. - PI) * r * r) - ((w - 2. * t) * (h - 2. * t) - (4. - PI) * ri * ri)
}
fn annulus(d: f64, t: f64) -> f64 {
    let (r, ri) = (d / 2., d / 2. - t);
    PI * (r * r - ri * ri)
}

struct Fixture {
    s: Session,
    shs: EntityId,
    rhs: EntityId,
    chs: EntityId,
    wide_chs: EntityId,
}
fn fixture() -> Fixture {
    let mut s = Session::new(Document::new("Rounded cuts").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let rect = ProfileShape::Rectangular;
    let shs = profile(steel.id, "SHS 40×40×2 R4", rect, [40., 40., 2.], Some(4.));
    let rhs = profile(steel.id, "RHS 60×40×3 R6", rect, [60., 40., 3.], Some(6.));
    let chs = profile(
        steel.id,
        "CHS 26.9×2.6",
        ProfileShape::Round,
        [26.9, 26.9, 2.6],
        None,
    );
    // Wider than the 32 mm flat of the SHS face: it would reach the arcs.
    let wide = profile(
        steel.id,
        "CHS 33.7×2.6",
        ProfileShape::Round,
        [33.7, 33.7, 2.6],
        None,
    );
    let ids = (shs.id, rhs.id, chs.id, wide.id);
    s.commit(prepare_library(&s, 0, actor(), &[steel, shs, rhs, chs, wide]).unwrap())
        .unwrap();
    Fixture {
        s,
        shs: ids.0,
        rhs: ids.1,
        chs: ids.2,
        wide_chs: ids.3,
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
/// Prepare a connection; return its id and the compiled result.
fn connect(
    s: &mut Session,
    kind: ConnectionKind,
    members: [EntityId; 2],
    gap: Option<f64>,
) -> (EntityId, Result<Model, multicad_model::ModelError>) {
    let (id, prepared) = model::prepare_connection(
        s,
        s.revision(),
        actor(),
        "Joint",
        &ConnectionDefinition {
            trim_to_stock: false,
            kind,
            members,
            gap: gap.map(length),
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
/// The solid is one closed shell: a single solid whose manufacturing mesh
/// closes, and which survives a STEP write and an independent re-import
/// with the same volume.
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
/// The range of signed distances of the solid's manufacturing-mesh
/// vertices, which lie on its exact faces, from a plane.
fn side(solid: &Solid, point: [f64; 3], normal: [f64; 3]) -> [f64; 2] {
    let mesh = solid
        .manufacturing_mesh_with_receipt(MeshOptions::default())
        .unwrap()
        .mesh;
    mesh.vertices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|v| (0..3).map(|i| (v[i] - point[i]) * normal[i]).sum::<f64>())
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], d| {
            [lo.min(d), hi.max(d)]
        })
}
/// The planar faces whose normal is parallel to `direction`.
fn planar_faces(solid: &Solid, direction: [f64; 3]) -> Vec<([f64; 3], f64)> {
    let unit = {
        let l = direction.iter().map(|x| x * x).sum::<f64>().sqrt();
        direction.map(|x| x / l)
    };
    solid
        .faces()
        .unwrap()
        .into_iter()
        .filter_map(|face| {
            let (origin, normal) = face.plane?;
            let d: f64 = (0..3).map(|i| normal[i] * unit[i]).sum();
            ((d.abs() - 1.).abs() <= 1e-12).then_some((origin, face.area_mm2))
        })
        .collect()
}

#[test]
fn rounded_shs_members_mitre_at_ninety_degrees_into_one_planar_face() {
    let mut f = fixture();
    // An L corner at (500, 0, 0): both members 500 mm to the meeting point.
    let a = MemberRequest::new("A", member(f.shs, [0.; 3], [500., 0., 0.]));
    let b = MemberRequest::new("B", member(f.shs, [500., 0., 0.], [500., 500., 0.]));
    let (pa, pb) = (a.body, b.body);
    create(&mut f.s, &[a, b]);
    let (_, compiled) = connect(&mut f.s, ConnectionKind::Miter, [pa, pb], None);
    let m = compiled.unwrap();
    let area = rounded_area(40., 40., 2., 4.);
    // The section is symmetric about the axis, so the mitred member holds
    // exactly the section along its 500 mm axis to the mitre plane.
    for part in [pa, pb] {
        assert_valid(body(&m, part), area * 500.);
    }
    let (sa, sb) = (body(&m, pa), body(&m, pb));
    // The cut face is one plane at 45° to both axes; it is the section
    // stretched by √2 across the mitre, and both members share it.
    for solid in [sa, sb] {
        let faces = planar_faces(solid, [1., 1., 0.]);
        assert_eq!(faces.len(), 1, "{faces:?}");
        let (origin, face_area) = faces[0];
        near(origin[0] - 500., -origin[1]);
        rel(face_area, area * 2f64.sqrt());
    }
    // The long point of the mitre is at the outside of the corner.
    let bounds = sa.bounds().unwrap();
    near(bounds.max[0], 520.);
    near(bounds.min[1], -20.);
    near(bounds.max[2] - bounds.min[2], 40.);
    // The two members meet on the mitre plane without overlapping: it
    // separates them.
    let n = [0.5f64.sqrt(), 0.5f64.sqrt(), 0.];
    let point = [500., 0., 0.];
    assert!(side(sa, point, n)[1] <= 1e-9);
    assert!(side(sb, point, n)[0] >= -1e-9);
    let list = m.member_cut_list(f.s.document()).unwrap();
    for name in ["A", "B"] {
        let record = list.iter().find(|r| r.name == name).unwrap();
        assert!(record.issues.is_empty(), "{:?}", record.issues);
        rel(record.volume_mm3, area * 500.);
        let end = record
            .ends
            .iter()
            .find(|e| e.kind == Some(ConnectionKind::Miter))
            .unwrap();
        near(end.angle_deg, 45.);
    }
}

#[test]
fn rounded_rhs_members_mitre_at_an_obtuse_corner() {
    let mut f = fixture();
    // A 120° corner: the second member turns 60° from the first.
    let (c, s) = (0.5, 3f64.sqrt() / 2.);
    let a = MemberRequest::new("A", member(f.rhs, [0.; 3], [400., 0., 0.]));
    let b = MemberRequest::new(
        "B",
        member(f.rhs, [400., 0., 0.], [400. + 400. * c, 400. * s, 0.]),
    );
    let (pa, pb) = (a.body, b.body);
    create(&mut f.s, &[a, b]);
    let (_, compiled) = connect(&mut f.s, ConnectionKind::Miter, [pa, pb], None);
    let m = compiled.unwrap();
    let area = rounded_area(60., 40., 3., 6.);
    for part in [pa, pb] {
        assert_valid(body(&m, part), area * 400.);
    }
    // The mitre plane halves the 60° turn: its normal, the sum of the two
    // member directions, lies at 30° to the first member.
    let normal = [(PI / 6.).portable_cos(), (PI / 6.).portable_sin(), 0.];
    for part in [pa, pb] {
        let faces = planar_faces(body(&m, part), normal);
        assert_eq!(faces.len(), 1, "{faces:?}");
        // The section stretched by 1 / cos 30° across the plane.
        rel(faces[0].1, area / (PI / 6.).portable_cos());
    }
    // The mitre plane through the corner separates the two members.
    assert!(side(body(&m, pa), [400., 0., 0.], normal)[1] <= 1e-9);
    assert!(side(body(&m, pb), [400., 0., 0.], normal)[0] >= -1e-9);
}

#[test]
fn round_branches_cope_onto_the_flat_face_of_a_rounded_shs() {
    for gap in [0., 1.] {
        for angle_deg in [90f64, 60.] {
            let mut f = fixture();
            let (c, s) = (
                angle_deg.to_radians().portable_cos(),
                angle_deg.to_radians().portable_sin(),
            );
            let rail = MemberRequest::new("Rail", member(f.shs, [0.; 3], [800., 0., 0.]));
            let branch = MemberRequest::new(
                "Branch",
                member(f.chs, [400., 0., 0.], [400. + 500. * c, 500. * s, 0.]),
            );
            let (pr, pb) = (rail.body, branch.body);
            create(&mut f.s, &[rail, branch]);
            let (connection, compiled) =
                connect(&mut f.s, ConnectionKind::Cope, [pb, pr], Some(gap));
            let m = compiled.unwrap_or_else(|e| panic!("{angle_deg}° gap {gap}: {e:?}"));
            // The branch stops on the receiving face at y = 20 + gap: along
            // its axis that leaves 500 − (20 + gap) / sin θ of the tube.
            let kept = 500. - (20. + gap) / s;
            let area = annulus(26.9, 2.6);
            let solid = body(&m, pb);
            assert_valid(solid, area * kept);
            let bounds = solid.bounds().unwrap();
            near(bounds.min[1], 20. + gap);
            // The cope face is the plane of the receiving face: one planar
            // face normal to y, the tube section stretched by 1 / sin θ.
            let faces = planar_faces(solid, [0., 1., 0.]);
            let cope = faces
                .iter()
                .find(|(origin, _)| (origin[1] - (20. + gap)).abs() <= 1e-9)
                .unwrap_or_else(|| panic!("{faces:?}"));
            rel(cope.1, area / s);
            // The rail is unchanged and ends at its face y = 20, so the
            // branch only touches it (or clears it by the gap).
            let rail = body(&m, pr);
            rel(
                rail.volume_mm3().unwrap(),
                rounded_area(40., 40., 2., 4.) * 800.,
            );
            near(rail.bounds().unwrap().max[1], 20.);
            assert!(side(solid, [0., 20. + gap, 0.], [0., 1., 0.])[0] >= -1e-9);
            let list = m.member_cut_list(f.s.document()).unwrap();
            let record = list.iter().find(|r| r.name == "Branch").unwrap();
            assert!(record.issues.is_empty(), "{:?}", record.issues);
            rel(record.volume_mm3, area * kept);
            assert_eq!(record.ends[0].kind, Some(ConnectionKind::Cope));
            assert_eq!(record.ends[0].connection, Some(connection));
        }
    }
}

#[test]
fn round_branches_that_reach_the_corner_arcs_cope_onto_them_at_the_connection() {
    let mut f = fixture();
    let rail = MemberRequest::new("Rail", member(f.shs, [0.; 3], [800., 0., 0.]));
    let branch = MemberRequest::new(
        "Branch",
        member(f.wide_chs, [400., 0., 0.], [400., 500., 0.]),
    );
    let (pr, pb) = (rail.body, branch.body);
    create(&mut f.s, &[rail, branch]);
    let (connection, compiled) = connect(&mut f.s, ConnectionKind::Cope, [pb, pr], None);
    let m = compiled.expect("the saddle over the arcs copes onto them");
    // The 33.7 mm branch is wider than the 32 mm flat: its outer wall at
    // x = ±16.85 lands on the 4 mm corner arcs centred at x = ±16, y = 16.
    let volume = crate::rounded_tube_corner_copes::square_oracle(16.85, 14.25, 0., 500.);
    let solid = body(&m, pb);
    assert_valid(solid, volume);
    near(
        solid.bounds().unwrap().min[1],
        16. + (16f64 - 0.85 * 0.85).sqrt(),
    );
    // The rail is unchanged.
    rel(
        body(&m, pr).volume_mm3().unwrap(),
        rounded_area(40., 40., 2., 4.) * 800.,
    );
    let list = m.member_cut_list(f.s.document()).unwrap();
    let record = list.iter().find(|r| r.name == "Branch").unwrap();
    assert!(record.issues.is_empty(), "{:?}", record.issues);
    assert_eq!(record.ends[0].kind, Some(ConnectionKind::Cope));
    assert_eq!(record.ends[0].connection, Some(connection));
}

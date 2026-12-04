//! CAD-445: standard-size channel and I/H members. A member of table stock
//! is the exact section with its root radii (and, for UPN, its tapered
//! flanges and toe radii) swept along the path, so its volume is the
//! tabulated area times its length; I/H members mitre and every size butts
//! square as the terminating member; files need the standard-size
//! capability.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, AxisAnchor, BodyOutput, ConnectionDefinition, ConnectionKind, MemberDefinition,
        MemberPath, MemberRequest, ProfileSection, length,
    },
    project_file::{self, ProjectFile},
};
use multicad_model::{Compiler, Model};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn rel(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-7 * b.abs().max(1.), "{a} != {b}");
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} != {b}");
}
fn compile(s: &Session) -> Model {
    Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
}
fn checked(s: &mut Session, prepared: Prepared) {
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    s.commit(prepared).unwrap();
}
const SIZES: [&str; 5] = ["IPE 200", "HE 200 B", "UPE 100", "UPN 100", "UPN 320"];
fn row(designation: &str) -> &'static TableSize {
    table_size(designation).unwrap()
}
/// The exact area of a table size, checked against its tabulated area.
fn area(designation: &str) -> f64 {
    let row = row(designation);
    let section = ProfileSection::from_stock(&Stock {
        material: EntityId::new(),
        paneling: None,
        specification: row.specification(6000.),
    })
    .unwrap();
    let exact = section.area_mm2();
    assert!((exact - row.area_cm2 * 100.).abs() <= row.area_rounding_mm2());
    exact
}
/// A session with steel stock of every size, and an SHS rail stock last.
fn session() -> (Session, Vec<EntityId>) {
    let mut s = Session::new(Document::new("Standard sections").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let mut entities = vec![];
    for designation in SIZES {
        entities.push(
            LibraryDefinition::Stock(Stock {
                material: steel.id,
                paneling: None,
                specification: row(designation).specification(6000.),
            })
            .entity(EntityId::new(), designation)
            .unwrap(),
        );
    }
    entities.push(
        LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Profile {
                saw_kerf_mm: None,
                designation: "SHS 100×100×5".into(),
                length_mm: 6000.,
                width_mm: 100.,
                height_mm: 100.,
                wall_mm: Some(5.),
                shape: ProfileShape::Rectangular,
                section: None,
                corner_radius_mm: None,
                web_mm: None,
                standard_size: None,
            },
        })
        .entity(EntityId::new(), "SHS 100×100×5")
        .unwrap(),
    );
    let ids = entities.iter().map(|e| e.id).collect();
    entities.insert(0, steel);
    s.commit(prepare_library(&s, 0, actor(), &entities).unwrap())
        .unwrap();
    (s, ids)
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
    checked(s, p.prepared);
}
fn volume(m: &Model, part: EntityId) -> f64 {
    m.solid(m.snapshot().bodies[&part])
        .unwrap()
        .volume_mm3()
        .unwrap()
}
fn connect(s: &Session, kind: ConnectionKind, members: [EntityId; 2]) -> Prepared {
    model::prepare_connection(
        s,
        s.revision(),
        actor(),
        "Joint",
        &ConnectionDefinition {
            trim_to_stock: false,
            kind,
            members,
            gap: None,
        },
    )
    .unwrap()
    .1
}

#[test]
fn standard_size_members_are_their_exact_tabulated_sections() {
    let (mut s, stocks) = session();
    let requests: Vec<_> = SIZES
        .iter()
        .zip(&stocks)
        .enumerate()
        .map(|(i, (name, stock))| {
            let y = 500. * i as f64;
            MemberRequest::new(*name, member(*stock, [0., y, 0.], [700., y, 0.]))
        })
        .collect();
    create(&mut s, &requests);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    for (request, name) in requests.iter().zip(SIZES) {
        let solid = m.solid(m.snapshot().bodies[&request.body]).unwrap();
        assert!(solid.uses_rust_geometry(), "{name}");
        rel(volume(&m, request.body), area(name) * 700.);
        let bounds = solid.bounds().unwrap();
        near(bounds.max[0] - bounds.min[0], 700.);
        let mut across = [bounds.max[1] - bounds.min[1], bounds.max[2] - bounds.min[2]];
        across.sort_by(f64::total_cmp);
        let mut expected = [row(name).width_mm, row(name).height_mm];
        expected.sort_by(f64::total_cmp);
        near(across[0], expected[0]);
        near(across[1], expected[1]);
        let record = list.iter().find(|r| r.name == name).unwrap();
        assert!(record.issues.is_empty(), "{name}: {:?}", record.issues);
        rel(record.volume_mm3, area(name) * 700.);
    }

    // Save and reopen; an application without the capability refuses the
    // file rather than building sharp-cornered sections.
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(STANDARD_SECTION_PROFILE_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let reopened = Compiler::default().compile(&opened.document, 0).unwrap();
    rel(volume(&reopened, requests[3].body), area("UPN 100") * 700.);
    let mut older = project_file::supported_capabilities();
    older.remove(STANDARD_SECTION_PROFILE_CAPABILITY);
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());
}

#[test]
fn standard_beams_mitre_and_channels_butt_as_the_terminating_member() {
    let (mut s, stocks) = session();
    // A square corner of two IPE 200: the doubly symmetric section keeps its
    // centroid on the mitre pivot, so each member keeps area × length.
    let a = MemberRequest::new("A", member(stocks[0], [0.; 3], [1000., 0., 0.]));
    let b = MemberRequest::new("B", member(stocks[0], [1000., 0., 0.], [1000., 800., 0.]));
    let (pa, pb) = (a.body, b.body);
    create(&mut s, &[a, b]);
    let prepared = connect(&s, ConnectionKind::Miter, [pa, pb]);
    checked(&mut s, prepared);
    let m = compile(&s);
    rel(volume(&m, pa), area("IPE 200") * 1000.);
    rel(volume(&m, pb), area("IPE 200") * 800.);
    let list = m.member_cut_list(s.document()).unwrap();
    for name in ["A", "B"] {
        let record = list.iter().find(|r| r.name == name).unwrap();
        assert!(record.issues.is_empty(), "{:?}", record.issues);
        assert!(
            record
                .ends
                .iter()
                .any(|e| e.kind == Some(ConnectionKind::Miter))
        );
    }

    // A UPN 100 post butted square onto an SHS 100 rail: 450 mm of post
    // remain above the rail face (500 mm path less half the rail).
    let rail = MemberRequest::new(
        "Rail",
        member(stocks[5], [0., 3000., 0.], [800., 3000., 0.]),
    );
    let post = MemberRequest::new(
        "Post",
        member(stocks[3], [400., 3000., 0.], [400., 3500., 0.]),
    );
    let (rail_part, post_part) = (rail.body, post.body);
    create(&mut s, &[rail, post]);
    let prepared = connect(&s, ConnectionKind::Butt, [post_part, rail_part]);
    checked(&mut s, prepared);
    let m = compile(&s);
    rel(volume(&m, post_part), area("UPN 100") * 450.);
    let list = m.member_cut_list(s.document()).unwrap();
    let post = list.iter().find(|r| r.name == "Post").unwrap();
    assert!(post.issues.is_empty(), "{:?}", post.issues);
    near(post.length_mm, 450.);
}

//! CAD-102: fixture tables and fixture setups for weldments. A table holds
//! a hole grid and a fixture inventory; a setup places a welded frame on
//! the table with authored or solver-placed fixtures. These tests author
//! them through the typed commands, round-trip them through project files
//! and check the refusals.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, ChainSegment, FixtureKind, FixturePosition, FixtureSetup, FixtureTable, FixtureType,
        FrameDefinition, FrameMemberRequest, FramePlane, FrameRequest, FrameSide, NodePosition,
        PlacedFixture, SetupScope, TableGrid, angle, length,
    },
    project_file::{self, ProjectFile},
};
use multicad_model::Compiler;

pub(crate) fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
pub(crate) fn checked(s: &mut Session, prepared: Prepared) {
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    s.commit(prepared).unwrap();
}
pub(crate) struct Bench {
    pub session: Session,
    pub frame: EntityId,
    pub parts: Vec<EntityId>,
}
/// A closed 1000 × 600 outside rectangle of SHS 40×40×2 in world XY with
/// four mitres, members Front, Right, Back and Left.
pub(crate) fn bench() -> Bench {
    let mut s = Session::new(Document::new("Fixtures").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let shs = LibraryDefinition::Stock(Stock {
        material: steel.id,
        paneling: None,
        specification: StockKind::Profile {
            saw_kerf_mm: None,
            standard_size: None,
            designation: "SHS 40×40×2".into(),
            length_mm: 6000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: Some(2.),
            shape: ProfileShape::Rectangular,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
        },
    })
    .entity(EntityId::new(), "SHS 40×40×2")
    .unwrap();
    let stock = shs.id;
    s.commit(prepare_library(&s, 0, actor(), &[steel, shs]).unwrap())
        .unwrap();
    let mut frame = FrameDefinition::new(FramePlane::xy());
    frame.side = FrameSide::Inner;
    let start = frame.add_node(NodePosition::Absolute {
        u: length(0.),
        v: length(0.),
        w: None,
    });
    let seg = |l: f64, a: f64| ChainSegment {
        length: length(l),
        angle: angle(a),
        rise: None,
    };
    let members = frame
        .add_chain(
            s.parameters(),
            start,
            &[seg(1000., 0.), seg(600., 90.), seg(1000., 180.)],
            true,
        )
        .unwrap();
    let id = EntityId::new();
    let requests: Vec<FrameMemberRequest> = members
        .iter()
        .zip(["Front", "Right", "Back", "Left"])
        .map(|(m, n)| FrameMemberRequest::new(*m, n, stock))
        .collect();
    let parts = requests.iter().map(|r| r.body).collect();
    let prepared = model::prepare_frame(
        &s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: id,
            name: "Frame".into(),
            definition: frame,
            members: requests,
        },
    )
    .unwrap()
    .prepared;
    checked(&mut s, prepared);
    Bench {
        session: s,
        frame: id,
        parts,
    }
}
pub(crate) struct Kit {
    pub peg: EntityId,
    pub stop: EntityId,
    pub spacer: EntityId,
}
/// A 1200 × 800 table with a 100 mm grid of Ø28 holes (12 × 8, first hole
/// 50 mm in), 8 Ø50 round pegs, 2 stops over 2 × 1 holes and 6 spacers.
pub(crate) fn table() -> (FixtureTable, Kit) {
    let kit = Kit {
        peg: EntityId::new(),
        stop: EntityId::new(),
        spacer: EntityId::new(),
    };
    (
        FixtureTable {
            grid: TableGrid {
                pitch_mm: [100., 100.],
                hole_diameter_mm: 28.,
                holes: [12, 8],
                first_hole_mm: [50., 50.],
            },
            size_mm: None,
            fixtures: vec![
                FixtureType {
                    id: kit.peg,
                    name: "Round peg Ø50".into(),
                    kind: FixtureKind::RoundPeg {
                        outer_diameter_mm: 50.,
                    },
                    height_mm: 50.,
                    quantity: 8,
                },
                FixtureType {
                    id: kit.stop,
                    name: "Stop 2×1".into(),
                    kind: FixtureKind::RectangularPeg {
                        holes: [2, 1],
                        size_mm: [150., 50.],
                    },
                    height_mm: 60.,
                    quantity: 2,
                },
                FixtureType {
                    id: kit.spacer,
                    name: "Spacer 10".into(),
                    kind: FixtureKind::Spacer {
                        thickness_mm: 10.,
                        length_mm: 40.,
                    },
                    height_mm: 30.,
                    quantity: 6,
                },
            ],
            notes: "D28 system table".into(),
        },
        kit,
    )
}
pub(crate) fn add_table(s: &mut Session, table: &FixtureTable) -> EntityId {
    let (id, prepared) =
        model::prepare_fixture_table(s, s.revision(), actor(), None, "Table", table).unwrap();
    checked(s, prepared);
    id
}
pub(crate) fn peg(mark: &str, kind: EntityId, hole: [u32; 2]) -> PlacedFixture {
    PlacedFixture::new(
        mark,
        kind,
        FixturePosition::Hole {
            hole,
            quarter_turn: false,
        },
    )
}
fn refused_setup(s: &Session, setup: &FixtureSetup) -> String {
    model::prepare_fixture_setup(s, s.revision(), actor(), None, "Setup", setup)
        .map(|_| ())
        .expect_err("the setup is refused")
        .to_string()
}

#[test]
fn table_grid_inventory_and_authored_fixtures_round_trip_in_the_project() {
    let Bench {
        session: mut s,
        frame,
        parts,
    } = bench();
    let project = ProjectFile::new(s.document().clone()).unwrap();
    // The extension is optional: a weldment without a table needs neither
    // capability.
    assert!(
        !project
            .capabilities()
            .contains(model::FIXTURE_TABLE_CAPABILITY)
    );
    assert!(
        !project
            .capabilities()
            .contains(model::FIXTURE_SETUP_CAPABILITY)
    );
    let (t, kit) = table();
    assert_eq!(t.size(), [1200., 800.]);
    let table_id = add_table(&mut s, &t);
    let weld_free = model::fixture_tables(s.document()).count();
    assert_eq!(weld_free, 1);

    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.placement.position_mm = [75., 125.];
    setup.notes = "Front member down first".into();
    let mut f1 = peg("F1", kit.peg, [0, 1]);
    f1.member = Some(parts[3]);
    f1.notes = "Left member, outside".into();
    let mut f2 = PlacedFixture::new(
        "F2",
        kit.stop,
        FixturePosition::Hole {
            hole: [3, 0],
            quarter_turn: false,
        },
    );
    f2.height_mm = Some(45.);
    let f3 = PlacedFixture::new(
        "F3",
        kit.spacer,
        FixturePosition::Free {
            center_mm: [70., 300.],
            angle_deg: 0.,
        },
    );
    setup.fixtures = vec![f1, f2, f3];
    let (setup_id, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), None, "Setup A", &setup).unwrap();
    checked(&mut s, prepared);
    assert_eq!(
        model::read_fixture_setup(s.document(), setup_id).unwrap(),
        setup
    );
    assert_eq!(
        model::setup_parts(s.document(), &setup).unwrap().len(),
        parts.len()
    );

    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(model::FIXTURE_TABLE_CAPABILITY)
    );
    assert!(
        project
            .capabilities()
            .contains(model::FIXTURE_SETUP_CAPABILITY)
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
    assert_eq!(
        model::read_fixture_table(&opened.document, table_id).unwrap(),
        t
    );
    let reopened = model::read_fixture_setup(&opened.document, setup_id).unwrap();
    assert_eq!(reopened, setup);
    assert_eq!(reopened.fixtures[1].height(&t.fixtures[1]), 45.);
    assert_eq!(reopened.fixtures[0].height(&t.fixtures[0]), 50.);
    for capability in [
        model::FIXTURE_TABLE_CAPABILITY,
        model::FIXTURE_SETUP_CAPABILITY,
    ] {
        let mut older = project_file::supported_capabilities();
        older.remove(capability);
        assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());
    }

    // Editing the setup keeps its identity.
    setup.fixtures[0].position = FixturePosition::Hole {
        hole: [0, 2],
        quarter_turn: false,
    };
    let (same, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(setup_id), "Setup A", &setup)
            .unwrap();
    checked(&mut s, prepared);
    assert_eq!(same, setup_id);
    assert_eq!(
        model::read_fixture_setup(s.document(), setup_id).unwrap(),
        setup
    );
}

#[test]
fn hole_centers_and_fixture_outlines_follow_the_grid() {
    let (t, kit) = table();
    assert_eq!(model::hole_center(&t.grid, [0, 0]), [50., 50.]);
    assert_eq!(model::hole_center(&t.grid, [11, 7]), [1150., 750.]);
    let outline = |kind: EntityId, position: FixturePosition| {
        model::fixture_outline(&t, t.fixture(kind).unwrap(), &position).unwrap()
    };
    assert_eq!(
        outline(
            kit.peg,
            FixturePosition::Hole {
                hole: [2, 3],
                quarter_turn: false
            }
        ),
        model::Outline::Circle {
            center: [250., 350.],
            radius_mm: 25.
        }
    );
    // A 2 × 1 stop is centered between its holes; a quarter turn runs it
    // along y.
    let stop = outline(
        kit.stop,
        FixturePosition::Hole {
            hole: [2, 3],
            quarter_turn: false,
        },
    );
    assert_eq!(stop.center(), [300., 350.]);
    assert_eq!(
        stop.points(),
        vec![[225., 325.], [375., 325.], [375., 375.], [225., 375.]]
    );
    let turned = outline(
        kit.stop,
        FixturePosition::Hole {
            hole: [2, 3],
            quarter_turn: true,
        },
    );
    assert_eq!(turned.center(), [250., 400.]);
    assert_eq!(
        turned.points(),
        vec![[225., 325.], [275., 325.], [275., 475.], [225., 475.]]
    );
}

#[test]
fn setups_refuse_fixtures_the_table_cannot_hold() {
    let Bench {
        session: mut s,
        frame,
        parts,
    } = bench();
    let (t, kit) = table();
    let table_id = add_table(&mut s, &t);
    let base = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    let with = |fixtures: Vec<PlacedFixture>| FixtureSetup {
        fixtures,
        ..base.clone()
    };
    let cases: Vec<(FixtureSetup, &str)> = vec![
        (with(vec![peg("F1", kit.peg, [12, 0])]), "not on the table"),
        (
            with(vec![peg("F1", kit.peg, [1, 1]), peg("F2", kit.peg, [1, 1])]),
            "both use hole (1, 1)",
        ),
        (
            with(vec![peg("F1", kit.peg, [1, 1]), peg("F1", kit.peg, [2, 1])]),
            "used twice",
        ),
        (
            with(
                (0..9)
                    .map(|i| peg(&format!("F{i}"), kit.peg, [i, 0]))
                    .collect(),
            ),
            "the setup uses more",
        ),
        (
            with(vec![peg("F1", kit.stop, [11, 0])]),
            "runs off the grid",
        ),
        (with(vec![peg("F1", kit.spacer, [1, 1])]), "not in a hole"),
        (
            with(vec![PlacedFixture::new(
                "F1",
                kit.peg,
                FixturePosition::Free {
                    center_mm: [0., 0.],
                    angle_deg: 0.,
                },
            )]),
            "sits in a table hole",
        ),
        (
            with(vec![peg("F1", EntityId::new(), [1, 1])]),
            "does not have",
        ),
        (with(vec![peg(" ", kit.peg, [1, 1])]), "needs an ID"),
    ];
    for (setup, expected) in cases {
        let message = refused_setup(&s, &setup);
        assert!(message.contains(expected), "{expected}: {message}");
    }
    // The scope must be a frame or weldment member Parts.
    let message = refused_setup(
        &s,
        &FixtureSetup::new(table_id, SetupScope::Frame { frame: table_id }),
    );
    assert!(message.contains("weldment frame"), "{message}");
    let message = refused_setup(
        &s,
        &FixtureSetup::new(
            table_id,
            SetupScope::Parts {
                parts: vec![table_id],
            },
        ),
    );
    assert!(message.contains("member Parts only"), "{message}");
    // A fixture locates a Part of its own setup.
    let mut other = FixtureSetup::new(
        table_id,
        SetupScope::Parts {
            parts: vec![parts[0]],
        },
    );
    let mut f = peg("F1", kit.peg, [1, 1]);
    f.member = Some(parts[1]);
    other.fixtures = vec![f];
    let message = refused_setup(&s, &other);
    assert!(message.contains("not in its setup"), "{message}");

    // Tables refuse impossible grids and inventories.
    let refuse_table = |t: &FixtureTable| {
        model::prepare_fixture_table(&s, s.revision(), actor(), None, "T", t)
            .map(|_| ())
            .expect_err("refused")
            .to_string()
    };
    let mut bad = t.clone();
    bad.grid.hole_diameter_mm = 120.;
    assert!(refuse_table(&bad).contains("smaller than the grid pitch"));
    let mut bad = t.clone();
    bad.grid.holes = [0, 8];
    assert!(refuse_table(&bad).contains("holes along each axis"));
    let mut bad = t.clone();
    bad.size_mm = Some([1000., 800.]);
    assert!(refuse_table(&bad).contains("on the table top"));
    let mut bad = t.clone();
    bad.fixtures[0].kind = FixtureKind::RoundPeg {
        outer_diameter_mm: 20.,
    };
    assert!(refuse_table(&bad).contains("narrower than the table holes"));
    let mut bad = t.clone();
    bad.fixtures[1].kind = FixtureKind::RectangularPeg {
        holes: [1, 1],
        size_mm: [50., 50.],
    };
    assert!(refuse_table(&bad).contains("at least two holes"));
    let mut bad = t.clone();
    bad.fixtures[1].kind = FixtureKind::RectangularPeg {
        holes: [3, 1],
        size_mm: [150., 50.],
    };
    assert!(refuse_table(&bad).contains("smaller than the holes it spans"));
    let mut bad = t.clone();
    bad.fixtures[2].name = bad.fixtures[0].name.clone();
    assert!(refuse_table(&bad).contains("distinct names"));
}

#[test]
fn a_table_edit_cannot_strand_the_fixtures_of_its_setups() {
    let Bench {
        session: mut s,
        frame,
        ..
    } = bench();
    let (mut t, kit) = table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.fixtures = vec![peg("F1", kit.peg, [11, 7]), peg("F2", kit.peg, [10, 7])];
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), None, "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let edit = |s: &Session, t: &FixtureTable| {
        model::prepare_fixture_table(s, s.revision(), actor(), Some(table_id), "Table", t)
            .err()
            .map(|e| e.to_string())
    };
    t.fixtures[0].quantity = 1;
    assert!(edit(&s, &t).unwrap().contains("the setup uses more"));
    t.fixtures[0].quantity = 8;
    t.grid.holes = [11, 8];
    assert!(edit(&s, &t).unwrap().contains("not on the table"));
    t.grid.holes = [12, 8];
    t.fixtures.remove(0);
    assert!(edit(&s, &t).unwrap().contains("does not have"));
}

// ---- Manual placement: footprints, contacts and findings ------------------

use multicad_core::drawings::{WeldSide, WeldSymbol};
use multicad_core::model::{
    AxisAnchor, BodyOutput, ConnectionDefinition, ConnectionKind, MemberDefinition, MemberPath,
    MemberRequest, SequenceDefinition, SequenceStep, WeldDefinition,
};

fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} != {b}");
}
fn compile(s: &Session) -> multicad_model::Model {
    Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
}
pub(crate) fn add_setup(s: &mut Session, setup: &FixtureSetup) -> EntityId {
    let (id, prepared) =
        model::prepare_fixture_setup(s, s.revision(), actor(), None, "Setup", setup).unwrap();
    checked(s, prepared);
    id
}
/// Corners' x and y extents of a footprint.
fn extents(m: &model::MemberFootprint) -> [f64; 4] {
    let xs: Vec<f64> = m.outline.iter().map(|c| c[0]).collect();
    let ys: Vec<f64> = m.outline.iter().map(|c| c[1]).collect();
    [
        xs.iter().cloned().fold(f64::INFINITY, f64::min),
        ys.iter().cloned().fold(f64::INFINITY, f64::min),
        xs.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
        ys.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
    ]
}
fn footprint<'a>(r: &'a multicad_model::FixtureReport, name: &str) -> &'a model::MemberFootprint {
    r.members.iter().find(|m| m.name == name).unwrap()
}
fn assert_extents(m: &model::MemberFootprint, expected: [f64; 4]) {
    for (a, b) in extents(m).into_iter().zip(expected) {
        near(a, b);
    }
}

#[test]
fn footprints_follow_the_frame_placement_measured_from_the_member_solids() {
    let Bench {
        session: mut s,
        frame,
        ..
    } = bench();
    let (t, _) = table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.placement.position_mm = [75., 75.];
    let id = add_setup(&mut s, &setup);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    assert_eq!(report.members.len(), 4);
    assert_eq!(report.guidance, model::SETUP_GUIDANCE);
    assert!(report.guidance.contains("authored setup guidance"));
    assert!(report.guidance.contains("No distortion, strength"));
    // The 1000 × 600 outside rectangle, mitred, moved by (75, 75).
    assert_extents(footprint(&report, "Front"), [75., 75., 1075., 115.]);
    assert_extents(footprint(&report, "Right"), [1035., 75., 1075., 675.]);
    assert_extents(footprint(&report, "Back"), [75., 635., 1075., 675.]);
    assert_extents(footprint(&report, "Left"), [75., 75., 115., 675.]);
    for m in &report.members {
        near(m.z_mm[0], 0.);
        near(m.z_mm[1], 40.);
    }
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    assert_eq!(report.analysis.objective.missing_contacts, 8);
    // Mitred ends: the exact trapezoid, outside 1000 mm, inside 920 mm.
    let front = footprint(&report, "Front");
    assert!(report.members.iter().all(|m| m.exact));
    assert_eq!(front.outline.len(), 4);
    near(front.length(), 1000.);
    let inner: Vec<f64> = front
        .outline
        .iter()
        .filter(|p| (p[1] - 115.).abs() < 1e-6)
        .map(|p| p[0])
        .collect();
    assert_eq!(inner.len(), 2);
    near((inner[0] - inner[1]).abs(), 920.);

    // A quarter turn, a lift and a flip move every footprint rigidly.
    setup.placement = model::FramePlacement {
        position_mm: [700., 75.],
        rotation_deg: 90.,
        flip: false,
        lift_mm: 20.,
    };
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    assert_extents(footprint(&report, "Front"), [660., 75., 700., 1075.]);
    assert_extents(footprint(&report, "Back"), [100., 75., 140., 1075.]);
    for m in &report.members {
        near(m.z_mm[0], 20.);
        near(m.z_mm[1], 60.);
    }
    // 1075 mm runs past the 800 mm table.
    assert!(
        report
            .findings
            .iter()
            .any(|f| f == "Front reaches past the table edge"),
        "{:?}",
        report.findings
    );
    setup.placement = model::FramePlacement {
        position_mm: [75., 675.],
        rotation_deg: 0.,
        flip: true,
        lift_mm: 0.,
    };
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    // Turned over about x: Front now lies at the far side.
    assert_extents(footprint(&report, "Front"), [75., 635., 1075., 675.]);
    near(footprint(&report, "Front").z_mm[0], 0.);
}

#[test]
fn manual_fixtures_report_contacts_spread_and_interferences() {
    let Bench {
        session: mut s,
        frame,
        parts,
    } = bench();
    let (t, kit) = table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.placement.position_mm = [75., 75.];
    // Ø50 pegs at x = 50 touch the Left outside face at x = 75 exactly.
    let mut f1 = peg("F1", kit.peg, [0, 1]);
    f1.member = Some(parts[3]);
    let f2 = peg("F2", kit.peg, [0, 6]);
    // A peg at (150, 50) touches the Front outside face at y = 75.
    let f3 = peg("F3", kit.peg, [1, 0]);
    // Inside the frame a peg at (150, 150) is 10 mm clear of both faces.
    let mut f4 = peg("F4", kit.peg, [1, 1]);
    f4.member = Some(parts[0]);
    setup.fixtures = vec![f1, f2, f3, f4];
    let id = add_setup(&mut s, &setup);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    let a = &report.analysis;
    let contacts =
        |i: usize| -> Vec<EntityId> { a.fixtures[i].contacts.iter().map(|c| c.part).collect() };
    assert_eq!(contacts(0), vec![parts[3]]);
    assert_eq!(contacts(1), vec![parts[3]]);
    assert_eq!(contacts(2), vec![parts[0]]);
    assert!(contacts(3).is_empty());
    near(a.fixtures[0].contacts[0].gap_mm, 0.);
    // The Left member is held at y = 150 and y = 650 of 75…675.
    let spread = |part: EntityId| {
        a.objective
            .spread
            .iter()
            .find(|(p, _)| *p == part)
            .unwrap()
            .1
    };
    near(spread(parts[3]), 500. / 600.);
    near(spread(parts[0]), 0.);
    // Left has two, Front one, Right and Back none.
    assert_eq!(a.objective.missing_contacts, 5);
    assert_eq!(a.objective.fixtures_used, 4);
    assert_eq!(a.findings, vec!["F4 does not touch Front".to_owned()]);

    // Within the contact tolerance a gap still counts.
    setup.placement.position_mm = [75.4, 75.];
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    near(report.analysis.fixtures[0].contacts[0].gap_mm, 0.4);
    setup.placement.position_mm = [75.6, 75.];
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    assert!(report.analysis.fixtures[0].contacts.is_empty());

    // Moved 15 mm toward the pegs, the frame runs into them.
    setup.placement.position_mm = [60., 75.];
    let mut stop = PlacedFixture::new(
        "F5",
        kit.stop,
        FixturePosition::Hole {
            hole: [3, 0],
            quarter_turn: false,
        },
    );
    stop.notes = "Stop under Front".into();
    let spacer = PlacedFixture::new(
        "F6",
        kit.spacer,
        FixturePosition::Free {
            center_mm: [400., 30.],
            angle_deg: 90.,
        },
    );
    setup.fixtures.extend([stop, spacer]);
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    let findings = &report.analysis.findings;
    for expected in [
        "F1 overlaps Left by 15.000 mm",
        "F2 overlaps Left by 15.000 mm",
        "F5 and F6 overlap by",
    ] {
        assert!(
            findings.iter().any(|f| f.starts_with(expected)),
            "{expected}: {findings:?}"
        );
    }
    // A short peg under a lifted frame neither touches nor overlaps it.
    setup.placement.position_mm = [60., 75.];
    setup.placement.lift_mm = 55.;
    let (_, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, prepared);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    assert!(
        !report
            .analysis
            .findings
            .iter()
            .any(|f| f.starts_with("F1 overlaps"))
    );
    assert!(report.analysis.fixtures[0].contacts.is_empty());
}

/// A 1000 × 600 outside rectangle of point-path SHS members, mitred at the
/// corners, with welds W1–W4 in the sequence W2, W1, W4, W3.
pub(crate) struct Welded {
    pub session: Session,
    pub parts: Vec<EntityId>,
    pub welds: Vec<EntityId>,
}
pub(crate) fn welded() -> Welded {
    let Bench { mut session, .. } = bench();
    let s = &mut session;
    let stock = s
        .document()
        .entities()
        .find(|e| e.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let corners = [[20., 20.], [980., 20.], [980., 580.], [20., 580.]];
    let requests: Vec<MemberRequest> = (0..4)
        .zip(["South", "East", "North", "West"])
        .map(|(i, name)| {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            MemberRequest::new(
                name,
                MemberDefinition {
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    stock,
                    path: MemberPath::Points {
                        start: [length(a[0]), length(a[1]), length(20.)],
                        end: [length(b[0]), length(b[1]), length(20.)],
                    },
                    anchor: [AxisAnchor::Center; 2],
                    rotation: None,
                    extend_start: None,
                    extend_end: None,
                },
            )
        })
        .collect();
    let parts: Vec<EntityId> = requests.iter().map(|r| r.body).collect();
    let p = model::prepare_members(s, s.revision(), actor(), &requests, None).unwrap();
    checked(s, p.prepared);
    let mut welds = vec![];
    for i in 0..4 {
        let (c, p) = model::prepare_connection(
            s,
            s.revision(),
            actor(),
            &format!("Corner {}", i + 1),
            &ConnectionDefinition {
                trim_to_stock: false,
                kind: ConnectionKind::Miter,
                members: [parts[i], parts[(i + 1) % 4]],
                gap: None,
            },
        )
        .unwrap();
        checked(s, p);
        let (w, p) = model::prepare_weld(
            s,
            s.revision(),
            actor(),
            &WeldDefinition {
                connection: c,
                mark: format!("W{}", i + 1),
                symbol: WeldSymbol::Fillet,
                side: WeldSide::Arrow,
                size: Some(length(3.)),
                length: None,
                all_around: true,
                field: false,
                process: "135 MAG".into(),
                notes: String::new(),
                frame_joint: None,
            },
        )
        .unwrap();
        checked(s, p);
        welds.push(w);
    }
    let order = [1, 0, 3, 2];
    let (_, p) = model::prepare_sequence(
        s,
        s.revision(),
        actor(),
        None,
        "Tack sequence",
        &SequenceDefinition {
            steps: order
                .iter()
                .map(|i| SequenceStep {
                    weld: welds[*i],
                    note: if *i == 1 {
                        "Tack first".into()
                    } else {
                        String::new()
                    },
                })
                .collect(),
        },
    )
    .unwrap();
    checked(s, p);
    Welded {
        session,
        parts,
        welds,
    }
}

#[test]
fn welds_of_the_setup_are_located_on_the_table_in_sequence_order() {
    let Welded {
        session: mut s,
        parts,
        welds,
    } = welded();
    let (t, kit) = table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(
        table_id,
        SetupScope::Parts {
            parts: parts.clone(),
        },
    );
    setup.placement.position_mm = [75., 75.];
    let mut f = peg("F1", kit.peg, [0, 1]);
    f.member = Some(parts[3]);
    f.welds = vec![welds[3]];
    f.notes = "Remove after W4".into();
    setup.fixtures = vec![f];
    let id = add_setup(&mut s, &setup);
    let report = compile(&s).fixture_report(s.document(), id).unwrap();
    assert_extents(footprint(&report, "South"), [75., 75., 1075., 115.]);
    let marks: Vec<(&str, Option<usize>)> = report
        .welds
        .iter()
        .map(|w| (w.mark.as_str(), w.step))
        .collect();
    assert_eq!(
        marks,
        vec![
            ("W2", Some(1)),
            ("W1", Some(2)),
            ("W4", Some(3)),
            ("W3", Some(4))
        ]
    );
    // Joints at the path corners (20, 20, 20) … moved by (75, 75), seated
    // so the member undersides lie on the table.
    let w1 = report.welds.iter().find(|w| w.mark == "W1").unwrap();
    near(w1.position_mm[0], 980. + 75.);
    near(w1.position_mm[1], 20. + 75.);
    near(w1.position_mm[2], 20.);
    assert_eq!(report.welds[0].step_note, "Tack first");
    assert!(
        report.analysis.findings.is_empty(),
        "{:?}",
        report.analysis.findings
    );
    // A fixture cannot refer to something that is not a weld.
    setup.fixtures[0].welds = vec![parts[0]];
    let message = refused_setup(&s, &setup);
    assert!(message.contains("missing weld"), "{message}");
}

// ---- Plans on drawing pages ------------------------------------------------

#[test]
fn fixture_plans_draw_locations_and_weld_steps_on_svg_pdf_and_dxf_pages() {
    use multicad_core::drawings::{
        self, AnnotationKind, DraftGeometry, Orientation, Page, PaperSize, dxf, pdf, render, svg,
    };
    use multicad_model::{PlanPlacement, fixture_plan_annotations, is_fixture_plan_annotation};
    let Welded {
        session: mut s,
        parts,
        welds,
    } = welded();
    let (t, kit) = table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(
        table_id,
        SetupScope::Parts {
            parts: parts.clone(),
        },
    );
    setup.placement.position_mm = [75., 75.];
    let mut f1 = peg("F1", kit.peg, [0, 1]);
    f1.member = Some(parts[3]);
    f1.welds = vec![welds[3]];
    f1.notes = "Remove after W4".into();
    let mut f2 = PlacedFixture::new(
        "F2",
        kit.stop,
        FixturePosition::Hole {
            hole: [3, 0],
            quarter_turn: false,
        },
    );
    f2.height_mm = Some(45.);
    setup.fixtures = vec![f1, f2];
    let setup_id = add_setup(&mut s, &setup);
    let report = compile(&s).fixture_report(s.document(), setup_id).unwrap();
    let placement = PlanPlacement {
        origin_mm: [20., 190.],
        scale: 0.2,
        table_mm: [20., 200.],
    };
    let plan = fixture_plan_annotations(s.document(), &report, placement).unwrap();
    assert!(
        plan.iter()
            .all(|a| is_fixture_plan_annotation(setup_id, a.id))
    );
    assert!(!is_fixture_plan_annotation(EntityId::new(), plan[0].id));
    // Placing again gives the same identities, so it replaces in place.
    let again = fixture_plan_annotations(s.document(), &report, placement).unwrap();
    assert_eq!(plan, again);
    // 96 holes as circles; peg F1 at (50, 150) is drawn at 1:5 from the
    // origin at (20, 190).
    let circles: Vec<([f64; 2], f64)> = plan
        .iter()
        .filter_map(|a| match &a.kind {
            AnnotationKind::Draft {
                geometry: DraftGeometry::Circle { center, radius_mm },
                ..
            } => Some((*center, *radius_mm)),
            _ => None,
        })
        .collect();
    let holes = circles
        .iter()
        .filter(|(_, r)| (*r - 2.8).abs() < 1e-9)
        .count();
    assert_eq!(holes, 96);
    assert!(circles.iter().any(|(c, r)| (c[0] - 30.).abs() < 1e-9
        && (c[1] - 160.).abs() < 1e-9
        && (*r - 5.).abs() < 1e-9));
    let notes: Vec<&str> = plan
        .iter()
        .filter_map(|a| match &a.kind {
            AnnotationKind::Note { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    for expected in ["F1", "F2", "W2 (1)", "W1 (2)", "W4 (3)", "W3 (4)"] {
        assert!(notes.contains(&expected), "{expected}: {notes:?}");
    }
    assert!(notes.contains(&model::SETUP_GUIDANCE));
    let tables: Vec<(&String, &Vec<Vec<String>>)> = plan
        .iter()
        .filter_map(|a| match &a.kind {
            AnnotationKind::Table { title, rows, .. } => Some((title, rows)),
            _ => None,
        })
        .collect();
    assert_eq!(tables[0].0, "Fixture locations — Setup");
    assert_eq!(
        tables[0].1[0],
        [
            "F1",
            "Round peg Ø50 (Ø50)",
            "0,1",
            "50",
            "150",
            "50",
            "West",
            "W4",
            "Remove after W4"
        ]
        .map(String::from)
        .to_vec()
    );
    assert_eq!(
        tables[0].1[1][2..6],
        ["3,0", "400", "50", "45"].map(String::from)
    );
    assert_eq!(tables[1].0, "Weld sequence on the table");
    assert_eq!(tables[1].1[0][0..2], ["1", "W2"].map(String::from));
    assert_eq!(tables[1].1[2][5], "F1");

    // The plan is ordinary page content: the page validates and the SVG,
    // PDF and drawing-DXF writers draw it.
    let mut page = Page::new("1");
    page.settings.paper = PaperSize::A3;
    page.settings.orientation = Orientation::Landscape;
    page.settings.title_block = false;
    page.annotations = plan;
    let (book, p) =
        drawings::prepare_create(&s, s.revision(), actor(), "Fixture plan", Some(page)).unwrap();
    checked(&mut s, p);
    let e = compile(&s)
        .drawings(s.document(), s.revision(), &Default::default())
        .unwrap();
    let page_id = drawings::read(s.document(), book).unwrap().pages[0].id;
    let rendered = render::render_page(s.document(), s.revision(), book, page_id, &e).unwrap();
    let texts: Vec<&str> = rendered.texts.iter().map(|t| t.text.as_str()).collect();
    for expected in [
        "F1",
        "W2 (1)",
        "Fixture locations — Setup",
        "Remove after W4",
    ] {
        assert!(texts.contains(&expected), "{expected}");
    }
    assert!(rendered.arcs.iter().any(|a| a.layer == render::Layer::Draft
        && (a.center[0] - 30.).abs() < 1e-9
        && (a.center[1] - 160.).abs() < 1e-9
        && (a.radius_mm - 5.).abs() < 1e-9));
    let svg = svg::page_svg(s.document(), s.revision(), book, page_id, &e).unwrap();
    assert!(svg.contains("Fixture locations") && svg.contains("W2 (1)"));
    assert!(svg.contains("authored setup guidance"));
    let dxf = dxf::render_dxf(&rendered, 1., 4);
    assert!(dxf.contains("W2 (1)") && dxf.contains("Fixture locations"));
    let pdf = pdf::book_pdf(s.document(), s.revision(), &[(book, page_id)], &e).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
}

// ---- Auto-solver -----------------------------------------------------------

/// The table with 50 mm spacers for the measured solver case.
fn solver_table() -> (FixtureTable, Kit) {
    let (mut t, kit) = table();
    t.fixtures[2].kind = FixtureKind::Spacer {
        thickness_mm: 50.,
        length_mm: 40.,
    };
    t.fixtures[2].quantity = 4;
    (t, kit)
}
fn hole_of(f: &PlacedFixture) -> Option<[u32; 2]> {
    match f.position {
        FixturePosition::Hole { hole, .. } => Some(hole),
        FixturePosition::Free { .. } => None,
    }
}

/// The measured case. The 1000 × 600 outside frame lies at (75, 75) on a
/// 100 mm grid with holes from 50 mm: the Left and Front outside faces
/// (x = 75, y = 75) are tangent to Ø50 pegs in the first column and row;
/// the Right and Back faces (x = 1075, y = 675) are 50 mm short of pegs in
/// the next column and row out, so each needs a 50 mm spacer. The best
/// solution holds every member twice at its outermost reachable points:
/// Front by a peg at x = 1050 and a 2 × 1 stop over holes 0–1 whose face
/// reaches the corner (stations 975 and 50, spread 925 / 1000), Back by
/// pegs with spacers at x = 150 and 1050 (spread 900 / 1000), Left and
/// Right at y = 150 and 650 (spread 500 / 600), with no gap left: 7 pegs,
/// 1 stop and 4 spacers.
#[test]
fn the_solver_holds_every_member_twice_at_maximum_spread() {
    let Bench {
        session: mut s,
        frame,
        parts,
    } = bench();
    let (t, kit) = solver_table();
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.placement.position_mm = [75., 75.];
    let id = add_setup(&mut s, &setup);
    let m = compile(&s);
    let solved = m.solve_fixture_setup(s.document(), id, true).unwrap();
    let o = &solved.objective;
    assert_eq!(o.missing_contacts, 0);
    near(o.total_gap_mm, 0.);
    assert_eq!(solved.added, 12);
    assert_eq!(o.fixtures_used, 12);
    let spread = |part: EntityId| o.spread.iter().find(|(p, _)| *p == part).unwrap().1;
    let [front, right, back, left] = [parts[0], parts[1], parts[2], parts[3]];
    near(spread(front), 0.925);
    near(spread(back), 0.9);
    near(spread(left), 500. / 600.);
    near(spread(right), 500. / 600.);
    near(o.total_spread(), 1.825 + 1000. / 600.);
    assert!(solved.findings.is_empty(), "{:?}", solved.findings);
    let pegs: Vec<([u32; 2], Option<EntityId>)> = solved
        .fixtures
        .iter()
        .filter_map(|f| hole_of(f).map(|h| (h, f.member)))
        .collect();
    let mut holes: Vec<[u32; 2]> = pegs.iter().map(|(h, _)| *h).collect();
    holes.sort();
    assert_eq!(
        holes,
        vec![
            [0, 0],
            [0, 1],
            [0, 6],
            [1, 7],
            [10, 0],
            [10, 7],
            [11, 1],
            [11, 6]
        ]
    );
    let stops: Vec<[u32; 2]> = solved
        .fixtures
        .iter()
        .filter(|f| f.fixture == kit.stop)
        .filter_map(hole_of)
        .collect();
    assert_eq!(stops, vec![[0, 0]]);
    for (hole, member) in &pegs {
        // Pegs behind spacers locate nothing themselves.
        if matches!(hole, [_, 7] | [11, _]) {
            assert_eq!(*member, None, "{hole:?}");
            continue;
        }
        let expected = match hole {
            [_, 0] => front,
            [_, 7] => back,
            [0, _] => left,
            _ => right,
        };
        assert_eq!(*member, Some(expected), "{hole:?}");
    }
    // Spacers stand between the outer pegs and the Right and Back faces.
    let spacers: Vec<[f64; 2]> = solved
        .fixtures
        .iter()
        .filter_map(|f| match f.position {
            FixturePosition::Free { center_mm, .. } => Some(center_mm),
            _ => None,
        })
        .collect();
    assert_eq!(spacers.len(), 4);
    let spacer_members: Vec<Option<EntityId>> = solved
        .fixtures
        .iter()
        .filter(|f| f.fixture == kit.spacer)
        .map(|f| f.member)
        .collect();
    assert_eq!(
        spacer_members.iter().filter(|m| **m == Some(back)).count(),
        2
    );
    assert_eq!(
        spacer_members.iter().filter(|m| **m == Some(right)).count(),
        2
    );
    assert!(
        solved
            .fixtures
            .iter()
            .filter(|f| f.fixture == kit.peg && f.member.is_none())
            .all(|f| f.notes.starts_with("Backs spacer F"))
    );
    for c in &spacers {
        let at_right =
            (c[0] - 1100.).abs() < 1e-6 && [150., 650.].iter().any(|y| (c[1] - y).abs() < 1e-6);
        let at_back =
            (c[1] - 700.).abs() < 1e-6 && [150., 1050.].iter().any(|x| (c[0] - x).abs() < 1e-6);
        assert!(at_right || at_back, "{c:?}");
    }
    assert!(
        solved
            .fixtures
            .iter()
            .all(|f| f.placed_by == model::PlacedBy::Solver)
    );
    let marks: Vec<&str> = solved.fixtures.iter().map(|f| f.mark.as_str()).collect();
    assert_eq!(marks.len(), 12);
    assert!(marks.contains(&"F1") && marks.contains(&"F12"));

    // Committed, the setup reports the same objective; solving again is
    // deterministic and replaces the solver's own fixtures.
    setup.fixtures = solved.fixtures.clone();
    let (_, p) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), Some(id), "Setup", &setup).unwrap();
    checked(&mut s, p);
    let m = compile(&s);
    let report = m.fixture_report(s.document(), id).unwrap();
    assert_eq!(report.analysis.objective, solved.objective);
    let again = m.solve_fixture_setup(s.document(), id, true).unwrap();
    let positions = |r: &model::SolveResult| -> Vec<FixturePosition> {
        r.fixtures.iter().map(|f| f.position.clone()).collect()
    };
    assert_eq!(positions(&again), positions(&solved));
    // Kept, nothing is missing, so nothing is added.
    let kept = m.solve_fixture_setup(s.document(), id, false).unwrap();
    assert_eq!(kept.added, 0);
}

#[test]
fn the_solver_keeps_authored_fixtures_and_reports_what_the_inventory_cannot_hold() {
    let Bench {
        session: mut s,
        frame,
        parts,
    } = bench();
    let (mut t, kit) = solver_table();
    // Only 6 pegs and no spacers: Right and Back cannot be reached.
    t.fixtures[0].quantity = 6;
    t.fixtures[2].quantity = 0;
    let table_id = add_table(&mut s, &t);
    let mut setup = FixtureSetup::new(table_id, SetupScope::Frame { frame });
    setup.placement.position_mm = [75., 75.];
    let mut authored = peg("A1", kit.peg, [0, 3]);
    authored.notes = "Kept".into();
    setup.fixtures = vec![authored.clone()];
    let id = add_setup(&mut s, &setup);
    let solved = compile(&s)
        .solve_fixture_setup(s.document(), id, true)
        .unwrap();
    assert_eq!(solved.fixtures[0], authored);
    // Left: A1 at y = 350 and one more; Front twice; Right and Back none.
    assert_eq!(solved.objective.missing_contacts, 4);
    let left = solved
        .objective
        .spread
        .iter()
        .find(|(p, _)| *p == parts[3])
        .unwrap()
        .1;
    // A1 at station 325 and the farthest other hole, y = 650 (station 25).
    near(left, 300. / 600.);
    // Stops are not used where pegs reach: they add no spread.
    let used: Vec<EntityId> = solved.fixtures.iter().map(|f| f.fixture).collect();
    assert!(used.iter().filter(|f| **f == kit.peg).count() <= 6);
    assert!(!used.contains(&kit.spacer));
    // The objective is compared lexicographically.
    let better = model::Objective {
        missing_contacts: 3,
        spread: vec![],
        total_gap_mm: 9.,
        fixtures_used: 20,
    };
    assert!(better.better_than(&solved.objective));
    assert!(!solved.objective.better_than(&better));
}

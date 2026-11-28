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
        specification: StockKind::Profile {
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
        .err()
        .expect("the setup is refused")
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
            .err()
            .expect("refused")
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

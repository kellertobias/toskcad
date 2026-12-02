//! CAD-102 with the real native worker: the Drawings fixture editor gets a
//! setup report, auto-places fixtures and places the plan on a page.
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Entity, EntityData},
    drawings::{self, AnnotationKind},
    materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{
        self, ChainSegment, FixtureSetup, FrameDefinition, FrameMemberRequest, FramePlane,
        FrameRequest, FrameSide, NodePosition, SetupScope, angle, length,
    },
};
use multicad_ui::drawings::{DrawingEditor, DrawingTool};
use std::time::{Duration, Instant};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
/// A 1000 × 600 outside SHS 40 frame placed at (75, 75) on the editor's
/// default table (8 Ø50 pegs, 2 stops, 6 spacers of 10 mm).
fn bench(editor: &mut DrawingEditor) -> (Session, EntityId) {
    let mut s = Session::new(Document::new("Fixtures").unwrap()).unwrap();
    let steel = Entity::new(
        "Steel",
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
            designation: "SHS 40".into(),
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
    .entity(EntityId::new(), "SHS 40")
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
    let prepared = model::prepare_frame(
        &s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: id,
            name: "Frame".into(),
            definition: frame,
            members: members
                .iter()
                .zip(["Front", "Right", "Back", "Left"])
                .map(|(m, n)| FrameMemberRequest::new(*m, n, stock))
                .collect(),
        },
    )
    .unwrap()
    .prepared;
    s.commit(prepared).unwrap();
    editor.save_fixture_table(&mut s, Channel::Ui).unwrap();
    let table = model::fixture_tables(s.document()).next().unwrap().id;
    let mut setup = FixtureSetup::new(table, SetupScope::Frame { frame: id });
    setup.placement.position_mm = [75., 75.];
    let (setup_id, prepared) =
        model::prepare_fixture_setup(&s, s.revision(), actor(), None, "Setup", &setup).unwrap();
    s.commit(prepared).unwrap();
    editor.select_fixture_setup(&s, Some(setup_id)).unwrap();
    (s, setup_id)
}
fn until(
    editor: &mut DrawingEditor,
    session: &mut Session,
    done: impl Fn(&DrawingEditor, &Session) -> bool,
) {
    let start = Instant::now();
    while !done(editor, session) {
        assert!(
            start.elapsed() < Duration::from_secs(120),
            "native fixture result timed out"
        );
        editor.tick_fixtures(session);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn the_drawings_fixture_editor_solves_and_places_a_plan_with_the_native_worker() {
    let mut editor = DrawingEditor::default();
    editor.set_backend_factory(Arc::new(|| {
        Box::new(Backend::with_geometry_backend(GeometryBackend::Rust))
    }));
    let (mut session, setup) = bench(&mut editor);
    editor
        .invoke(&mut session, DrawingTool::AddPage, Channel::Ui)
        .unwrap();

    let revision = session.revision();
    editor.auto_place_fixtures(&session).unwrap();
    until(&mut editor, &mut session, |_, s| s.revision() > revision);
    let solved = model::read_fixture_setup(session.document(), setup).unwrap();
    assert!(!solved.fixtures.is_empty());
    assert!(
        solved
            .fixtures
            .iter()
            .all(|f| f.placed_by == model::PlacedBy::Solver)
    );

    // The report follows the new revision once requested.
    editor.place_fixture_plan(&session).unwrap();
    let revision = session.revision();
    until(&mut editor, &mut session, |_, s| s.revision() > revision);
    let book = drawings::books(session.document()).next().unwrap();
    let page = &drawings::read(session.document(), book).unwrap().pages[0];
    let titles: Vec<&str> = page
        .annotations
        .iter()
        .filter_map(|a| match &a.kind {
            AnnotationKind::Table { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(titles, ["Fixture locations — Setup"]);
    assert!(page.annotations.iter().any(|a| matches!(
        &a.kind,
        AnnotationKind::Note { text, .. } if text == model::SETUP_GUIDANCE
    )));
    assert!(
        page.annotations
            .iter()
            .all(|a| model::is_fixture_plan_annotation(setup, a.id))
    );
}

//! The Drawings fixture editor authors tables and setups through the typed
//! commands, waits for native results, and commits a solved setup or a
//! placed plan as one undoable edit each.
use super::*;
use multicad_core::{
    document::Document,
    drawings::{AnnotationKind, DrawingStamp},
    materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{
        ChainSegment, FrameDefinition, FrameMemberRequest, FramePlane, FrameRequest, NodePosition,
        PlacedBy, angle, fixture_plan_annotation_id, length,
    },
};
use std::sync::{Arc, Mutex};

/// A controlled native service: it records requests and answers each once
/// with a canned outcome built from the request.
#[derive(Clone, Default)]
struct Service {
    requests: Arc<Mutex<Vec<(DrawingStamp, FixtureRequest)>>>,
    answered: Arc<Mutex<usize>>,
}
impl DrawingBackend for Service {
    fn request(&mut self, _: &Document, _: DrawingStamp) -> Result<(), String> {
        Ok(())
    }
    fn poll(&mut self) -> Option<super::super::DrawingReply> {
        None
    }
    fn request_fixture(
        &mut self,
        document: &Document,
        stamp: DrawingStamp,
        request: &FixtureRequest,
    ) -> Result<(), String> {
        stamp.check(document, stamp.revision)?;
        self.requests.lock().unwrap().push((stamp, request.clone()));
        Ok(())
    }
    fn poll_fixture(&mut self) -> Option<FixtureReply> {
        let requests = self.requests.lock().unwrap();
        let mut answered = self.answered.lock().unwrap();
        let (stamp, request) = requests.get(*answered)?.clone();
        *answered += 1;
        let solved = request.solve.then(|| {
            vec![PlacedFixture {
                placed_by: PlacedBy::Solver,
                ..PlacedFixture::new(
                    "F1",
                    PEG.with(|p| *p.lock().unwrap()),
                    FixturePosition::Hole {
                        hole: [0, 1],
                        quarter_turn: false,
                    },
                )
            }]
        });
        let plan = request.plan.map(|p| {
            (0..3)
                .map(|i| Annotation {
                    id: fixture_plan_annotation_id(request.setup, i),
                    kind: AnnotationKind::Note {
                        position_mm: [p.origin_mm[0], p.origin_mm[1] - f64::from(i)],
                        text: format!("plan {i}"),
                    },
                })
                .collect()
        });
        Some(FixtureReply {
            stamp,
            request,
            result: Ok(FixtureOutcome {
                members: 4,
                missing_contacts: 7,
                solved,
                plan,
                ..Default::default()
            }),
        })
    }
}
thread_local! {
    static PEG: Mutex<EntityId> = const { Mutex::new(EntityId::nil()) };
}

/// A session with a closed 1000 × 600 frame and one drawing page.
fn session() -> (Session, EntityId) {
    let mut s = Session::new(Document::new("Fixtures").unwrap()).unwrap();
    let steel = multicad_core::document::Entity::new(
        "Steel",
        multicad_core::document::EntityData::Material {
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
    s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &[steel, shs]).unwrap())
        .unwrap();
    let mut frame = FrameDefinition::new(FramePlane::xy());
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
        Actor::local(Channel::Ui),
        &FrameRequest {
            frame: id,
            name: "Frame".into(),
            definition: frame,
            members: members
                .iter()
                .map(|m| FrameMemberRequest::new(*m, "Rail", stock))
                .collect(),
        },
    )
    .unwrap()
    .prepared;
    s.commit(prepared).unwrap();
    (s, id)
}

#[test]
fn the_editor_authors_a_table_and_setup_and_commits_solver_and_plan_results() {
    let (mut session, frame) = session();
    let mut editor = DrawingEditor::default();
    editor
        .invoke(&mut session, DrawingTool::AddPage, Channel::Ui)
        .unwrap();
    // A setup needs a saved table.
    assert!(editor.new_fixture_setup(frame).is_err());
    let message = editor
        .save_fixture_table(&mut session, Channel::Ui)
        .unwrap();
    assert!(message.contains("one Undo step"), "{message}");
    let table = editor.fixtures.table.unwrap();
    assert_eq!(
        model::read_fixture_table(session.document(), table).unwrap(),
        editor.fixtures.table_form
    );
    PEG.with(|p| *p.lock().unwrap() = editor.fixtures.table_form.fixtures[0].id);
    editor.new_fixture_setup(frame).unwrap();
    editor
        .fixtures
        .setup_form
        .as_mut()
        .unwrap()
        .placement
        .position_mm = [75., 75.];
    // Pegs go in holes of the grid; one hole holds one peg.
    editor.fixtures.new_hole = [10, 0];
    assert!(editor.add_fixture().unwrap().starts_with("F1"));
    assert!(
        editor
            .add_fixture()
            .unwrap_err()
            .contains("both use hole (10, 0)")
    );
    editor.fixtures.new_hole = [12, 0];
    assert!(
        editor
            .add_fixture()
            .unwrap_err()
            .contains("not on the table")
    );
    // Spacers sit at a free position.
    editor.fixtures.new_kind = 2;
    editor.fixtures.new_center = [1100., 650.];
    assert!(editor.add_fixture().unwrap().starts_with("F2"));
    editor
        .save_fixture_setup(&mut session, Channel::Ui)
        .unwrap();
    let setup = editor.fixtures.setup.unwrap();
    let saved = model::read_fixture_setup(session.document(), setup).unwrap();
    assert_eq!(saved.fixtures.len(), 2);
    assert_eq!(saved.placement.position_mm, [75., 75.]);

    // Without a native service nothing is requested.
    assert!(editor.auto_place_fixtures(&session).is_err());
    let service = Service::default();
    let factory = service.clone();
    editor.set_backend_factory(Arc::new(move || Box::new(factory.clone())));

    // Auto-place waits for the solver, then commits the setup once.
    let revision = session.revision();
    editor.auto_place_fixtures(&session).unwrap();
    assert!(service.requests.lock().unwrap()[0].1.solve);
    assert_eq!(session.revision(), revision);
    editor.tick_fixtures(&mut session);
    assert_eq!(session.revision(), revision + 1);
    let solved = model::read_fixture_setup(session.document(), setup).unwrap();
    assert_eq!(solved.fixtures.len(), 1);
    assert_eq!(solved.fixtures[0].placed_by, PlacedBy::Solver);
    assert!(
        editor
            .fixtures
            .notice
            .as_deref()
            .unwrap()
            .contains("7 contact(s) still missing")
    );
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(
        model::read_fixture_setup(session.document(), setup).unwrap(),
        saved
    );
    session
        .redo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();

    // The plan is placed on the selected page; placing it again replaces
    // this setup's plan and keeps other annotations.
    let other = Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Note {
            position_mm: [100., 100.],
            text: "Keep".into(),
        },
    };
    editor
        .commit_page(&mut session, Channel::Ui, |page| {
            page.annotations.push(other.clone());
            Ok(())
        })
        .unwrap();
    for round in 0..2u8 {
        let revision = session.revision();
        editor.fixtures.plan.origin_mm[0] = 20. + 5. * f64::from(round);
        editor.place_fixture_plan(&session).unwrap();
        editor.tick_fixtures(&mut session);
        assert_eq!(session.revision(), revision + 1, "round {round}");
        let notes: Vec<String> = editor
            .draft
            .as_ref()
            .unwrap()
            .annotations
            .iter()
            .filter_map(|a| match &a.kind {
                AnnotationKind::Note { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(notes, ["Keep", "plan 0", "plan 1", "plan 2"]);
    }
    // A model edit before the reply arrives drops the result.
    editor.place_fixture_plan(&session).unwrap();
    editor.fixtures.table_form.notes = "Edited".into();
    let before = session.revision();
    editor
        .save_fixture_table(&mut session, Channel::Ui)
        .unwrap();
    let revision = session.revision();
    assert_eq!(revision, before + 1);
    editor.tick_fixtures(&mut session);
    assert_eq!(session.revision(), revision);
    assert!(
        editor
            .fixtures
            .error
            .as_deref()
            .unwrap()
            .contains("try again")
    );
    // Every editor result is labelled as guidance.
    assert!(SETUP_GUIDANCE.contains("authored setup guidance"));
}

#[test]
fn reopening_a_saved_setup_loads_its_table_and_frame() {
    let (mut session, frame) = session();
    let mut editor = DrawingEditor::default();
    editor.fixtures.table_form.grid.holes = [6, 4];
    editor
        .save_fixture_table(&mut session, Channel::Ui)
        .unwrap();
    editor.new_fixture_setup(frame).unwrap();
    editor.fixtures.setup_name = "Front first".into();
    editor
        .save_fixture_setup(&mut session, Channel::Ui)
        .unwrap();
    let setup = editor.fixtures.setup.unwrap();
    let mut fresh = DrawingEditor::default();
    fresh.select_fixture_setup(&session, Some(setup)).unwrap();
    assert_eq!(fresh.fixtures.table_form.grid.holes, [6, 4]);
    assert_eq!(fresh.fixtures.frame, Some(frame));
    assert_eq!(fresh.fixtures.setup_name, "Front first");
    fresh.select_fixture_setup(&session, None).unwrap();
    assert!(fresh.fixtures.setup_form.is_none());
}

#[test]
fn the_fixture_section_draws_with_a_loaded_setup() {
    let (mut session, frame) = session();
    let mut editor = DrawingEditor::default();
    editor
        .invoke(&mut session, DrawingTool::AddPage, Channel::Ui)
        .unwrap();
    editor
        .save_fixture_table(&mut session, Channel::Ui)
        .unwrap();
    editor.new_fixture_setup(frame).unwrap();
    editor.fixtures.new_hole = [1, 1];
    editor.add_fixture().unwrap();
    editor
        .save_fixture_setup(&mut session, Channel::Ui)
        .unwrap();
    editor.fixtures.open = true;
    let service = Service::default();
    let factory = service.clone();
    editor.set_backend_factory(Arc::new(move || Box::new(factory.clone())));
    let ctx = egui::Context::default();
    for _ in 0..3 {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 850.),
                )),
                ..Default::default()
            },
            |ui| editor.show(ui, &mut session),
        )
        .drop_without_applying_deltas();
    }
    // The open section keeps the saved setup's report requested and shown.
    assert!(
        service
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|(_, r)| !r.solve && r.plan.is_none())
    );
    assert!(matches!(editor.fixture_outcome(&session), Some(Ok(o)) if o.members == 4));
    assert!(
        editor.fixtures.error.is_none(),
        "{:?}",
        editor.fixtures.error
    );
}

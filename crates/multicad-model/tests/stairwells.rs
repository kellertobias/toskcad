use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, EntityId, Mutation},
    model::{
        self, BodyOutput, LevelDefinition, SlabDefinition, SlabHole, SlabKind, StairDefinition,
        StairForm, Turn, length,
    },
};
use multicad_model::{Compiler, EvaluationCache, GeometryBackend, Model};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn level(session: &mut Session, label: &str, elevation: f64) -> EntityId {
    let (id, prepared) = model::prepare_level(
        session,
        session.revision(),
        actor(),
        label,
        &LevelDefinition {
            elevation: length(elevation),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    id
}

fn slab_at(
    session: &mut Session,
    level: EntityId,
    [x, y]: [f64; 2],
    kind: SlabKind,
    holes: Vec<SlabHole>,
) -> model::CreatedBody {
    let prepared = model::prepare_slab(
        session,
        session.revision(),
        actor(),
        "Floor",
        &SlabDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            level,
            kind,
            outline: [
                [x, y],
                [x + 8000., y],
                [x + 8000., y + 5000.],
                [x, y + 5000.],
            ]
            .map(|point| point.map(length))
            .to_vec(),
            room_walls: vec![],
            thickness: (kind == SlabKind::Pedestal).then(|| length(200.)),
            holes,
        },
        None,
    )
    .unwrap();
    let output = prepared.outputs[0].clone();
    session.commit(prepared.prepared).unwrap();
    output
}

fn stair_source(from: EntityId, to: EntityId) -> StairDefinition {
    StairDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level: from,
        to_level: Some(to),
        automatic_stairwell: true,
        form: StairForm::Straight,
        start: [length(1000.), length(2000.)],
        direction_deg: 0.,
        width: length(900.),
        risers: 16,
        going: length(250.),
    }
}

fn place_stair(session: &mut Session, stair: &StairDefinition) -> model::CreatedBody {
    let prepared =
        model::prepare_stair(session, session.revision(), actor(), "Stair", stair, None).unwrap();
    let output = prepared.outputs[0].clone();
    session.commit(prepared.prepared).unwrap();
    output
}

fn close_volume(model: &Model, body: EntityId, expected: f64) {
    let solid = model.solid(body).unwrap();
    let volume = solid.volume_mm3().unwrap();
    assert!(
        (volume - expected).abs() < 0.01,
        "{volume} versus {expected}"
    );
    assert_eq!(solid.solid_count().unwrap(), 1);
}

#[test]
fn late_slab_and_cached_moves_reassignment_and_deletion_rebuild_only_the_receiving_material() {
    let mut session = Session::new(Document::new("Stairwell lifecycle").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let upper = level(&mut session, "Upper", 3300.);
    let higher = level(&mut session, "Higher", 6500.);
    let mut stair = stair_source(ground, upper);
    let spine = place_stair(&mut session, &stair);
    let compiler = Compiler::default();
    let mut cache = EvaluationCache::default();
    let compile = |cache: &mut EvaluationCache, session: &Session| {
        compiler
            .compile_cached(cache, session.document(), session.revision(), None)
            .unwrap()
    };
    assert!(compile(&mut cache, &session).solid(spine.body).is_some());

    let destination = slab_at(&mut session, upper, [0., 0.], SlabKind::Slab, vec![]);
    let other_floor = slab_at(&mut session, higher, [0., 0.], SlabKind::Slab, vec![]);
    let far = slab_at(&mut session, upper, [12_000., 0.], SlabKind::Slab, vec![]);
    let pedestal = slab_at(&mut session, upper, [0., 0.], SlabKind::Pedestal, vec![]);
    let stock = 8000. * 5000. * 200.;
    let opening = 16. * 250. * 900. * 200.;
    let checked = compile(&mut cache, &session);
    close_volume(&checked, destination.body, stock - opening);
    for untouched in [&other_floor, &far, &pedestal] {
        close_volume(&checked, untouched.body, stock);
    }
    assert!(
        session
            .document()
            .evaluation_dependencies(destination.feature)
            .unwrap()
            .contains(&spine.feature)
    );
    assert!(
        !session
            .document()
            .evaluation_dependencies(pedestal.feature)
            .unwrap()
            .contains(&spine.feature)
    );
    let scoped = compiler
        .compile_sources_with_backend(
            session.document(),
            session.revision(),
            &[destination.body],
            GeometryBackend::Rust,
            None,
        )
        .unwrap();
    close_volume(&scoped, destination.body, stock - opening);

    // The full opening follows a stair moving partly beyond the slab outline.
    stair.start[0] = length(6000.);
    let edit =
        model::prepare_stair_edit(&session, session.revision(), actor(), spine.feature, &stair)
            .unwrap();
    session.commit(edit.prepared).unwrap();
    let clipped = 2000. * 900. * 200.;
    let checked = compile(&mut cache, &session);
    close_volume(&checked, destination.body, stock - clipped);
    close_volume(&checked, far.body, stock);

    stair.to_level = Some(higher);
    let edit =
        model::prepare_stair_edit(&session, session.revision(), actor(), spine.feature, &stair)
            .unwrap();
    session.commit(edit.prepared).unwrap();
    let checked = compile(&mut cache, &session);
    close_volume(&checked, destination.body, stock);
    close_volume(&checked, other_floor.body, stock - clipped);
    close_volume(&checked, far.body, stock);

    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Remove stair".into(),
            edits: vec![
                Mutation::Remove(spine.feature),
                Mutation::Remove(spine.body),
            ],
        })
        .unwrap();
    let checked = compile(&mut cache, &session);
    close_volume(&checked, destination.body, stock);
    close_volume(&checked, other_floor.body, stock);
    close_volume(&checked, far.body, stock);
}

#[test]
fn turned_flight_and_landing_share_one_exact_opening_alongside_an_existing_slab_hole() {
    check_turned_stair(StairForm::QuarterTurn { turn: Turn::Left }, 0.);
    check_turned_stair(StairForm::HalfTurn { turn: Turn::Right }, 900.);
}

fn check_turned_stair(form: StairForm, extra_landing: f64) {
    let mut session = Session::new(Document::new("Turned stairwell").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let upper = level(&mut session, "Upper", 3300.);
    let saved_hole = SlabHole {
        id: EntityId::new(),
        center: [length(7000.), length(4000.)],
        width: length(250.),
        depth: length(350.),
        rotation_deg: 0.,
    };
    let floor = slab_at(
        &mut session,
        upper,
        [0., 0.],
        SlabKind::Slab,
        vec![saved_hole.clone()],
    );
    let mut stair = stair_source(ground, upper);
    stair.start[1] = length(1500.);
    stair.direction_deg = 17.;
    stair.form = form;
    let output = place_stair(&mut session, &stair);
    let flight_and_landing = ((7. * 250. + 900.) + 8. * 250. + extra_landing) * 900.;
    let expected = (8000. * 5000. - 250. * 350. - flight_and_landing) * 200.;
    let compiler = Compiler::default();
    let checked = compiler
        .compile(session.document(), session.revision())
        .unwrap();
    close_volume(&checked, floor.body, expected);
    let topology = &checked.snapshot().shapes[&floor.feature].topology;
    assert!(
        topology
            .elements
            .iter()
            .flat_map(|edge| &edge.origins)
            .any(|origin| {
                origin.source == output.feature
                    && origin.role.starts_with("stairwell.stair.flight.1.side")
            })
    );
    assert!(
        topology
            .elements
            .iter()
            .flat_map(|edge| &edge.origins)
            .any(|origin| {
                origin
                    .role
                    .starts_with(&format!("cutout.{}.side", saved_hole.id))
            })
    );

    // The compound path rebuilds the slab profile. It must keep the original
    // slab aperture and the automatically derived stairwell in that profile.
    use multicad_core::model::{
        BodyInput, CompoundCutoutChange, CompoundCutoutDefinition, CompoundCutoutExtent,
        CompoundCutoutReceiver, CompoundCutoutRequest, WallRoute,
    };
    let cutout = CompoundCutoutRequest::new(
        "Service opening",
        CompoundCutoutDefinition {
            outline: Some(WallRoute::Drawn {
                curves: vec![multicad_core::sketch::Geometry::Circle {
                    id: EntityId::new(),
                    center: [6800., 2000.],
                    radius_mm: 100.,
                }],
            }),
            boxes: vec![],
            receivers: vec![CompoundCutoutReceiver::new(BodyInput {
                body: floor.body,
                producer: floor.feature,
            })],
            extent: CompoundCutoutExtent::ThroughReceivers,
            levels: None,
        },
    );
    let prepared = model::prepare_compound_cutout(
        &session,
        session.revision(),
        actor(),
        &CompoundCutoutChange::Set(Box::new(cutout)),
    )
    .unwrap();
    let preview = compiler
        .compile(prepared.prepared.document(), session.revision())
        .unwrap();
    close_volume(
        &preview,
        floor.body,
        expected - std::f64::consts::PI * 100_f64.powi(2) * 200.,
    );
}

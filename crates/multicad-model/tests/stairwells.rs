use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, EntityData, EntityId, Mutation},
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
            pedestal: None,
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
        to_pedestal: None,
        slab_thickness: None,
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

fn pedestal(
    session: &mut Session,
    level: EntityId,
    footprint: model::PedestalFootprint,
) -> model::CreatedBody {
    let prepared = model::prepare_slab(
        session,
        session.revision(),
        actor(),
        "Receiving pedestal",
        &SlabDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            level,
            kind: SlabKind::Pedestal,
            pedestal: Some(model::PedestalOptions {
                footprint: Some(footprint),
                top_material: None,
                side_material: None,
            }),
            outline: vec![],
            room_walls: vec![],
            thickness: Some(length(450.)),
            holes: vec![],
        },
        None,
    )
    .unwrap();
    let output = prepared.outputs[0].clone();
    session.commit(prepared.prepared).unwrap();
    output
}

fn rectangular_pedestal(session: &mut Session, ground: EntityId) -> model::CreatedBody {
    pedestal(
        session,
        ground,
        model::PedestalFootprint::Rectangle {
            center: Box::new([1000., 0.].map(length)),
            width: length(1000.),
            depth: length(1000.),
        },
    )
}

fn short_stair(level: EntityId, pedestal: EntityId, start_x: f64) -> StairDefinition {
    StairDefinition {
        to_pedestal: Some(pedestal),
        to_level: None,
        slab_thickness: None,
        automatic_stairwell: false,
        start: [start_x, 0.].map(length),
        width: length(400.),
        risers: 3,
        ..stair_source(level, level)
    }
}

#[test]
fn pedestal_short_stair_cuts_positive_overlap_rebuilds_on_move_and_restores_with_undo() {
    let mut session = Session::new(Document::new("Pedestal fit").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let platform = rectangular_pedestal(&mut session, ground);
    let other = rectangular_pedestal(&mut session, ground);
    let compiler = Compiler::default();
    let mut cache = EvaluationCache::default();
    let compile = |cache: &mut EvaluationCache, session: &Session| {
        compiler
            .compile_cached(cache, session.document(), session.revision(), None)
            .unwrap()
    };
    let stock = 1000. * 1000. * 450.;
    let cleared = stock - 250. * 400. * 450.;
    let mut stair = short_stair(ground, platform.feature, -250.);
    let steps = place_stair(&mut session, &stair);
    let touching = compile(&mut cache, &session);
    close_volume(&touching, platform.body, stock);
    assert_eq!(
        touching.solid(steps.body).unwrap().bounds().unwrap().max,
        [500., 200., 450.]
    );

    stair.start[0] = length(0.);
    let moved =
        model::prepare_stair_edit(&session, session.revision(), actor(), steps.feature, &stair)
            .unwrap();
    session.commit(moved.prepared).unwrap();
    let fitted = compile(&mut cache, &session);
    close_volume(&fitted, platform.body, cleared);
    close_volume(&fitted, other.body, stock);
    assert_eq!(
        fitted
            .solid(platform.body)
            .unwrap()
            .rust_planar_intersection_volume(fitted.solid(steps.body).unwrap(), Default::default(),)
            .unwrap(),
        0.,
    );
    let source_projection = compiler
        .compile_sources_with_backend(
            session.document(),
            session.revision(),
            &[platform.body],
            GeometryBackend::Rust,
            None,
        )
        .unwrap();
    close_volume(&source_projection, platform.body, cleared);

    let mut taller = model::read_slab(session.document(), platform.feature).unwrap();
    taller.thickness = Some(length(600.));
    let changed = model::prepare_slab_edit(
        &session,
        session.revision(),
        actor(),
        platform.feature,
        &taller,
    )
    .unwrap();
    session.commit(changed.prepared).unwrap();
    let taller = compile(&mut cache, &session);
    assert_eq!(
        taller.solid(steps.body).unwrap().bounds().unwrap().max[2],
        600.
    );
    close_volume(&taller, platform.body, (1000. * 1000. - 250. * 400.) * 600.);
    session.undo(session.revision(), actor()).unwrap();

    let mut record = session.document().get(steps.feature).unwrap().clone();
    let EntityData::Feature { suppressed, .. } = &mut record.data else {
        panic!("stair feature")
    };
    *suppressed = true;
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Suppress stairs".into(),
            edits: vec![Mutation::Replace(record)],
        })
        .unwrap();
    let suppressed = compile(&mut cache, &session);
    close_volume(&suppressed, platform.body, stock);
    session.undo(session.revision(), actor()).unwrap();
    close_volume(&compile(&mut cache, &session), platform.body, cleared);

    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Remove stairs".into(),
            edits: vec![
                Mutation::Remove(steps.feature),
                Mutation::Remove(steps.body),
            ],
        })
        .unwrap();
    close_volume(&compile(&mut cache, &session), platform.body, stock);
    session.undo(session.revision(), actor()).unwrap();
    close_volume(&compile(&mut cache, &session), platform.body, cleared);
}

#[test]
fn pedestal_clearance_keeps_stock_below_the_stair_base() {
    let mut session = Session::new(Document::new("Raised stair base").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let raised = level(&mut session, "Raised stair start", 100.);
    let platform = rectangular_pedestal(&mut session, ground);
    let steps = place_stair(&mut session, &short_stair(raised, platform.feature, 0.));
    let model = Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap();
    let stock = 1000. * 1000. * 450.;
    let clearance = 250. * 400. * (450. - 100.);
    close_volume(&model, platform.body, stock - clearance);
    assert_eq!(
        model.solid(steps.body).unwrap().bounds().unwrap().min[2],
        100.
    );
}

#[test]
fn linked_nonrectangular_pedestal_has_its_authored_footprint_and_the_native_stair_notch() {
    use multicad_core::{constraint_sketch::source::Source, sketch::Datum};

    let mut session = Session::new(Document::new("Linked triangular pedestal").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let (sketch, edits) = Source::create(Datum::Xy, "Pedestal plan").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "New plan sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    let [a, b, c] =
        [[500., -500.], [1500., -500.], [500., 500.]].map(|point| source.add_point(point));
    let curves = vec![
        source.add_line(a, b),
        source.add_line(b, c),
        source.add_line(c, a),
    ];
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw pedestal outline".into(),
            edits,
        })
        .unwrap();
    let platform = pedestal(
        &mut session,
        ground,
        model::PedestalFootprint::Sketch { sketch, curves },
    );
    let compiler = Compiler::default();
    let before = compiler
        .compile(session.document(), session.revision())
        .unwrap();
    let stock = 1000. * 1000. * 450. / 2.;
    close_volume(&before, platform.body, stock);
    let platform_bounds = before.solid(platform.body).unwrap().bounds().unwrap();
    assert_eq!(platform_bounds.min, [500., -500., 0.]);
    assert_eq!(platform_bounds.max, [1500., 500., 450.]);

    place_stair(&mut session, &short_stair(ground, platform.feature, 0.));
    let after = compiler
        .compile(session.document(), session.revision())
        .unwrap();
    close_volume(&after, platform.body, stock - 250. * 400. * 450.);
}

#[test]
fn circular_pedestal_preserves_an_exact_arc_beside_its_stair_notch() {
    use multicad_core::{constraint_sketch::source::Source, sketch::Datum};
    use multicad_precision::PortableMath as _;

    let mut session = Session::new(Document::new("Linked circular pedestal").unwrap()).unwrap();
    let ground = level(&mut session, "Ground", 0.);
    let (sketch, edits) = Source::create(Datum::Xy, "Circular pedestal plan").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "New plan sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    let center = source.add_point([1000., 0.]);
    let circle = source.add_circle(center, 500.);
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw circular outline".into(),
            edits,
        })
        .unwrap();
    let platform = pedestal(
        &mut session,
        ground,
        model::PedestalFootprint::Sketch {
            sketch,
            curves: vec![circle],
        },
    );
    let mut stair = short_stair(ground, platform.feature, -250.);
    let steps = place_stair(&mut session, &stair);
    let compiler = Compiler::default();
    let stock = std::f64::consts::PI * 500. * 500. * 450.;
    let touching = compiler
        .compile(session.document(), session.revision())
        .unwrap();
    close_volume(&touching, platform.body, stock);

    stair.start[0] = length(0.);
    let moved =
        model::prepare_stair_edit(&session, session.revision(), actor(), steps.feature, &stair)
            .unwrap();
    session.commit(moved.prepared).unwrap();
    let after = compiler
        .compile(session.document(), session.revision())
        .unwrap();
    // Circular segment from the exact left arc to the straight stair end,
    // clipped between its two sides at y = -200 and y = 200.
    let removed_area = -250. * 400.
        + 200. * (500_f64.powi(2) - 200_f64.powi(2)).sqrt()
        + 500_f64.powi(2) * 0.4_f64.portable_asin();
    close_volume(&after, platform.body, stock - removed_area * 450.);
}

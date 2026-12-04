use super::*;
use multicad_core::{
    commands::Request,
    constraint_sketch::{Curve, CurveKind, SplineBasis, source::Source},
    references::{AnalyticGeometry, TopologyKind},
    sketch::{Datum, Geometry},
};

fn line(a: [f64; 2], b: [f64; 2]) -> Geometry {
    Geometry::Line {
        id: EntityId::new(),
        a,
        b,
    }
}

fn circle(center: [f64; 2], radius_mm: f64) -> Geometry {
    Geometry::Circle {
        id: EntityId::new(),
        center,
        radius_mm,
    }
}

fn outline_request(request: &mut CompoundCutoutRequest, route: WallRoute) {
    request.definition.boxes.clear();
    request.definition.outline = Some(route);
}

fn mixed() -> Vec<Geometry> {
    let start = [1300., 1700.];
    let arc_start = [2500., 1700.];
    let spline_start = [2900., 2100.];
    let spline_end = [2500., 2500.];
    let return_point = [1300., 2500.];
    vec![
        line(start, arc_start),
        Geometry::Arc {
            id: EntityId::new(),
            center: [2500., 2100.],
            a: arc_start,
            b: spline_start,
            clockwise: false,
        },
        Geometry::BSpline {
            id: EntityId::new(),
            poles: vec![spline_start, [2900., 2300.], [2700., 2500.], spline_end],
            basis: SplineBasis::open_uniform(3, 4).unwrap(),
        },
        line(spline_end, return_point),
        line(return_point, start),
    ]
}

fn selected_sketch(session: &mut Session, curves: &[Geometry]) -> WallRoute {
    let (sketch, edits) = Source::create(Datum::Xy, "Chosen outline amid other geometry").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "New cutout sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    for curve in curves {
        let kind = match curve {
            Geometry::Line { a, b, .. } => CurveKind::Line {
                start: source.add_point(*a),
                end: source.add_point(*b),
            },
            Geometry::Arc {
                center,
                a,
                b,
                clockwise,
                ..
            } => CurveKind::Arc {
                center: source.add_point(*center),
                start: source.add_point(*a),
                end: source.add_point(*b),
                clockwise: *clockwise,
            },
            Geometry::BSpline { poles, basis, .. } => CurveKind::BSpline {
                poles: poles.iter().map(|point| source.add_point(*point)).collect(),
                basis: basis.clone(),
            },
            _ => panic!("expected a mixed outline curve"),
        };
        source.sketch.curves.push(Curve {
            id: curve.id(),
            kind,
            construction: false,
        });
    }
    let alternate = source.add_point([4600., 1200.]);
    source.add_circle(alternate, 200.);
    let stray_start = source.add_point([4100., 2500.]);
    let stray_end = source.add_point([4450., 2700.]);
    source.add_line(stray_start, stray_end);
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw mixed and unrelated outlines".into(),
            edits: source.replace(session.document(), sketch).unwrap(),
        })
        .unwrap();
    WallRoute::Sketch {
        sketch,
        curves: curves.iter().map(Geometry::id).collect(),
    }
}

fn proof_volume(session: &Session, request: &CompoundCutoutRequest) -> f64 {
    let result = prepared(session, request);
    let candidate = result.prepared.document();
    let output = result.outputs[0].feature;
    let compiler = Compiler::default();
    let scoped = compiler
        .compile_sources_with_backend(candidate, session.revision() + 1, &[output], BACKEND, None)
        .unwrap();
    let full = compiler
        .compile_with_backend(candidate, session.revision() + 1, BACKEND, None)
        .unwrap();
    let solid = full.solid(output).unwrap();
    assert_eq!(solid.solid_count().unwrap(), 1);
    let volume = solid.volume_mm3().unwrap();
    near(scoped.solid(output).unwrap().volume_mm3().unwrap(), volume);
    volume
}

#[test]
fn curved_cutout_selected_and_drawn_mixed_outlines_make_the_same_native_slab_opening() {
    let (mut session, mut request) = fixture();
    request.definition.receivers.truncate(1);
    let mixed = mixed();
    let selected = selected_sketch(&mut session, &mixed);
    outline_request(&mut request, selected);
    let volume = proof_volume(&session, &request);
    // The closed path adds a quarter-circle and a cubic boundary to the
    // rectangle. Integrating x(t) y'(t) for the cubic contributes 122000 mm².
    let area = 1200. * 800. + std::f64::consts::PI * 400. * 400. / 4. + 122_000.;
    near(volume, (6000. * 4000. - area) * 200.);
    outline_request(&mut request, WallRoute::Drawn { curves: mixed });
    near(proof_volume(&session, &request), volume);
}

#[test]
fn mixed_spline_outline_crosses_a_wall_side_at_an_exact_native_parameter() {
    let (mut session, mut request) = fixture();
    let wall = add_wall(&mut session, 2475.);
    request.definition.receivers = vec![wall];
    outline_request(&mut request, WallRoute::Drawn { curves: mixed() });
    let volume = proof_volume(&session, &request);
    // At wall y=2375 the cubic reaches t=1/2. Above that line the removed
    // section is a 1200×125 rectangle plus the clipped cubic area 23187.5.
    near(volume, (4000. * 200. - (1200. * 125. + 23_187.5)) * 2500.);
}

#[test]
fn curved_cutout_circle_cuts_both_slabs_and_a_wall_without_part_loss() {
    let (mut session, mut request) = fixture();
    let wall = add_wall(&mut session, 1400.);
    request.definition.receivers.push(wall.clone());
    outline_request(
        &mut request,
        WallRoute::Drawn {
            curves: vec![circle([2000., 1800.], 400.)],
        },
    );
    let prepared = prepared(&session, &request);
    let model = Compiler::default()
        .compile_with_backend(
            prepared.prepared.document(),
            session.revision() + 1,
            BACKEND,
            None,
        )
        .unwrap();
    let radius = 400_f64;
    let wall_depth = 300_f64;
    let removed =
        radius * radius * multicad_precision::PortableMath::portable_acos(wall_depth / radius)
            - wall_depth * (radius * radius - wall_depth * wall_depth).sqrt();
    let wall_solid = model.solid(wall.target.body).unwrap();
    near(
        wall_solid.volume_mm3().unwrap(),
        4000. * 200. * 2500. - removed * 2500.,
    );
    assert_eq!(wall_solid.solid_count().unwrap(), 1);
    for receiver in &request.definition.receivers[..2] {
        let slab = model.solid(receiver.target.body).unwrap();
        near(
            slab.volume_mm3().unwrap(),
            (6000. * 4000. - std::f64::consts::PI * 400. * 400.) * 200.,
        );
        assert!(slab.topology_snapshot(receiver.feature, 0).unwrap().elements.iter().any(|e| {
            e.key.kind == TopologyKind::Edge && matches!(e.geometry, Some(AnalyticGeometry::CircularArc { radius_mm, .. }) if (radius_mm - 400.).abs() < 1e-6)
        }));
    }
}

#[test]
fn axial_circle_after_rectangular_wall_cut_preserves_disjoint_exact_removals() {
    let mut session = Session::new(Document::new("Wall with existing recess").unwrap()).unwrap();
    let wall = add_wall(&mut session, 2000.);
    let body = wall.target.body;
    let legacy = CompoundCutoutRequest::new(
        "First recess",
        CompoundCutoutDefinition {
            boxes: vec![box_at([1750., 2000.], 400., 400.)],
            receivers: vec![wall],
            outline: None,
            extent: CompoundCutoutExtent::Fixed(CutoutZRange {
                bottom: length(100.),
                top: length(850.),
            }),
            levels: None,
        },
    );
    let first = prepared(&session, &legacy);
    let producer = first.outputs[0].feature;
    session.commit(first.prepared).unwrap();
    let curved = CompoundCutoutRequest::new(
        "Disjoint circle",
        CompoundCutoutDefinition {
            boxes: vec![],
            receivers: vec![CompoundCutoutReceiver::new(BodyInput { body, producer })],
            outline: Some(WallRoute::Drawn {
                curves: vec![circle([3000., 2000.], 80.)],
            }),
            extent: CompoundCutoutExtent::ThroughReceivers,
            levels: None,
        },
    );
    near(
        proof_volume(&session, &curved),
        4000. * 200. * 2500. - 400. * 200. * 750. - std::f64::consts::PI * 80. * 80. * 2500.,
    );
}

#[test]
fn legacy_and_curved_openings_share_the_same_slab_history_and_refuse_overlap() {
    let (mut session, mut first) = fixture();
    first.definition.receivers.truncate(1);
    let part = first.definition.receivers[0].target.body;
    let first = prepared(&session, &first);
    let first_output = first.outputs[0].feature;
    session.commit(first.prepared).unwrap();
    let next = |name, producer, boxes, outline| {
        CompoundCutoutRequest::new(
            name,
            CompoundCutoutDefinition {
                boxes,
                outline,
                receivers: vec![CompoundCutoutReceiver::new(BodyInput {
                    body: part,
                    producer,
                })],
                extent: CompoundCutoutExtent::ThroughReceivers,
                levels: None,
            },
        )
    };
    let add_circle = |center, producer| {
        next(
            "Circle",
            producer,
            vec![],
            Some(WallRoute::Drawn {
                curves: vec![circle(center, 300.)],
            }),
        )
    };
    let refusal = |session: &Session, request: &CompoundCutoutRequest| {
        let draft = prepared(session, request);
        let cause = Compiler::default()
            .compile_with_backend(
                draft.prepared.document(),
                session.revision() + 1,
                BACKEND,
                None,
            )
            .err()
            .unwrap();
        assert!(cause.message.contains("openings"), "{cause}");
    };
    refusal(&session, &add_circle([2000., 2000.], first_output));
    let second = prepared(&session, &add_circle([4500., 2800.], first_output));
    let second_output = second.outputs[0].feature;
    session.commit(second.prepared).unwrap();
    let add_box = |center| {
        next(
            "Rectangular cutout after circle",
            second_output,
            vec![box_at(center, 400., 400.)],
            None,
        )
    };
    refusal(&session, &add_box([4500., 2800.]));
    let actual = proof_volume(&session, &add_box([4800., 1200.]));
    near(
        actual,
        (6000. * 4000.
            - (1000. * 400. + 400. * 1000. - 400. * 400.)
            - std::f64::consts::PI * 300. * 300.
            - 400. * 400.)
            * 200.,
    );

    let mut upper = box_at([4800., 1200.], 400., 400.);
    upper.vertical = Some(CutoutZRange {
        bottom: length(-110.),
        top: length(0.),
    });
    let mut lower = box_at([4800., 1200.], 400., 400.);
    lower.vertical = Some(CutoutZRange {
        bottom: length(-200.),
        top: length(-90.),
    });
    let stacked = next(
        "Two vertical box ranges after a circle",
        second_output,
        vec![upper.clone(), lower],
        None,
    );
    near(proof_volume(&session, &stacked), actual);
    let partial = next("Blind box after a circle", second_output, vec![upper], None);
    let draft = prepared(&session, &partial);
    let error = Compiler::default()
        .compile_with_backend(
            draft.prepared.document(),
            session.revision() + 1,
            BACKEND,
            None,
        )
        .err()
        .unwrap();
    assert!(error.message.contains("thickness"), "{error}");
}

#[test]
fn curved_cutout_refuses_crossing_boundary_slab_edge_and_partial_cut_without_editing() {
    let (session, mut request) = fixture();
    request.definition.receivers.truncate(1);
    let before = session.document().clone();
    let [a, b, c, d] = [
        [1000., 1000.],
        [2300., 2200.],
        [1000., 2200.],
        [2300., 1000.],
    ];
    for (curves, expected) in [
        (
            vec![line(a, b), line(b, c), line(c, d), line(d, a)],
            "outline",
        ),
        (vec![circle([200., 1800.], 400.)], "inside the slab"),
    ] {
        outline_request(&mut request, WallRoute::Drawn { curves });
        let draft = prepare_compound_cutout(
            &session,
            session.revision(),
            actor(),
            &CompoundCutoutChange::Set(Box::new(request.clone())),
        );
        let failure = match draft {
            Err(error) => error.to_string(),
            Ok(draft) => Compiler::default()
                .compile_with_backend(
                    draft.prepared.document(),
                    session.revision() + 1,
                    BACKEND,
                    None,
                )
                .err()
                .unwrap()
                .to_string(),
        };
        assert!(failure.contains(expected), "{failure}");
    }
    outline_request(
        &mut request,
        WallRoute::Drawn {
            curves: vec![circle([2000., 1800.], 400.)],
        },
    );
    request.definition.extent = CompoundCutoutExtent::Fixed(CutoutZRange {
        bottom: length(-100.),
        top: length(-50.),
    });
    let prepared = prepared(&session, &request);
    let failure = Compiler::default()
        .compile_with_backend(
            prepared.prepared.document(),
            session.revision() + 1,
            BACKEND,
            None,
        )
        .err()
        .unwrap();
    assert!(failure.message.contains("completely through"), "{failure}");
    assert_eq!(session.document(), &before);
}

#[test]
fn an_unrelated_slab_hole_preserves_earlier_box_cut_origins_in_a_mixed_history() {
    let (mut session, mut legacy) = fixture();
    legacy.definition.receivers.truncate(1);
    let base = legacy.definition.receivers[0].target.producer;
    let body = legacy.definition.receivers[0].target.body;
    let first = prepared(&session, &legacy);
    let producer = first.outputs[0].feature;
    session.commit(first.prepared).unwrap();
    let subsequent = CompoundCutoutRequest::new(
        "Independent circular opening",
        CompoundCutoutDefinition {
            boxes: vec![],
            outline: Some(WallRoute::Drawn {
                curves: vec![circle([4500., 2800.], 300.)],
            }),
            receivers: vec![CompoundCutoutReceiver::new(BodyInput { body, producer })],
            extent: CompoundCutoutExtent::ThroughReceivers,
            levels: None,
        },
    );
    let next = prepared(&session, &subsequent);
    let feature = next.outputs[0].feature;
    session.commit(next.prepared).unwrap();

    let previous_origins = |session: &Session| {
        let model = Compiler::default()
            .compile_sources_with_backend(
                session.document(),
                session.revision(),
                &[feature],
                BACKEND,
                None,
            )
            .unwrap();
        model
            .solid(feature)
            .unwrap()
            .topology_snapshot(feature, session.revision())
            .unwrap()
            .elements
            .into_iter()
            .flat_map(|element| element.origins)
            .filter(|origin| origin.source == legacy.feature)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let before = previous_origins(&session);
    assert!(!before.is_empty());

    let mut slab = read_slab(session.document(), base).unwrap();
    slab.holes.push(SlabHole {
        id: EntityId::new(),
        center: [length(4800.), length(1300.)],
        width: length(400.),
        depth: length(400.),
        rotation_deg: 0.,
    });
    let edited = prepare_slab_edit(&session, session.revision(), actor(), base, &slab).unwrap();
    session.commit(edited.prepared).unwrap();
    assert_eq!(previous_origins(&session), before);
}

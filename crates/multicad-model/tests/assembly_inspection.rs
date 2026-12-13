use multicad_core::{
    assembly_inspection::*,
    commands::{Actor, Channel, Session},
    document::Document,
    model::*,
};
use multicad_model::{Compiler, GeometryBackend, assembly_inspection::*};
fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn commit(s: &mut Session, p: AssemblyPrepared) {
    s.commit(p.prepared).unwrap();
}
struct Fixture {
    session: Session,
    joint: JointRequest,
    query: PairQuery,
}
fn fixture(kind: JointKind) -> Fixture {
    let mut s = Session::new(Document::new("Read-only assembly checks").unwrap()).unwrap();
    let mut parts = vec![];
    let mut members = vec![];
    for name in ["Fixed block", "Moving block"] {
        let p = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: [length(10.), length(10.), length(10.)],
                frame: Default::default(),
            },
        );
        s.commit(
            prepare_primitive(&s, s.revision(), actor(), &p)
                .unwrap()
                .prepared,
        )
        .unwrap();
        let member = ComponentPlacementRequest::new(p.body, Default::default());
        let prepared = prepare_place_component(&s, s.revision(), actor(), &member).unwrap();
        commit(&mut s, prepared);
        parts.push(p);
        members.push(member);
    }
    let joint = JointRequest::new(
        members[1].instance,
        JointParameters {
            kind,
            parent: Some(members[0].instance),
            limits: JointLimits {
                translation: [
                    None,
                    None,
                    kind.allows(JointCoordinate::Z).then(|| JointLimit {
                        min: length(0.),
                        max: length(12.),
                    }),
                ],
                rotation: kind.allows(JointCoordinate::Rotation).then(|| JointLimit {
                    min: angle(0.),
                    max: angle(90.),
                }),
            },
            ..Default::default()
        },
        vec![],
    );
    let prepared = prepare_joint(&s, s.revision(), actor(), &joint).unwrap();
    commit(&mut s, prepared);
    let group = AssemblyRequest::new(
        "Two blocks",
        members.iter().map(|m| m.instance).collect(),
        parts.iter().map(|p| p.body).collect(),
    );
    let prepared = prepare_assembly(&s, s.revision(), actor(), &group).unwrap();
    commit(&mut s, prepared);
    let root = ComponentPlacementRequest::new(group.assembly, Default::default());
    let prepared = prepare_place_component(&s, s.revision(), actor(), &root).unwrap();
    commit(&mut s, prepared);
    let query = PairQuery {
        expected: InspectionStamp::capture(s.document(), s.revision()).unwrap(),
        pairs: vec![OccurrencePair {
            a: OccurrencePath {
                root: root.instance,
                members: vec![members[0].instance],
            },
            b: OccurrencePath {
                root: root.instance,
                members: vec![members[1].instance],
            },
        }],
        contact_tolerance_mm: 1e-7,
    };
    Fixture {
        session: s,
        joint,
        query,
    }
}
fn range(
    f: &Fixture,
    coordinate: JointCoordinate,
    start: f64,
    end: f64,
    step: f64,
) -> MotionRangeQuery {
    MotionRangeQuery {
        expected: f.query.expected,
        pairs: f.query.pairs.clone(),
        contact_tolerance_mm: f.query.contact_tolerance_mm,
        joint: f.joint.driver,
        coordinate,
        followers: vec![],
        start,
        end,
        step,
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}
#[test]
fn exact_current_pairs_are_source_bound_and_nonphysical_definitions_fail_explicitly() {
    let f = fixture(JointKind::Slider);
    let before = f.session.document().clone();
    let compiler = Compiler::default();
    let model = compiler
        .compile(f.session.document(), f.session.revision())
        .unwrap();
    let report = inspect_assembly(&model, &f.query).unwrap();
    report.validate_against(&f.query).unwrap();
    let values = report.pairs[0].result.as_ref().unwrap();
    near(values.overlap_volume_mm3, 1000.);
    near(values.minimum_clearance_mm, 0.);
    let mut stale = f.query.clone();
    stale.expected.revision += 1;
    assert_eq!(
        inspect_assembly(&model, &stale).unwrap_err().kind,
        InspectionFailureKind::Stale
    );
    let mut missing = f.query.clone();
    missing.pairs[0].a = OccurrencePath {
        root: f.joint.owner,
        members: vec![],
    };
    let report = inspect_assembly(&model, &missing).unwrap();
    assert_eq!(
        report.pairs[0].result.as_ref().unwrap_err().kind,
        InspectionFailureKind::Missing
    );
    let scoped = compiler
        .compile_sources(f.session.document(), f.session.revision(), &[f.joint.owner])
        .unwrap();
    assert_eq!(
        inspect_assembly(&scoped, &f.query).unwrap_err().kind,
        InspectionFailureKind::Unsupported
    );
    assert_eq!(f.session.document(), &before);
}
#[test]
fn sampled_drawer_checks_exact_intervals_limits_and_real_overlap_without_source_commit() {
    let f = fixture(JointKind::Slider);
    let before = f.session.document().clone();
    let revision = f.session.revision();
    let query = range(&f, JointCoordinate::Z, 0., 15., 6.);
    let report =
        sample_assembly_range(&Compiler::default(), f.session.document(), &query, None).unwrap();
    report.validate_against(&query).unwrap();
    assert_eq!(report.sample_values, vec![0., 6., 12., 15.]);
    assert_eq!(report.actual_intervals, vec![6., 6., 3.]);
    assert_eq!(report.coverage, RangeCoverage::SamplesOnly);
    for (i, volume, clearance) in [(0, 1000., 0.), (1, 400., 0.), (2, 0., 2.)] {
        let value = report.samples[i].result.as_ref().unwrap().pairs[0]
            .result
            .as_ref()
            .unwrap();
        near(value.overlap_volume_mm3, volume);
        near(value.minimum_clearance_mm, clearance);
    }
    assert!(report.samples[3].candidate_stamp.is_none());
    assert_eq!(
        report.samples[3].result.as_ref().unwrap_err().kind,
        InspectionFailureKind::Invalid
    );
    assert_ne!(
        report.samples[1].candidate_stamp.unwrap().source_hash,
        query.expected.source_hash
    );
    assert_eq!(f.session.document(), &before);
    assert_eq!(f.session.revision(), revision);
    assert_eq!(
        sample_assembly_range(
            &Compiler::default(),
            f.session.document(),
            &query,
            Some(&|| true)
        )
        .unwrap_err()
        .kind,
        InspectionFailureKind::Cancelled
    );
}

#[test]
fn rust_motion_worker_checks_each_slider_candidate_without_committing_it() {
    use std::time::{Duration, Instant};

    let f = fixture(JointKind::Slider);
    let document = f.session.document();
    let source = document.clone();
    let range = range(&f, JointCoordinate::Z, 0., 12., 6.);
    let query = AssemblyInspectionQuery::Range(range.clone());
    let mut worker =
        AssemblyInspectionWorker::with_geometry_backend(Compiler::default(), GeometryBackend::Rust)
            .unwrap();
    let request = worker.submit(document, query.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let reply = loop {
        if let Some(reply) = worker.poll() {
            break reply;
        }
        assert!(
            Instant::now() < deadline,
            "Rust motion worker did not reply"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(reply.request, request);
    assert_eq!(reply.query, query);
    let AssemblyInspectionReport::Range(report) = reply.result.unwrap() else {
        panic!("Expected a range report");
    };
    report.validate_against(&range).unwrap();
    assert_eq!(report.sample_values, [0., 6., 12.]);
    for (sample, (volume, clearance)) in
        report
            .samples
            .iter()
            .zip([(1000., 0.), (400., 0.), (0., 2.)])
    {
        let pair = sample.result.as_ref().unwrap().pairs[0]
            .result
            .as_ref()
            .unwrap();
        near(pair.overlap_volume_mm3, volume);
        near(pair.minimum_clearance_mm, clearance);
    }
    assert_eq!(document, &source);
    assert_eq!(f.session.revision(), range.expected.revision);
}
#[test]
fn hinge_range_uses_radians_and_preserves_requested_endpoint() {
    let f = fixture(JointKind::Revolute);
    let query = range(
        &f,
        JointCoordinate::Rotation,
        0.,
        std::f64::consts::FRAC_PI_2,
        1.,
    );
    let report =
        sample_assembly_range(&Compiler::default(), f.session.document(), &query, None).unwrap();
    report.validate_against(&query).unwrap();
    assert_eq!(report.unit, SampleUnit::Radians);
    let last = report
        .samples
        .last()
        .unwrap()
        .result
        .as_ref()
        .unwrap()
        .pairs[0]
        .result
        .as_ref()
        .unwrap();
    near(last.overlap_volume_mm3, 0.);
    assert_eq!(last.relation, PairRelation::ContactWithinTolerance);
    let middle = report.samples[1].result.as_ref().unwrap().pairs[0]
        .result
        .as_ref()
        .unwrap();
    assert!(middle.overlap_volume_mm3 > 0. && middle.overlap_volume_mm3 < 900.);
    let wrong = range(&f, JointCoordinate::Z, 0., 1., 1.);
    assert_eq!(
        sample_assembly_range(&Compiler::default(), f.session.document(), &wrong, None)
            .unwrap_err()
            .kind,
        InspectionFailureKind::Unsupported
    );
}
#[test]
fn real_worker_returns_complete_current_and_range_queries() {
    let f = fixture(JointKind::Slider);
    let mut worker = AssemblyInspectionWorker::new(Compiler::default()).unwrap();
    for query in [
        AssemblyInspectionQuery::Current(f.query.clone()),
        AssemblyInspectionQuery::Range(range(&f, JointCoordinate::Z, 0., 12., 6.)),
    ] {
        let id = worker.submit(f.session.document(), query.clone()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let reply = loop {
            if let Some(reply) = worker.poll() {
                break reply;
            }
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(reply.request, id);
        assert_eq!(reply.query, query);
        reply.result.unwrap().validate_against(&query).unwrap();
        assert!(worker.poll().is_none());
    }
}

/// Replace the fixed block with a second independent, limited joint, so
/// measuring the clearance actually exercises both movements.
fn coupled() -> (Fixture, MotionRangeQuery) {
    let mut f = fixture(JointKind::Cylindrical);
    let s = &mut f.session;
    let owner = f.joint.parameters.parent.take().unwrap();
    f.joint.parameters.limits.rotation = None;
    let edit = prepare_joint_edit(s, s.revision(), actor(), &f.joint).unwrap();
    commit(s, edit);
    let mut parameters = f.joint.parameters.clone();
    parameters.limits.rotation = Some(JointLimit {
        min: angle(-90.),
        max: angle(90.),
    });
    let second = JointRequest::new(owner, parameters, vec![]);
    let edit = prepare_joint(s, s.revision(), actor(), &second).unwrap();
    commit(s, edit);
    f.query.expected = InspectionStamp::capture(s.document(), s.revision()).unwrap();
    let mut query = range(&f, JointCoordinate::Z, 0., 12., 6.);
    query.followers.push(MotionFollower {
        joint: second.driver,
        coordinate: JointCoordinate::Z,
        offset: 0.,
        drive: MotionDrive::Ratio { ratio: 0.5 },
    });
    (f, query)
}

#[test]
fn coupled_travel_changes_native_interference_and_rejects_partial_positions() {
    let (f, mut query) = coupled();
    let document = f.session.document();
    let source = document.clone();
    query.validate_motion(document).unwrap();
    let report = sample_assembly_range(&Compiler::default(), document, &query, None).unwrap();
    report.validate_against(&query).unwrap();
    for (sample, expected) in report.samples.iter().zip([1000., 700., 400.]) {
        let pair = sample.result.as_ref().unwrap().pairs[0]
            .result
            .as_ref()
            .unwrap();
        near(pair.overlap_volume_mm3, expected);
    }
    query.followers[0].drive = MotionDrive::Ratio { ratio: 2. };
    assert!(report.validate_against(&query).is_err());
    assert!(query.validate_motion(document).is_err());
    assert!(query.prepare_position(document, 6.).is_ok());
    assert!(query.prepare_position(document, 7.).is_err());
    query.followers[0].coordinate = JointCoordinate::X;
    assert_eq!(
        sample_assembly_range(&Compiler::default(), document, &query, None)
            .unwrap_err()
            .kind,
        InspectionFailureKind::Unsupported
    );
    assert_eq!(document, &source);
}

#[test]
fn coupled_preview_handles_signed_hinges_cross_units_and_unsampled_crank_extrema() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};
    let (f, mut query) = coupled();
    let document = f.session.document();
    let preview = |q: &MotionRangeQuery, value| {
        let candidate = q.prepare_position(document, value).unwrap();
        assert_eq!(candidate.joints, [q.joint, q.followers[0].joint]);
        read_joint(candidate.prepared.document(), q.followers[0].joint)
            .unwrap()
            .0
            .parameters
            .resolve(f.session.parameters())
            .unwrap()
    };
    query.followers[0].coordinate = JointCoordinate::Rotation;
    query.followers[0].drive = MotionDrive::Ratio { ratio: 0.1 };
    near(preview(&query, 4.).rotation_rad, 0.4);
    query.coordinate = JointCoordinate::Rotation;
    query.followers[0].drive = MotionDrive::Ratio { ratio: -1. };
    near(preview(&query, 0.7).rotation_rad, -0.7);

    query.start = TAU;
    query.end = 0.;
    query.step = -TAU;
    query.followers[0].drive = MotionDrive::CrankRod {
        radius_mm: 6.,
        rod_mm: 10.,
        reversed: true,
    };
    near(
        preview(&query, FRAC_PI_2).rotation_rad,
        -0.643_501_108_793_284_4,
    );
    query.followers[0].offset = 1.;
    assert!(query.validate_motion(document).is_err());
    query.followers[0].coordinate = JointCoordinate::Z;
    query.followers[0].offset = 0.;
    query.followers[0].drive = MotionDrive::CrankSlider {
        radius_mm: 6.,
        rod_mm: 10.,
        reversed: false,
    };
    query.validate_motion(document).unwrap();
    near(preview(&query, FRAC_PI_2).translation_mm[2], 8.);
    near(preview(&query, PI).translation_mm[2], 12.);
    query.followers[0].offset = 1.;
    assert!(query.prepare_sample(document, 0).is_ok());
    assert!(query.prepare_sample(document, 1).is_ok());
    assert!(query.validate_motion(document).is_err());
    assert!(query.prepare_position(document, PI).is_err());
}

#[test]
fn saved_coupling_round_trips_with_required_follower_link() {
    use multicad_core::{
        commands::Request,
        document::{EntityData, EntityId, Link, Mutation},
    };
    let (mut f, q) = coupled();
    let study = SavedMotionStudy {
        pairs: q.pairs,
        joint: q.joint,
        coordinate: q.coordinate,
        followers: q.followers,
        start: length(q.start),
        end: length(q.end),
        step: length(q.step),
        contact_tolerance_mm: q.contact_tolerance_mm,
        required_clearance_mm: 0.,
    };
    let id = EntityId::new();
    let entity = study.entity(id, "Runner travel").unwrap();
    let mut broken = entity.clone();
    let EntityData::Extension { inputs, .. } = &mut broken.data else {
        panic!()
    };
    let link = Link::new(study.followers[0].joint, "study/follower");
    assert!(inputs.contains(&link));
    inputs.retain(|input| input != &link);
    let revision = f.session.revision();
    let insert = |entity| Request {
        expected_revision: revision,
        actor: actor(),
        label: "Save travel".into(),
        edits: vec![Mutation::Insert(entity)],
    };
    assert!(f.session.apply(insert(broken)).is_err());
    f.session.apply(insert(entity)).unwrap();
    let saved = read_saved_motion_study(f.session.document(), id).unwrap();
    assert_eq!(saved, study);
    let query = saved.query(&f.session).unwrap();
    assert_eq!(query.followers, study.followers);
    query.validate_motion(f.session.document()).unwrap();
}

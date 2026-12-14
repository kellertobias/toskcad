use super::*;
use model::spatial::{self, Segment, Sketch};

fn save(session: &mut Session, id: EntityId, sketch: &Sketch) {
    let prepared = spatial::prepare(
        session,
        session.revision(),
        actor(),
        id,
        "3D sketch".into(),
        sketch,
    )
    .unwrap();
    session.commit(prepared).unwrap();
}

#[test]
fn spatial_sweep_keeps_exact_arcs_in_two_planes() {
    let (mut session, _) = fixture();
    let (profile, _) = circle(&mut session, "Pipe", 0., 1., false);
    let id = EntityId::new();
    let sketch = Sketch {
        start: [0.; 3],
        segments: vec![
            Segment::new(None, [0., 0., 20.]),
            Segment::new(Some([2., 0., 26.]), [10., 0., 30.]),
            Segment::new(None, [30., 0., 30.]),
            Segment::new(Some([36., 2., 30.]), [40., 10., 30.]),
            Segment::new(None, [40., 30., 30.]),
        ],
    };
    save(&mut session, id, &sketch);
    let request = AdvancedRequest::new_body(
        "Two bends",
        AdvancedParameters::Sweep(Default::default()),
        vec![profile],
        Some(sketch.path(id)),
    );
    commit(&mut session, &request);
    check_saved_rust_profile(&mut session, &request, PI * (60. + 10. * PI));
}

#[test]
fn spatial_guide_rebuilds_both_solids_after_reopen() {
    let (mut session, _) = fixture();
    let square = [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]];
    let (bottom, a) = loft_polygon(&mut session, "Bottom", 0., square);
    let (top, b) = loft_polygon(&mut session, "Top", 60., square.map(|p| p.map(|v| v * 2.)));
    let id = EntityId::new();
    let sketch = Sketch {
        start: [0.; 3],
        segments: [[0., 0., 12.], [6., 0., 24.], [2., 8., 42.], [0., 0., 60.]]
            .map(|end| Segment::new(None, end))
            .to_vec(),
    };
    save(&mut session, id, &sketch);
    let sweep = AdvancedRequest::new_body(
        "Spine sweep",
        AdvancedParameters::Sweep(Default::default()),
        vec![bottom.clone()],
        Some(sketch.path(id)),
    );
    let loft = AdvancedRequest::new_body(
        "Guided loft",
        AdvancedParameters::Loft(LoftParameters {
            ruled: true,
            seams: vec![a[0], b[0]],
        }),
        vec![bottom, top],
        Some(sketch.path(id)),
    );
    commit(&mut session, &sweep);
    let before = commit(&mut session, &loft);
    near(before.solid(loft.body).unwrap().volume_mm3().unwrap(), 560.);
    let mut bytes = Vec::new();
    let project = ProjectFile::new(session.document().clone()).unwrap();
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let mut supported = project_file::supported_capabilities();
    supported.remove(spatial::CAPABILITY);
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &supported).is_err());
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let mut session = Session::new(opened.project.document).unwrap();
    let mut edited = spatial::read(session.document(), id).unwrap();
    assert_eq!(edited, sketch);
    edited.segments[2].end[1] += 5.;
    save(&mut session, id, &edited);
    let new = compile(&session);
    assert!(new.snapshot().references.all_resolved());
    for req in [&loft, &sweep] {
        assert_eq!(
            AdvancedRequest::existing(session.document(), req.feature)
                .unwrap()
                .path,
            req.path
        );
        let solid = new.solid(req.body).unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        assert!(
            solid.bounds().unwrap().max[1]
                > before.solid(req.body).unwrap().bounds().unwrap().max[1] + 4.
        );
    }
    let old = session.document().clone();
    edited.segments.remove(1);
    assert!(
        spatial::prepare(
            &session,
            session.revision(),
            actor(),
            id,
            "Broken".into(),
            &edited
        )
        .is_err()
    );
    assert_eq!(old, *session.document());
}

#[test]
fn spatial_curved_loft_checks_the_destination() {
    let (mut session, _) = fixture();
    let (bottom, a) = circle(&mut session, "Inlet", 0., 1., false);
    let mut b = EntityId::new();
    let (sketch, source) = add_sketch(&mut session, Datum::Xy, "Outlet", 40., |s, _| {
        let center = s.add_point([20., 0.]);
        b = EntityId::new();
        s.sketch.curves.push(Curve {
            id: b,
            construction: false,
            kind: CurveKind::Circle {
                center,
                radius_mm: 1.,
            },
        });
    });
    let top = ProfileSource {
        sketch,
        region: sketch_regions::extract(&source).regions[0].intent(),
    };
    let id = EntityId::new();
    let mut guide = Sketch {
        start: [0.; 3],
        segments: vec![
            Segment::new(None, [0., 0., 10.]),
            Segment::new(Some([2., 0., 16.]), [10., 0., 20.]),
            Segment::new(Some([16., 0., 22.]), [20., 0., 30.]),
            Segment::new(None, [20., 0., 40.]),
        ],
    };
    save(&mut session, id, &guide);
    let loft = AdvancedRequest::new_body(
        "Curved loft",
        AdvancedParameters::Loft(LoftParameters {
            ruled: false,
            seams: vec![a, b],
        }),
        vec![bottom, top],
        Some(guide.path(id)),
    );
    let model = commit(&mut session, &loft);
    near(
        model.solid(loft.body).unwrap().volume_mm3().unwrap(),
        PI * (20. + 10. * PI),
    );
    guide.segments.last_mut().unwrap().end[2] += 1.;
    save(&mut session, id, &guide);
    assert!(
        multicad_model::Compiler::default()
            .compile(session.document(), session.revision())
            .is_err()
    );
}

#[test]
fn two_rails_control_a_wall_and_a_missed_corner_is_transactional() {
    let (mut session, _) = fixture();
    let square = [[-5., -5.], [5., -5.], [5., 5.], [-5., 5.]];
    let (bottom, a) = loft_polygon(&mut session, "Bottom", 0., square);
    let (top, b) = loft_polygon(&mut session, "Top", 20., square);
    let mut request = AdvancedRequest::new_body(
        "Two rails",
        AdvancedParameters::Loft(LoftParameters {
            ruled: true,
            seams: vec![a[0], b[0]],
        }),
        vec![bottom, top],
        None,
    );
    for y in [-5., 5.] {
        let id = EntityId::new();
        let path = Sketch {
            start: [5., y, 0.],
            segments: vec![
                Segment::new(None, [9., y, 10.]),
                Segment::new(None, [5., y, 20.]),
            ],
        };
        save(&mut session, id, &path);
        request.loft.rails.push(path.path(id));
    }
    let before = session.document().clone();
    let mut invalid = request.clone();
    invalid.loft.rails[1].curves.pop();
    let candidate =
        model::prepare_advanced(&session, session.revision(), actor(), &invalid).unwrap();
    let failure = multicad_model::Compiler::default()
        .compile(candidate.prepared.document(), session.revision())
        .err()
        .unwrap();
    assert!(failure.message.contains("Rail 2"), "{}", failure.message);
    assert_eq!(session.document(), &before);
    let built = commit(&mut session, &request);
    near(
        built.solid(request.body).unwrap().bounds().unwrap().max[0],
        9.,
    );
    near(
        built.solid(request.body).unwrap().volume_mm3().unwrap(),
        2400.,
    );
    assert_eq!(
        AdvancedRequest::existing(session.document(), request.feature)
            .unwrap()
            .loft,
        request.loft
    );
    check_saved_rust_profile(&mut session, &request, 2400.);
}

#[test]
fn planar_arc_joins_two_cylindrical_rectangles_without_duplicate_source_bodies() {
    use multicad_core::{document::Document, references::TopologyKind, sketch::cylinder};
    let mut session = Session::new(Document::new("Bridge").unwrap()).unwrap();
    let mut sections = vec![];
    let mut seams = vec![];
    let mut bodies = vec![];
    let x = [1., 0., 0.];
    let y = [0., 1., 0.];
    let z = [0., 0., 1.];
    for (name, origin, u, v, pick) in [
        ("Upright", [0., 0., 30.], x, y, [10., 0., 50.]),
        ("Horizontal", [30., 0., 0.], y, z, [50., 0., 10.]),
    ] {
        let roll = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Cylinder {
                radius: length(10.),
                height: length(40.),
                frame: PrimitiveFrame {
                    origin: origin.map(length),
                    u,
                    v,
                },
            },
        );
        let draft = model::prepare_primitive(&session, session.revision(), actor(), &roll).unwrap();
        session.commit(draft.prepared).unwrap();
        bodies.push(roll.body);
        let scene = compile(&session);
        let topology = &scene.snapshot().shapes[&roll.feature].topology;
        let key = topology
            .elements
            .iter()
            .find(|e| e.key.kind == TopologyKind::Face && e.frames.is_empty())
            .unwrap()
            .key;
        let (candidate, sketch, _) =
            cylinder::prepare(&session, actor(), topology, key, pick).unwrap();
        session.commit(candidate).unwrap();
        let mut source = Source::read(session.document(), sketch).unwrap().0;
        let corners = [[-4., -5.], [4., -5.], [4., 5.], [-4., 5.]].map(|p| source.add_point(p));
        for i in 0..4 {
            let curve = source.add_line(corners[i], corners[(i + 1) % 4]);
            if i == 0 {
                seams.push(curve)
            }
        }
        let edits = source.replace(session.document(), sketch).unwrap();
        session
            .apply(Request {
                expected_revision: session.revision(),
                actor: actor(),
                label: "Draw opening".into(),
                edits,
            })
            .unwrap();
        sections.push(ProfileSource {
            sketch,
            region: sketch_regions::extract(&source).regions[0].intent(),
        });
    }
    let arc = EntityId::new();
    let (sketch, _) = add_sketch(&mut session, Datum::Xz, "Axis arc", 0., |s, _| {
        let center = s.add_point([0., 0.]);
        let start = s.add_point([0., 50.]);
        let end = s.add_point([50., 0.]);
        s.sketch.curves.push(Curve {
            id: arc,
            construction: false,
            kind: CurveKind::Arc {
                center,
                start,
                end,
                clockwise: true,
            },
        });
    });
    let mut request = AdvancedRequest::new_body(
        "Connected cylinders",
        AdvancedParameters::Loft(LoftParameters {
            ruled: false,
            seams,
        }),
        sections,
        Some(SketchPathSource {
            sketch,
            curves: vec![arc],
        }),
    );
    request.loft.ends = [model::Continuity::G1; 2];
    let model = commit(&mut session, &request);
    assert!(
        bodies
            .iter()
            .all(|body| model.snapshot().consumed_bodies.contains(body))
    );
    let volume = model.solid(request.body).unwrap().volume_mm3().unwrap();
    assert!(volume > 8000. * PI);
    // The connector has rational walls. Verify the retained STEP boundary,
    // model file, machining mesh and undo/redo with the general reader.
    check_saved_rust_profile(&mut session, &request, volume);
}

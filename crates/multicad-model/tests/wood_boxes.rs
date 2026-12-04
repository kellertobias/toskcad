use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Entity, EntityData, EntityId, Mutation},
    materials::{Grain, LibraryDefinition, Stock, StockKind},
    model::*,
    project_file::{self, ProjectFile},
};
use multicad_kernel::{GeometryPolicy, PlaneFrame, Solid};
use multicad_model::{Compiler, EvaluationCache, Model};
use multicad_precision::Rational;
fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn fixture() -> (Session, WoodBoxRequest) {
    let material = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: Some(650.),
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: material.id,
        paneling: None,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2500.,
            width_mm: 1250.,
            grain: Grain::None,
        },
    })
    .entity(EntityId::new(), "Birch 18")
    .unwrap();
    let request = WoodBoxRequest::new(
        "Editable box",
        WoodBoxDefinition::new(stock.id, length(600.), length(400.), length(300.)),
    );
    let session = Session::new(
        Document::new("Native six-face box")
            .unwrap()
            .edited(&[Mutation::Insert(material), Mutation::Insert(stock)])
            .unwrap(),
    )
    .unwrap();
    (session, request)
}
fn native(session: &Session) -> Model {
    Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap()
}
fn apply(session: &mut Session, request: &WoodBoxRequest) {
    let prepared = prepare_wood_box(
        session,
        session.revision(),
        actor(),
        &WoodBoxChange::Set(Box::new(request.clone())),
    )
    .unwrap();
    Compiler::default()
        .compile(prepared.model.prepared.document(), session.revision() + 1)
        .unwrap();
    session.commit(prepared.model.prepared).unwrap();
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-3, "{a} != {b}");
}

fn occupied_at(model: &Model, box_source: &WoodBoxDefinition, point: [f64; 3]) -> Vec<WoodBoxFace> {
    let policy = GeometryPolicy::default();
    let probe = Solid::rust_box(
        EntityId::new().uuid_bits(),
        [Rational::new(1, 2).unwrap(); 3],
        PlaneFrame {
            origin: point.map(|coordinate| coordinate - 0.25),
            ..Default::default()
        },
        policy,
    )
    .unwrap();
    box_source
        .faces
        .iter()
        .copied()
        .filter(|face| {
            let solid = model.solid(box_source.panels[face].body).unwrap();
            let overlap = solid.rust_occupied_overlap_volume(&probe, policy).unwrap();
            if overlap < 1e-5 {
                return false;
            }
            near(overlap, 0.125);
            true
        })
        .collect()
}

fn check_open_box_shell(model: &Model, source: &WoodBoxDefinition) {
    let policy = GeometryPolicy::default();
    let mut total_volume = 0.;
    let mut outer_bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
    let solids = source
        .faces
        .iter()
        .map(|face| model.solid(source.panels[face].body).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(solids.len(), 5);
    assert!(model.solid(source.panels[&WoodBoxFace::Top].body).is_none());
    for (index, solid) in solids.iter().enumerate() {
        assert_eq!(solid.solid_count().unwrap(), 1);
        total_volume += solid.volume_mm3().unwrap();
        let bounds = solid.bounds().unwrap();
        let [outer_min, outer_max] = &mut outer_bounds;
        for (min, coordinate) in outer_min.iter_mut().zip(bounds.min) {
            *min = min.min(coordinate);
        }
        for (max, coordinate) in outer_max.iter_mut().zip(bounds.max) {
            *max = max.max(coordinate);
        }
        for previous in &solids[..index] {
            near(
                solid
                    .rust_occupied_overlap_volume(previous, policy)
                    .unwrap(),
                0.,
            );
        }
    }
    near(total_volume, 600. * 400. * 300. - 564. * 364. * 282.);
    for (coordinate, expected) in outer_bounds
        .into_iter()
        .flatten()
        .zip([0., 0., 0., 600., 400., 300.])
    {
        near(coordinate, expected);
    }
    assert!(occupied_at(model, source, [300., 200., 299.]).is_empty());
}

#[test]
fn box_defaults_produce_full_native_butt_mitre_and_finger_seams() {
    use WoodBoxFace::{Bottom, Front, Left, Top};

    for kind in [
        WoodBoxJoint::Butt,
        WoodBoxJoint::Mitre,
        WoodBoxJoint::Finger,
    ] {
        let (mut session, mut request) = fixture();
        request.definition.faces.remove(&Top);
        request.definition.joint = kind;
        apply(&mut session, &request);
        let model = native(&session);
        let face_at = |point| occupied_at(&model, &request.definition, point);
        check_open_box_shell(&model, &request.definition);
        match kind {
            WoodBoxJoint::Butt => {
                assert_eq!(face_at([3., 14., 97.]), [Left]);
                assert_eq!(face_at([14., 3., 97.]), [Left]);
            }
            WoodBoxJoint::Mitre => {
                assert_eq!(face_at([3., 14., 97.]), [Left]);
                assert_eq!(face_at([14., 3., 97.]), [Front]);
                // Where three mitres meet, each outside face owns its wedge.
                assert_eq!(face_at([3., 9., 14.]), [Left]);
                assert_eq!(face_at([9., 3., 14.]), [Front]);
                assert_eq!(face_at([9., 14., 3.]), [Bottom]);
            }
            WoodBoxJoint::Finger => {
                let owners = (0..12)
                    .map(|i| {
                        let at = face_at([8., 10., 29.37 + 22.11 * f64::from(i)]);
                        assert!(
                            at == [Left] || at == [Front],
                            "invalid finger material {at:?}"
                        );
                        at[0]
                    })
                    .collect::<Vec<_>>();
                assert!(
                    owners.windows(2).filter(|pair| pair[0] != pair[1]).count() >= 2,
                    "finger ownership does not alternate: {owners:?}"
                );
            }
        }
        let solid = model.solid(request.definition.panels[&Left].body).unwrap();
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("side.step");
        solid.write_step(&path).unwrap();
        let imported = Solid::read_step(&path, GeometryPolicy::default()).unwrap();
        near(imported.volume_mm3().unwrap(), solid.volume_mm3().unwrap());
        assert_eq!(imported.solid_count().unwrap(), 1);
    }
}

#[test]
fn mixed_box_round_trips_one_seam_override_and_leaves_the_top_open() {
    use WoodBoxFace::{Front, Left, Right, Top};

    let (mut session, mut request) = fixture();
    request.definition.faces.remove(&Top);
    request.definition.joint = WoodBoxJoint::Mitre;
    apply(&mut session, &request);
    let compiler = Compiler::default();
    let mut cache = EvaluationCache::default();
    let before = compiler
        .compile_cached(&mut cache, session.document(), session.revision(), None)
        .unwrap();
    assert_eq!(
        occupied_at(&before, &request.definition, [14., 3., 97.]),
        [Front]
    );
    request
        .definition
        .seam_overrides
        .insert(WoodBoxSeam::LeftFront, WoodBoxJoint::Butt);
    apply(&mut session, &request);
    let after = compiler
        .compile_cached(&mut cache, session.document(), session.revision(), None)
        .unwrap();
    assert_eq!(
        occupied_at(&after, &request.definition, [14., 3., 97.]),
        [Left]
    );
    assert_eq!(
        occupied_at(&after, &request.definition, [586., 3., 97.]),
        [Front]
    );
    let file = ProjectFile::new(session.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let session = Session::new(reopened.document).unwrap();
    let source = read_wood_box(session.document(), request.id).unwrap();
    assert_eq!(source, request.definition);
    assert_eq!(
        source.seam_joint(WoodBoxSeam::LeftFront),
        Some(WoodBoxJoint::Butt)
    );
    assert_eq!(
        source.seam_joint(WoodBoxSeam::RightFront),
        Some(WoodBoxJoint::Mitre)
    );
    assert_eq!(source.seam_joint(WoodBoxSeam::LeftTop), None);
    let model = native(&session);
    check_open_box_shell(&model, &source);
    assert_eq!(occupied_at(&model, &source, [14., 3., 97.]), [Left]);
    assert_eq!(occupied_at(&model, &source, [586., 3., 97.]), [Front]);
    assert_eq!(occupied_at(&model, &source, [597., 14., 97.]), [Right]);
}

#[test]
fn closed_open_top_omitted_side_and_multiple_omissions_produce_separate_nonoverlapping_native_panels()
 {
    for (index, absent) in [
        vec![],
        vec![WoodBoxFace::Top],
        vec![WoodBoxFace::Left],
        vec![WoodBoxFace::Left, WoodBoxFace::Top, WoodBoxFace::Front],
    ]
    .into_iter()
    .enumerate()
    {
        let (mut session, mut request) = fixture();
        if index == 3 {
            request.definition.origin = [length(100.), length(-250.), length(40.)];
            request.definition.rotation = angle(30.);
        }
        for face in absent {
            request.definition.faces.remove(&face);
        }
        apply(&mut session, &request);
        let native = native(&session);
        assert_eq!(
            native.snapshot().bodies.len(),
            request.definition.faces.len()
        );
        let layout = resolve_wood_box(
            session.document(),
            session.parameters(),
            &request.definition,
        )
        .unwrap();
        for panel in &layout.panels {
            let id = &request.definition.panels[&panel.face];
            let solid = native.solid(id.body).unwrap();
            assert_eq!(solid.solid_count().unwrap(), 1);
            near(solid.volume_mm3().unwrap(), panel.panel.volume_mm3());
            let expected = panel.corners().into_iter().fold(
                [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]],
                |mut b, p| {
                    for axis in 0..3 {
                        b[0][axis] = b[0][axis].min(p[axis]);
                        b[1][axis] = b[1][axis].max(p[axis]);
                    }
                    b
                },
            );
            let bounds = solid.bounds().unwrap();
            for (actual, expected) in bounds
                .min
                .into_iter()
                .chain(bounds.max)
                .zip(expected.into_iter().flatten())
            {
                near(actual, expected);
            }
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join("face.step");
            solid.write_step(&path).unwrap();
            let readback = Solid::read_step(&path, GeometryPolicy::default()).unwrap();
            near(readback.volume_mm3().unwrap(), panel.panel.volume_mm3());
            assert_eq!(readback.solid_count().unwrap(), 1);
        }
        let ids: Vec<_> = request
            .definition
            .faces
            .iter()
            .map(|face| request.definition.panels[face].body)
            .collect();
        for (i, a) in ids.iter().enumerate() {
            for b in ids.iter().skip(i + 1) {
                let relation = native
                    .solid(*a)
                    .unwrap()
                    .inspect_pair(native.solid(*b).unwrap(), 1e-7, GeometryPolicy::default())
                    .unwrap();
                near(relation.common_volume_mm3, 0.);
            }
        }
        let mut bounds = [[f64::INFINITY; 3], [f64::NEG_INFINITY; 3]];
        for id in ids {
            let b = native.solid(id).unwrap().bounds().unwrap();
            for (value, coordinate) in bounds[0].iter_mut().zip(b.min) {
                *value = value.min(coordinate);
            }
            for (value, coordinate) in bounds[1].iter_mut().zip(b.max) {
                *value = value.max(coordinate);
            }
        }
        for (actual, expected) in bounds
            .into_iter()
            .flatten()
            .zip(layout.actual_bounds.into_iter().flatten())
        {
            near(actual, expected);
        }
    }
}
#[test]
fn downstream_inside_pocket_follows_recipe_dimensions_and_reopens_without_stale_panels() {
    let (mut session, mut request) = fixture();
    request.definition.faces.remove(&WoodBoxFace::Top);
    apply(&mut session, &request);
    let bottom = request.definition.panels[&WoodBoxFace::Bottom].clone();
    let op = MachiningDefinition {
        generated_by: None,
        kind: MachiningKind::Pocket {
            center: [length(100.), length(100.)],
            size: [length(40.), length(30.)],
            depth: length(5.),
        },
        face: MachiningFace::Inside,
        targets: vec![bottom.body],
        suppressed: false,
    };
    let prepared =
        prepare_machining(&session, session.revision(), actor(), "Inside pocket", &op).unwrap();
    Compiler::default()
        .compile(prepared.model.prepared.document(), session.revision() + 1)
        .unwrap();
    session.commit(prepared.model.prepared).unwrap();
    near(
        native(&session)
            .solid(bottom.body)
            .unwrap()
            .volume_mm3()
            .unwrap(),
        564. * 364. * 18. - 40. * 30. * 5.,
    );
    request.definition.width = length(700.);
    apply(&mut session, &request);
    near(
        native(&session)
            .solid(bottom.body)
            .unwrap()
            .volume_mm3()
            .unwrap(),
        664. * 364. * 18. - 40. * 30. * 5.,
    );
    assert_eq!(
        read_wood_box(session.document(), request.id).unwrap(),
        request.definition
    );
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let file = project_file::read(
        &mut &bytes[..],
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let reopened = Session::new(file.document).unwrap();
    near(
        native(&reopened)
            .solid(bottom.body)
            .unwrap()
            .volume_mm3()
            .unwrap(),
        664. * 364. * 18. - 40. * 30. * 5.,
    );
    let before = session.document().clone();
    let mut too_small = request.clone();
    too_small.definition.width = length(100.);
    let prepared = prepare_wood_box(
        &session,
        session.revision(),
        actor(),
        &WoodBoxChange::Set(Box::new(too_small)),
    )
    .unwrap();
    assert!(
        Compiler::default()
            .compile(prepared.model.prepared.document(), session.revision() + 1)
            .is_err(),
        "Resize must diagnose the pocket outside the smaller panel"
    );
    assert_eq!(session.document(), &before);
    request.definition.faces.remove(&WoodBoxFace::Bottom);
    assert!(
        prepare_wood_box(
            &session,
            session.revision(),
            actor(),
            &WoodBoxChange::Set(Box::new(request))
        )
        .is_err()
    );
    assert_eq!(session.document(), &before);
}

#[test]
fn rotated_closed_mixed_box_accepts_a_native_pocket_and_step_export() {
    let (mut session, mut request) = fixture();
    request.definition.joint = WoodBoxJoint::Finger;
    request
        .definition
        .seam_overrides
        .insert(WoodBoxSeam::LeftBottom, WoodBoxJoint::Mitre);
    request
        .definition
        .seam_overrides
        .insert(WoodBoxSeam::FrontBottom, WoodBoxJoint::Butt);
    request.definition.origin = [length(100.), length(-200.), length(25.)];
    request.definition.rotation = angle(30.);
    apply(&mut session, &request);
    let joined = native(&session);
    let volume: f64 = request
        .definition
        .panels
        .values()
        .map(|panel| joined.solid(panel.body).unwrap().volume_mm3().unwrap())
        .sum();
    near(volume, 600. * 400. * 300. - 564. * 364. * 264.);
    let bottom = request.definition.panels[&WoodBoxFace::Bottom].body;
    let baseline = joined.solid(bottom).unwrap().volume_mm3().unwrap();
    let op = MachiningDefinition {
        generated_by: None,
        kind: MachiningKind::Pocket {
            center: [length(100.), length(100.)],
            size: [length(40.), length(30.)],
            depth: length(5.),
        },
        face: MachiningFace::Inside,
        targets: vec![bottom],
        suppressed: false,
    };
    let prepared =
        prepare_machining(&session, session.revision(), actor(), "Inside pocket", &op).unwrap();
    session.commit(prepared.model.prepared).unwrap();
    let machined = native(&session);
    near(
        machined.solid(bottom).unwrap().volume_mm3().unwrap(),
        baseline - 6000.,
    );
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("finished bottom.step");
    machined.solid(bottom).unwrap().write_step(&path).unwrap();
    let imported = Solid::read_step(&path, GeometryPolicy::default()).unwrap();
    near(imported.volume_mm3().unwrap(), baseline - 6000.);
}

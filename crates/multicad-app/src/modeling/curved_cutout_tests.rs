use super::{curved_wall_tests::publish, *};
use multicad_core::{
    commands::{Actor, Channel, Session},
    drawings::{DrawingView, Scale, VectorCurve, ViewEvaluation, ViewKind, ViewSource},
    model::{
        self, BodyInput, CompoundCutoutChange, CompoundCutoutDefinition, CompoundCutoutExtent,
        CompoundCutoutReceiver, CompoundCutoutRequest, WallRoute,
    },
    project_file,
    references::ReferenceFrame,
    sketch::Geometry,
};
use multicad_precision::PortableMath as _;

#[path = "../../../multicad-model/tests/support/compound_cutout_outlines.rs"]
mod fixture;

fn prepare(
    session: &Session,
    receiver: &BodyInput,
    outline: WallRoute,
) -> Result<model::ModelPrepared, multicad_core::commands::CommandError> {
    let request = CompoundCutoutRequest::new(
        "Cutout from one closed outline",
        CompoundCutoutDefinition {
            outline: Some(outline),
            boxes: vec![],
            receivers: vec![CompoundCutoutReceiver::new(receiver.clone())],
            extent: CompoundCutoutExtent::ThroughReceivers,
            levels: None,
        },
    );
    model::prepare_compound_cutout(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &CompoundCutoutChange::Set(Box::new(request)),
    )
}

fn solid_volume(native: &multicad_model::Model, body: EntityId) -> f64 {
    let solid = native.solid(body).unwrap();
    assert_eq!(solid.solid_count().unwrap(), 1);
    solid.volume_mm3().unwrap()
}

fn face_at(scene: &viewport::Scene, xy: [f64; 2]) -> Option<EntityId> {
    let ray = viewport::Ray::new([xy[0], xy[1], 1000.], [0., 0., -1.]).unwrap();
    scene.pick_face(ray).map(|hit| hit.instance)
}

fn projection(
    native: &multicad_model::Model,
    session: &Session,
    body: EntityId,
) -> Vec<VectorCurve> {
    let view = DrawingView {
        id: EntityId::new(),
        name: "Top projection".into(),
        source: ViewSource::Model {
            entities: vec![body],
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind: ViewKind::Projection,
        position_mm: [0.; 2],
        scale: Scale {
            numerator: 1,
            denominator: 50,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    };
    let ViewEvaluation::Ready { vectors, .. } = native
        .drawing_view(
            session.document(),
            session.revision(),
            &view,
            &multicad_model::DrawingProviders::default(),
        )
        .unwrap()
    else {
        panic!("the finished slab should have a native top projection");
    };
    vectors.into_iter().map(|vector| vector.curve).collect()
}

#[test]
fn selected_circle_changes_only_its_checked_slab_and_reopens_with_an_exact_round_rim() {
    let (mut session, [main, upper]) = fixture::slabs();
    let (sketch, circle, _) = fixture::sketch_with_multiple_outlines(&mut session);
    let prior = session.document().clone();
    let uncut = fixture::SLAB_SIZE.into_iter().product::<f64>() * fixture::THICKNESS;
    let prepared = prepare(
        &session,
        &main,
        WallRoute::Sketch {
            sketch,
            curves: vec![circle],
        },
    )
    .unwrap();
    assert_eq!(session.document(), &prior);
    session.commit(prepared.prepared).unwrap();
    let mut bytes = vec![];
    project_file::write(
        &project_file::ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let session = Session::new(opened).unwrap();
    let native = Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap();
    let expected = uncut - std::f64::consts::PI * fixture::RADIUS.powi(2) * fixture::THICKNESS;
    assert!((solid_volume(&native, main.body) - expected).abs() < 1e-3);
    assert!((solid_volume(&native, upper.body) - uncut).abs() < 1e-3);
    let scene = publish(&session);
    assert_eq!(face_at(&scene, fixture::CENTER), None);
    assert_eq!(face_at(&scene, fixture::MIXED_INTERIOR), Some(main.body));
    assert!(
        projection(&native, &session, main.body)
            .iter()
            .any(|curve| {
                let VectorCurve::Ellipse {
                    center,
                    major_mm,
                    minor_mm,
                    ..
                } = curve
                else {
                    return false;
                };
                center
                    .iter()
                    .zip(fixture::CENTER)
                    .all(|(a, b)| (a - b).abs() < 1e-5)
                    && (major_mm - fixture::RADIUS).abs() < 1e-5
                    && (minor_mm - fixture::RADIUS).abs() < 1e-5
            })
    );
}

#[test]
fn selected_and_drawn_mixed_outlines_make_the_same_opening_in_native_plan_and_3d() {
    let (mut base, [main, _]) = fixture::slabs();
    let (sketch, _, curves) = fixture::sketch_with_multiple_outlines(&mut base);
    let selected = WallRoute::Sketch { sketch, curves };
    let drawn = WallRoute::Drawn {
        curves: fixture::mixed_outline(),
    };
    let results = [selected, drawn].map(|outline| {
        let mut session = Session::new(base.document().clone()).unwrap();
        let prepared = prepare(&session, &main, outline).unwrap();
        session.commit(prepared.prepared).unwrap();
        let native = Compiler::default().compile(session.document(), session.revision()).unwrap();
        let scene = publish(&session);
        assert_eq!(face_at(&scene, fixture::MIXED_INTERIOR), None);
        assert_eq!(face_at(&scene, fixture::CENTER), Some(main.body));
        let vector = projection(&native, &session, main.body);
        assert!(vector.iter().any(|curve| matches!(curve, VectorCurve::BSpline { degree: 3, .. })));
        let [x, y] = fixture::ARC_THROUGH;
        let radius = (x - fixture::ARC_CENTER[0]).portable_hypot(y - fixture::ARC_CENTER[1]);
        assert!(vector.iter().any(|curve| matches!(curve, VectorCurve::Ellipse { major_mm, .. } if (major_mm - radius).abs() < 1e-5)));
        solid_volume(&native, main.body)
    });
    assert!((results[0] - results[1]).abs() < 1e-3);
}

#[test]
fn open_and_self_intersecting_outlines_do_not_replace_the_receiving_slab() {
    let (session, [main, _]) = fixture::slabs();
    let mut open = fixture::mixed_outline();
    open.pop();
    let crossed = [
        [1000., 1000.],
        [3500., 3000.],
        [1000., 3000.],
        [3500., 1000.],
    ];
    let crossed = (0..crossed.len())
        .map(|i| Geometry::Line {
            id: EntityId::new(),
            a: crossed[i],
            b: crossed[(i + 1) % crossed.len()],
        })
        .collect();
    let prior = session.document().clone();
    for (curves, words) in [
        (open, &["closed", "close"][..]),
        (crossed, &["intersect", "cross"][..]),
    ] {
        let failure = match prepare(&session, &main, WallRoute::Drawn { curves }) {
            Err(error) => error.to_string(),
            Ok(prepared) => match Compiler::default()
                .compile(prepared.prepared.document(), session.revision() + 1)
            {
                Err(error) => error.to_string(),
                Ok(_) => panic!("an invalid outline cannot publish a replacement solid"),
            },
        };
        let lower = failure.to_lowercase();
        assert!(words.iter().any(|word| lower.contains(word)), "{failure}");
        assert_eq!(session.document(), &prior);
    }
    let unchanged = publish(&session);
    assert_eq!(
        face_at(&unchanged, fixture::MIXED_INTERIOR),
        Some(main.body)
    );
}

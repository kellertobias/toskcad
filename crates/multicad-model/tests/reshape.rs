use multicad_core::{
    commands::{Actor, Channel, Session},
    document::Document,
    model::{self, BodyInput, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length},
    project_file::{self, ProjectFile},
    references::{AnalyticGeometry, GeometryIntent, TopologyKind},
};
use multicad_kernel::{GeometryPolicy, Solid};
use multicad_model::{Compiler, Model, ShapeSnapshot};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn compile(session: &Session) -> Model {
    Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap()
}

fn vertices(shape: &ShapeSnapshot) -> Vec<[f64; 3]> {
    shape
        .topology
        .elements
        .iter()
        .filter_map(|element| match element.geometry {
            Some(AnalyticGeometry::Point { position_mm }) => Some(position_mm),
            _ => None,
        })
        .collect()
}

fn check_vertices(shape: &ShapeSnapshot, expected: &[[f64; 3]]) {
    let actual = vertices(shape);
    assert_eq!(actual.len(), expected.len());
    for wanted in expected {
        assert!(
            actual
                .iter()
                .any(|point| point.iter().zip(wanted).all(|(a, b)| (a - b).abs() < 1e-8)),
            "missing native vertex {wanted:?} in {actual:?}"
        );
    }
}

#[test]
fn exact_face_edge_and_vertex_moves_keep_other_vertices_and_round_trip_history() {
    for kind in [TopologyKind::Face, TopologyKind::Edge, TopologyKind::Vertex] {
        let mut session = Session::new(Document::new("Direct reshape").unwrap()).unwrap();
        let make_box = |name, offset| {
            PrimitiveRequest::new(
                name,
                PrimitiveParameters::Box {
                    size: [100., 80., 60.].map(length),
                    frame: PrimitiveFrame {
                        origin: [offset, 0., 0.].map(length),
                        ..Default::default()
                    },
                },
            )
        };
        let target = make_box("Selected solid", 0.);
        let unrelated = make_box("Unrelated solid", 300.);
        for request in [&target, &unrelated] {
            let prepared =
                model::prepare_primitive(&session, session.revision(), actor(), request).unwrap();
            session.commit(prepared.prepared).unwrap();
        }
        let before_doc = session.document().clone();
        let before = compile(&session);
        let starting = &before.snapshot().shapes[&target.feature];
        assert_eq!(starting.volume_mm3, 480_000.);
        let fixed = &before.snapshot().shapes[&unrelated.feature];
        let old_points = vertices(starting);
        assert_eq!(old_points.len(), 8);
        let chosen_point = |point: [f64; 3]| {
            point[0] == 100.
                && (kind == TopologyKind::Face
                    || (point[1] == 80. && (kind == TopologyKind::Edge || point[2] == 60.)))
        };
        let picked = starting
            .topology
            .elements
            .iter()
            .find(|element| {
                element.key.kind == kind
                    && match element.geometry {
                        Some(AnalyticGeometry::Plane { frame }) => {
                            frame.normal()[0].abs() == 1. && frame.origin_mm[0] == 100.
                        }
                        Some(AnalyticGeometry::Point { position_mm }) => chosen_point(position_mm),
                        Some(AnalyticGeometry::Line { a_mm, b_mm }) => {
                            chosen_point(a_mm) && chosen_point(b_mm)
                        }
                        _ => false,
                    }
            })
            .expect("native starting face, edge or corner");
        let intent = GeometryIntent::capture(&starting.topology, picked.key).unwrap();
        let input = BodyInput {
            body: target.body,
            producer: target.feature,
        };
        let rejected =
            model::ReshapeRequest::new(input.clone(), intent.clone(), [-100., 0., 0.].map(length));
        let rejected =
            model::prepare_reshape(&session, session.revision(), actor(), &rejected).unwrap();
        let Err(refusal) =
            Compiler::default().compile(rejected.prepared.document(), session.revision() + 1)
        else {
            panic!("merging a corner into an existing vertex must refuse the solid");
        };
        assert!(
            refusal.message.to_lowercase().contains("collapse"),
            "{refusal}"
        );
        assert_eq!(session.document(), &before_doc);

        let delta = if kind == TopologyKind::Edge {
            [20., 0., 0.]
        } else {
            [12., 9., 8.]
        };
        let request = model::ReshapeRequest::new(input, intent, delta.map(length));
        let prepared =
            model::prepare_reshape(&session, session.revision(), actor(), &request).unwrap();
        let preview = Compiler::default()
            .compile(prepared.prepared.document(), session.revision() + 1)
            .unwrap();
        assert_eq!(session.document(), &before_doc);
        assert_eq!(preview.snapshot().bodies[&target.body], request.feature);
        let changed = &preview.snapshot().shapes[&request.feature];
        assert_eq!(changed.solid_count, 1);
        let expected = old_points
            .into_iter()
            .map(|point| {
                if chosen_point(point) {
                    std::array::from_fn(|axis| point[axis] + delta[axis])
                } else {
                    point
                }
            })
            .collect::<Vec<_>>();
        check_vertices(changed, &expected);
        if kind == TopologyKind::Edge {
            assert!((changed.volume_mm3 - 528_000.).abs() < 1e-5);
            assert!(changed.topology.elements.iter().any(|element| {
                matches!(element.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm })
                    if a_mm[0] == 120. && b_mm[0] == 120. && a_mm[1] == 80. && b_mm[1] == 80.)
            }));
        } else {
            assert!(changed.volume_mm3 > starting.volume_mm3);
        }
        let same = &preview.snapshot().shapes[&unrelated.feature];
        assert_eq!(same.volume_mm3, fixed.volume_mm3);
        assert_eq!(same.bounds, fixed.bounds);
        check_vertices(same, &vertices(fixed));

        let export = tempfile::tempdir().unwrap();
        let step = export.path().join("reshaped.step");
        preview
            .solid(request.feature)
            .unwrap()
            .write_step(&step)
            .unwrap();
        let imported = Solid::read_step(&step, GeometryPolicy::default()).unwrap();
        assert_eq!(imported.solid_count().unwrap(), 1);
        assert!((imported.volume_mm3().unwrap() - changed.volume_mm3).abs() < 1e-5);

        session.commit(prepared.prepared).unwrap();
        let applied = session.document().clone();
        session.undo(session.revision(), actor()).unwrap();
        assert_eq!(session.document(), &before_doc);
        assert_eq!(
            compile(&session).snapshot().bodies[&target.body],
            target.feature
        );
        session.redo(session.revision(), actor()).unwrap();
        assert_eq!(session.document(), &applied);
        assert_eq!(
            compile(&session).snapshot().bodies[&target.body],
            request.feature
        );

        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(applied.clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(reopened, applied);
        let rebuilt = compile(&Session::new(reopened).unwrap());
        check_vertices(&rebuilt.snapshot().shapes[&request.feature], &expected);
    }
}

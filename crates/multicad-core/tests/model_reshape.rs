use multicad_core::{
    commands::{Actor, Channel, Session},
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityData, EntityId},
    model::*,
    parameters::BoundExpression,
    project_file::{self, ProjectFile},
    references::{GeometryIntent, Origin, TopologyKind},
};
use std::collections::BTreeSet;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn fixture() -> (Session, BodyInput, EntityId) {
    let mut document = Document::new("Reshape source").unwrap();
    let rise = Entity::new(
        "rise",
        EntityData::Parameter {
            expression: "3".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    let parameter = rise.id;
    document.insert(rise).unwrap();
    let mut session = Session::new(document).unwrap();
    let stock = PrimitiveRequest::new(
        "Stock",
        PrimitiveParameters::Box {
            size: [length(30.), length(20.), length(10.)],
            frame: Default::default(),
        },
    );
    let prepared = prepare_primitive(&session, 0, actor(), &stock).unwrap();
    session.commit(prepared.prepared).unwrap();
    (
        session,
        BodyInput {
            body: stock.body,
            producer: stock.feature,
        },
        parameter,
    )
}

fn selection(input: &BodyInput, kind: TopologyKind) -> GeometryIntent {
    GeometryIntent {
        id: EntityId::new(),
        kind,
        origins: BTreeSet::from([Origin {
            source: input.producer,
            role: "source.captured".into(),
        }]),
        boundary: None,
        attachment: None,
    }
}

#[test]
fn reshape_keeps_one_capture_on_the_producer_through_edit_undo_redo_and_reopen() {
    let (mut session, input, parameter) = fixture();
    let original = session.document().clone();
    let displacement = [
        length(0.),
        length(0.),
        Dimension::Expression {
            expression: BoundExpression::bind(&original, "=$rise", "mm", None).unwrap(),
        },
    ];
    let edge = selection(&input, TopologyKind::Edge);
    let mut request = ReshapeRequest::new(input.clone(), edge.clone(), displacement);
    let candidate = prepare_reshape(&session, session.revision(), actor(), &request).unwrap();
    assert_eq!(session.document(), &original);
    assert_eq!(candidate.outputs[0].body, input.body);
    let document = candidate.prepared.document();
    assert_eq!(
        ReshapeRequest::existing(document, request.feature).unwrap(),
        request
    );
    let (source, saved) = read_reshape(document, request.feature).unwrap();
    assert_eq!(
        source.resolve_displacement(session.parameters()).unwrap(),
        [0., 0., 3.]
    );
    assert_eq!(saved, edge);
    let EntityData::Feature {
        definition, inputs, ..
    } = &document.get(request.feature).unwrap().data
    else {
        panic!("Reshape feature expected");
    };
    assert!(definition.data.get("selection").is_none());
    assert_eq!(inputs.len(), 2);
    assert!(
        inputs
            .iter()
            .any(|link| link.target == input.producer && link.geometry.as_ref() == Some(&edge))
    );
    assert!(
        inputs
            .iter()
            .any(|link| link.target == parameter && link.geometry.is_none())
    );
    session.commit(candidate.prepared).unwrap();
    let applied = session.document().clone();

    request.displacement[0] = length(-2.);
    let edit = prepare_reshape_edit(&session, session.revision(), actor(), &request).unwrap();
    session.commit(edit.prepared).unwrap();
    assert_eq!(
        ReshapeRequest::existing(session.document(), request.feature).unwrap(),
        request
    );
    let edited = session.document().clone();
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &applied);
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &original);
    session.redo(session.revision(), actor()).unwrap();
    session.redo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &edited);

    let project = ProjectFile::new(edited.clone()).unwrap();
    assert!(project.capabilities().contains(RESHAPE_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let mut supported = project_file::supported_capabilities();
    assert!(supported.remove(RESHAPE_CAPABILITY));
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &supported).is_err());
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    assert_eq!(opened.project.document, edited);
    assert_eq!(
        ReshapeRequest::existing(&opened.project.document, request.feature).unwrap(),
        request
    );
}

#[test]
fn reshape_refuses_invalid_capture_displacement_and_source_without_changes() {
    let (mut session, input, _) = fixture();
    let original = session.document().clone();
    let vertex = selection(&input, TopologyKind::Vertex);
    let valid = ReshapeRequest::new(
        input.clone(),
        vertex.clone(),
        [length(2.), length(0.), length(1.)],
    );
    for request in [
        ReshapeRequest {
            displacement: [length(0.), length(0.), length(0.)],
            ..valid.clone()
        },
        ReshapeRequest {
            displacement: [angle(1.), length(0.), length(0.)],
            ..valid.clone()
        },
        ReshapeRequest {
            displacement: [length(f64::INFINITY), length(0.), length(0.)],
            ..valid.clone()
        },
        ReshapeRequest {
            selection: GeometryIntent {
                id: EntityId::nil(),
                ..selection(&input, TopologyKind::Face)
            },
            ..valid.clone()
        },
        ReshapeRequest {
            feature: EntityId::nil(),
            ..valid.clone()
        },
    ] {
        assert!(prepare_reshape(&session, session.revision(), actor(), &request).is_err());
    }
    assert!(prepare_reshape(&session, session.revision() + 1, actor(), &valid).is_err());
    assert_eq!(session.document(), &original);

    let candidate = prepare_reshape(&session, session.revision(), actor(), &valid).unwrap();
    let mut feature = candidate
        .prepared
        .document()
        .get(valid.feature)
        .unwrap()
        .clone();
    let EntityData::Feature { inputs, .. } = &mut feature.data else {
        panic!("Reshape feature expected")
    };
    inputs
        .iter_mut()
        .find(|link| link.geometry.is_some())
        .unwrap()
        .target = input.body;
    let mut broken = candidate.prepared.document().clone();
    assert!(broken.replace(feature).is_err());
    session.commit(candidate.prepared).unwrap();
    let committed = session.document().clone();
    let mut other_capture = valid.clone();
    other_capture.selection = selection(&input, TopologyKind::Vertex);
    assert!(prepare_reshape_edit(&session, session.revision(), actor(), &other_capture).is_err());
    let stale_upstream = ReshapeRequest {
        feature: EntityId::new(),
        ..valid
    };
    assert!(prepare_reshape(&session, session.revision(), actor(), &stale_upstream).is_err());
    assert_eq!(session.document(), &committed);
}

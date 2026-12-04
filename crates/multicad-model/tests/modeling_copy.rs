use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityData, EntityId},
    model::{
        self, BodyInput, InstanceCopyRequest, InstanceCopySource, InstanceMoveRequest,
        ModelingCopyMode, ModelingCopyRequest, NumericTransform, PlacementBatchRequest,
        PrimitiveParameters, PrimitiveRequest, angle, length,
    },
    project_file::{self, ProjectFile},
    symbols,
};
use multicad_model::{Compiler, Model};
use std::collections::BTreeMap;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn box_size(x: f64) -> PrimitiveParameters {
    PrimitiveParameters::Box {
        size: [x, 3., 4.].map(length),
        frame: Default::default(),
    }
}

fn fixture() -> (Session, PrimitiveRequest) {
    let mut session = Session::new(Document::new("Copy geometry").unwrap()).unwrap();
    let part = PrimitiveRequest::new("Original box", box_size(2.));
    let prepared = model::prepare_primitive(&session, 0, actor(), &part).unwrap();
    session.commit(prepared.prepared).unwrap();
    (session, part)
}

fn source(part: &PrimitiveRequest) -> InstanceCopySource {
    InstanceCopySource::Part {
        source: BodyInput {
            body: part.body,
            producer: part.feature,
        },
    }
}

fn translation(x: f64) -> NumericTransform {
    NumericTransform {
        translation: [x, 0., 0.].map(length),
        ..Default::default()
    }
}

fn copy(session: &mut Session, request: &ModelingCopyRequest) {
    let batch = PlacementBatchRequest {
        model_copies: vec![request.clone()],
        ..Default::default()
    };
    let prepared =
        model::prepare_placement_batch(session, session.revision(), actor(), &batch).unwrap();
    session.commit(prepared.prepared).unwrap();
}

fn compile(session: &Session) -> Model {
    Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap()
}

fn bounds_x(model: &Model, id: EntityId) -> [f64; 2] {
    let snapshot = model.snapshot();
    let bounds = if let Some(occurrence) = snapshot.occurrences.get(&id) {
        occurrence.bounds
    } else {
        snapshot.shapes[&snapshot.bodies[&id]].bounds
    };
    [bounds.min[0], bounds.max[0]]
}

fn primitive_feature(document: &Document, part: EntityId) -> EntityId {
    let EntityData::Part { features, .. } = &document.get(part).unwrap().data else {
        panic!("expected editable Part")
    };
    *features
        .iter()
        .find(|id| model::read_primitive(document, **id).is_ok())
        .unwrap()
}

fn edit_size(session: &mut Session, feature: EntityId, x: f64) {
    let prepared =
        model::prepare_primitive_edit(session, session.revision(), actor(), feature, &box_size(x))
            .unwrap();
    session.commit(prepared.prepared).unwrap();
}

#[test]
fn independent_part_copy_has_its_own_editable_producer_and_native_bounds() {
    let (mut session, original) = fixture();
    let placed = ModelingCopyRequest::new(source(&original), translation(30.));
    copy(&mut session, &placed);
    let copied = primitive_feature(session.document(), placed.output);
    assert_ne!(copied, original.feature);
    assert_eq!(bounds_x(&compile(&session), placed.output), [30., 32.]);
    edit_size(&mut session, original.feature, 5.);
    assert_eq!(bounds_x(&compile(&session), placed.output), [30., 32.]);
    edit_size(&mut session, copied, 8.);
    let native = compile(&session);
    assert_eq!(bounds_x(&native, original.body), [0., 5.]);
    assert_eq!(bounds_x(&native, placed.output), [30., 38.]);
}

#[test]
fn local_symbol_reuses_one_definition_moves_per_occurrence_and_detaches_to_part() {
    let (mut session, original) = fixture();
    let before = session.document().clone();
    let mut linked = ModelingCopyRequest::new(source(&original), translation(30.));
    linked.mode = ModelingCopyMode::Linked;
    let revision = session.revision();
    copy(&mut session, &linked);
    assert_eq!(session.revision(), revision + 1);
    let initial = compile(&session);
    assert!(initial.snapshot().bodies.is_empty());
    assert_eq!(initial.snapshot().occurrences.len(), 2);
    let existing = initial
        .snapshot()
        .occurrences
        .keys()
        .copied()
        .find(|id| *id != linked.output)
        .unwrap();
    assert_eq!(bounds_x(&initial, existing), [0., 2.]);
    let definition = symbols::read_instance(session.document(), existing)
        .unwrap()
        .definition;
    assert_eq!(
        symbols::project_local(session.document(), definition)
            .unwrap()
            .unwrap()
            .archived_part,
        Some(original.body)
    );
    assert_eq!(
        symbols::read_instance(session.document(), linked.output)
            .unwrap()
            .definition,
        definition
    );

    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &before);
    session.redo(session.revision(), actor()).unwrap();
    let mut repeat = ModelingCopyRequest::new(
        InstanceCopySource::Instance {
            instance: linked.output,
        },
        translation(30.),
    );
    repeat.mode = ModelingCopyMode::Linked;
    copy(&mut session, &repeat);
    assert_eq!(symbols::definitions(session.document()).unwrap().len(), 1);
    assert_eq!(
        symbols::read_instance(session.document(), repeat.output)
            .unwrap()
            .definition,
        definition
    );

    let detached = ModelingCopyRequest::new(
        InstanceCopySource::Instance {
            instance: repeat.output,
        },
        translation(30.),
    );
    copy(&mut session, &detached);
    let detached_primitive = primitive_feature(session.document(), detached.output);
    edit_size(&mut session, detached_primitive, 7.);

    let mut replacement = symbols::read_definition(session.document(), definition).unwrap();
    let mut template = Session::new(replacement.template).unwrap();
    edit_size(&mut template, original.feature, 4.);
    replacement.template = template.document().clone();
    replacement.revision = symbols::next_revision(
        session.document(),
        replacement.symbol,
        &replacement.revision,
    )
    .unwrap();
    let update =
        symbols::SymbolUpdateRequest::new(session.document(), definition, replacement).unwrap();
    let prepared = symbols::prepare_update(&session, session.revision(), actor(), &update).unwrap();
    session.commit(prepared.prepared).unwrap();

    let moved = model::prepare_instance_moves(
        &session,
        session.revision(),
        actor(),
        &[InstanceMoveRequest::new(linked.output, translation(5.))],
    )
    .unwrap();
    session.commit(moved.prepared).unwrap();
    let mut bytes = vec![];
    let file = ProjectFile::new(session.document().clone()).unwrap();
    assert!(
        file.capabilities()
            .contains(symbols::PROJECT_LOCAL_CAPABILITY)
    );
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let mut before_copy_support = project_file::supported_capabilities();
    before_copy_support.remove(symbols::PROJECT_LOCAL_CAPABILITY);
    assert!(
        project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &before_copy_support
        )
        .is_err()
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let reopened = Session::new(opened.project.document).unwrap();
    let native = compile(&reopened);
    for (instance, bounds) in [
        (existing, [0., 4.]),
        (linked.output, [35., 39.]),
        (repeat.output, [60., 64.]),
        (detached.output, [90., 97.]),
    ] {
        assert_eq!(bounds_x(&native, instance), bounds);
    }
    assert_eq!(
        native.snapshot().bodies.keys().copied().collect::<Vec<_>>(),
        [detached.output]
    );
    assert_eq!(native.snapshot().occurrences.len(), 3);
}

#[test]
fn existing_assembly_symbol_detaches_as_an_editable_placed_assembly() {
    let (mut session, part) = fixture();
    let member = InstanceCopyRequest::new(
        source(&part),
        NumericTransform {
            angle: angle(90.),
            ..translation(10.)
        },
    );
    let prepared = model::prepare_instance_copies(
        &session,
        session.revision(),
        actor(),
        std::slice::from_ref(&member),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let assembly = model::AssemblyRequest::new("Assembly", vec![member.instance], vec![part.body]);
    let prepared =
        model::prepare_assembly(&session, session.revision(), actor(), &assembly).unwrap();
    session.commit(prepared.prepared).unwrap();
    let author = symbols::SymbolAuthorRequest::new(
        "Assembly symbol",
        assembly.assembly,
        symbols::SymbolKind::Dynamic,
        vec![],
        None,
    );
    let prepared = symbols::prepare_author(&session, session.revision(), actor(), &author).unwrap();
    session.commit(prepared.prepared).unwrap();
    let symbol = symbols::SymbolPlaceRequest::new(
        session.document(),
        author.definition,
        "Pinned assembly",
        BTreeMap::new(),
        Default::default(),
    )
    .unwrap();
    let prepared = symbols::prepare_place(&session, session.revision(), actor(), &symbol).unwrap();
    session.commit(prepared.prepared).unwrap();
    let detached = ModelingCopyRequest::new(
        InstanceCopySource::Instance {
            instance: symbol.instance,
        },
        translation(30.),
    );
    copy(&mut session, &detached);
    let document = session.document();
    assert!(
        ProjectFile::new(document.clone())
            .unwrap()
            .capabilities()
            .contains(model::COPY_DEPENDENCIES_CAPABILITY)
    );
    let EntityData::Instance { component, .. } = document.get(detached.output).unwrap().data else {
        panic!("detached occurrence")
    };
    let copy_definition = model::AssemblyRequest::existing(document, component).unwrap();
    assert_ne!(copy_definition.definition_parts, vec![part.body]);
    let copied_feature = primitive_feature(document, copy_definition.definition_parts[0]);
    let native = compile(&session);
    assert_eq!(bounds_x(&native, detached.output), [37., 40.]);
    edit_size(&mut session, copied_feature, 8.);
    let adjusted = compile(&session);
    assert_eq!(
        adjusted.snapshot().occurrences[&symbol.instance].bounds.max[1],
        2.
    );
    assert_eq!(
        adjusted.snapshot().occurrences[&detached.output].bounds.max[1],
        8.
    );
    let prepared = multicad_core::hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        multicad_core::hierarchy::Action::DeleteWithDependents {
            id: detached.output,
        },
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    assert!(session.document().get(component).is_none());
    assert!(session.document().get(copied_feature).is_none());
    let deleted = compile(&session);
    assert!(
        !deleted
            .snapshot()
            .occurrences
            .contains_key(&detached.output)
    );
    assert_eq!(
        deleted.snapshot().occurrences[&symbol.instance].bounds.max[1],
        2.
    );
}

#[test]
fn linked_promotion_refuses_an_existing_raw_occurrence_without_changing_the_source() {
    let (mut session, original) = fixture();
    let raw = InstanceCopyRequest::new(source(&original), translation(10.));
    let prepared =
        model::prepare_instance_copies(&session, session.revision(), actor(), &[raw]).unwrap();
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut linked = ModelingCopyRequest::new(source(&original), translation(20.));
    linked.mode = ModelingCopyMode::Linked;
    let batch = PlacementBatchRequest {
        model_copies: vec![linked],
        ..Default::default()
    };
    let error = model::prepare_placement_batch(&session, session.revision(), actor(), &batch)
        .err()
        .unwrap()
        .to_string();
    assert!(
        error.contains("still uses this Part or its features"),
        "{error}"
    );
    assert_eq!(session.document(), &before);
}

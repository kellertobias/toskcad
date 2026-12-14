use super::*;
use crate::{
    commands::Channel,
    hierarchy::{self, Action},
    project_file::{self, ProjectFile},
};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn session() -> Session {
    Session::new(Document::new("Stair destinations").unwrap()).unwrap()
}

fn add_level(session: &mut Session, name: &str, elevation: f64) -> EntityId {
    let (id, prepared) = prepare_level(
        session,
        session.revision(),
        actor(),
        name,
        &LevelDefinition {
            elevation: length(elevation),
            height: length(2800.),
            slab_thickness: length(180.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    id
}

fn stair(base: EntityId) -> StairDefinition {
    StairDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level: base,
        to_level: None,
        to_pedestal: None,
        slab_thickness: None,
        automatic_stairwell: true,
        form: StairForm::Straight,
        start: [length(100.), length(200.)],
        direction_deg: 0.,
        width: length(1000.),
        risers: 16,
        going: length(280.),
    }
}

fn prepare(session: &Session, stair: &StairDefinition) -> ModelPrepared {
    prepare_stair(session, session.revision(), actor(), "Stair", stair, None).unwrap()
}

fn link(prepared: &ModelPrepared) -> StairDefinition {
    read_stair(prepared.prepared.document(), prepared.outputs[0].feature).unwrap()
}

fn add_slab(session: &mut Session, level: EntityId) -> CreatedBody {
    let prepared = prepare_slab(
        session,
        session.revision(),
        actor(),
        "Floor",
        &SlabDefinition {
            room_walls: vec![],
            output: BodyOutput {
                body: EntityId::new(),
            },
            level,
            kind: SlabKind::Slab,
            outline: [[0., 0.], [8000., 0.], [8000., 5000.], [0., 5000.]]
                .map(|point| point.map(length))
                .to_vec(),
            thickness: None,
            pedestal: None,
            holes: vec![],
        },
        None,
    )
    .unwrap();
    let slab = prepared.outputs[0].clone();
    session.commit(prepared.prepared).unwrap();
    slab
}

#[test]
fn stairwell_invalidation_rebuilds_surviving_receivers_without_hierarchy_cascades() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    let first = add_level(&mut session, "First", 2800.);
    let second = add_level(&mut session, "Second", 5600.);
    let ground_slab = add_slab(&mut session, base);
    let first_slab = add_slab(&mut session, first);
    let second_slab = add_slab(&mut session, second);
    let mut stair = stair(base);
    let prepared = prepare(&session, &stair);
    let feature = prepared.outputs[0].feature;
    let placed = session.commit(prepared.prepared).unwrap();
    for id in [first_slab.feature, first_slab.body] {
        assert!(placed.invalidated.contains(&id));
        assert!(placed.rebuild_order.contains(&id));
    }
    assert!(!placed.invalidated.contains(&second_slab.feature));
    assert!(
        !session
            .document()
            .affected([feature])
            .unwrap()
            .contains(&first_slab.feature)
    );

    stair.to_level = Some(second);
    let retargeted =
        prepare_stair_edit(&session, session.revision(), actor(), feature, &stair).unwrap();
    let change = session.commit(retargeted.prepared).unwrap();
    for id in [
        first_slab.feature,
        first_slab.body,
        second_slab.feature,
        second_slab.body,
    ] {
        assert!(change.invalidated.contains(&id));
        assert!(change.rebuild_order.contains(&id));
    }
    assert!(!change.invalidated.contains(&ground_slab.feature));

    let removal = hierarchy::deletion_plan(&session, stair.output.body).unwrap();
    assert_eq!(
        removal.removed,
        BTreeSet::from([feature, stair.output.body])
    );
    let removed = hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        Action::Delete {
            id: stair.output.body,
        },
    )
    .unwrap();
    let change = session.commit(removed.prepared).unwrap();
    for id in [second_slab.feature, second_slab.body] {
        assert!(change.invalidated.contains(&id));
        assert!(change.rebuild_order.contains(&id));
        assert!(session.document().get(id).is_some());
    }
    assert!(!change.invalidated.contains(&first_slab.feature));

    session.undo(session.revision(), actor()).unwrap();
    let removed_slab = hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        Action::Delete {
            id: second_slab.body,
        },
    )
    .unwrap();
    session.commit(removed_slab.prepared).unwrap();
    assert_eq!(
        read_stair(session.document(), feature).unwrap().to_level,
        Some(second)
    );
    assert!(session.document().get(second_slab.feature).is_none());
    assert!(session.document().get(first_slab.body).is_some());
}

#[test]
fn persisted_automatic_stair_without_a_target_is_rejected() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    add_level(&mut session, "First", 2800.);
    let prepared = prepare(&session, &stair(base));
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    let mut broken = session.document().get(feature).unwrap().clone();
    let EntityData::Feature {
        definition, inputs, ..
    } = &mut broken.data
    else {
        panic!("expected a stair feature");
    };
    definition.data.as_object_mut().unwrap().remove("to_level");
    inputs.retain(|link| link.role != "to_level");
    let refused = session
        .prepare(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Remove a required stair target".into(),
            edits: vec![Mutation::Replace(broken)],
        })
        .err()
        .unwrap();
    assert!(
        refused
            .to_string()
            .contains("requires a linked destination level")
    );
}

#[test]
fn automatic_draft_and_apply_use_the_nearest_real_floor_and_keep_an_explicit_override() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 100.);
    let far = add_level(&mut session, "Second", 5200.);
    let near = add_level(&mut session, "First", 3180.);
    add_level(&mut session, "Basement", -3000.);
    add_level(&mut session, "Ground reference", 100.);
    let mut draft = stair(base);
    let document = session.document();
    let parameters = session.parameters();
    assert_eq!(
        nearest_stair_destination(document, parameters, base).unwrap(),
        Some(near)
    );
    assert_eq!(
        resolve_stair(document, parameters, &draft)
            .unwrap()
            .check
            .rise_mm,
        3080.
    );

    let default = prepare(&session, &draft);
    assert_eq!(link(&default).to_level, Some(near));
    assert_eq!(levels(default.prepared.document()).count(), 5);
    draft.to_level = Some(far);
    let override_ = prepare(&session, &draft);
    let saved = link(&override_);
    assert_eq!(saved.to_level, Some(far));
    assert!(saved.automatic_stairwell);
    assert_eq!(levels(override_.prepared.document()).count(), 5);
    assert_eq!(
        resolve_stair(document, parameters, &saved)
            .unwrap()
            .check
            .rise_mm,
        5100.
    );
}

#[test]
fn creating_and_undoing_a_stair_creates_and_removes_its_generated_floor_atomically() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 100.);
    let before = session.document().clone();
    let draft = stair(base);
    assert_eq!(
        nearest_stair_destination(session.document(), session.parameters(), base).unwrap(),
        None
    );
    assert_eq!(
        resolve_stair(session.document(), session.parameters(), &draft)
            .unwrap()
            .check
            .rise_mm,
        2800.
    );
    let prepared = prepare(&session, &draft);
    let destination = link(&prepared).to_level.unwrap();
    let level = resolve_level(
        prepared.prepared.document(),
        prepared.prepared.parameters(),
        destination,
    )
    .unwrap();
    assert_eq!(
        (level.elevation_mm, level.height_mm, level.slab_mm),
        (2900., 2800., 180.)
    );

    let revision = session.revision();
    session.commit(prepared.prepared).unwrap();
    assert_eq!(session.revision(), revision + 1);
    assert_eq!(levels(session.document()).count(), 2);
    assert_eq!(stairs(session.document()).count(), 1);
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &before);

    let mut second = stair(base);
    let prepared = prepare(&session, &second);
    let target = link(&prepared).to_level.unwrap();
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    let before_move = session.document().clone();
    second.level = target;
    let moved =
        prepare_stair_edit(&session, session.revision(), actor(), feature, &second).unwrap();
    let new_upper = link(&moved).to_level.unwrap();
    assert_ne!(new_upper, target);
    assert_eq!(
        resolve_level(
            moved.prepared.document(),
            moved.prepared.parameters(),
            new_upper
        )
        .unwrap()
        .elevation_mm,
        5700.
    );
    session.commit(moved.prepared).unwrap();
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &before_move);
}

#[test]
fn old_source_without_a_destination_preserves_its_rise_and_omits_the_stairwell_capability() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    let near = add_level(&mut session, "First", 2500.);
    let nominal = add_level(&mut session, "Old nominal", 2800.);
    let mut legacy = stair(base);
    legacy.automatic_stairwell = false;
    let prepared = prepare(&session, &legacy);
    let feature = prepared.outputs[0].feature;
    assert_eq!(link(&prepared).to_level, Some(nominal));
    session.commit(prepared.prepared).unwrap();

    let prepared =
        prepare_stair_edit(&session, session.revision(), actor(), feature, &legacy).unwrap();
    let EntityData::Feature { definition, .. } =
        &prepared.prepared.document().get(feature).unwrap().data
    else {
        panic!("expected a stair feature");
    };
    assert!(definition.data.get("automatic_stairwell").is_none());
    assert!(definition.data.get("to_level").is_none());
    session.commit(prepared.prepared).unwrap();
    let project = ProjectFile::new(session.document().clone()).unwrap();
    assert!(!project.capabilities().contains(STAIRWELL_CAPABILITY));
    let supported = project_file::supported_capabilities();
    let mut old = supported.clone();
    old.remove(STAIRWELL_CAPABILITY);
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(&mut bytes.as_slice(), Default::default(), &old).unwrap();
    assert_eq!(reopened.project.document, *session.document());
    assert_eq!(
        read_stair(&reopened.project.document, feature).unwrap(),
        legacy
    );
    assert_eq!(
        resolve_stair(session.document(), session.parameters(), &legacy)
            .unwrap()
            .check
            .rise_mm,
        2800.
    );

    let mut modern = stair(base);
    modern.to_level = Some(near);
    let prepared = prepare(&session, &modern);
    let project = ProjectFile::new(prepared.prepared.document().clone()).unwrap();
    assert!(project.capabilities().contains(STAIRWELL_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &old).is_err());
    let reopened =
        project_file::read(&mut bytes.as_slice(), Default::default(), &supported).unwrap();
    assert_eq!(reopened.project.document, *prepared.prepared.document());
}

fn platform(level: EntityId) -> SlabDefinition {
    SlabDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level,
        kind: SlabKind::Pedestal,
        outline: vec![],
        room_walls: vec![],
        thickness: Some(length(450.)),
        pedestal: Some(PedestalOptions {
            footprint: Some(PedestalFootprint::Rectangle {
                center: Box::new([length(1800.), length(200.)]),
                width: length(1000.),
                depth: length(600.),
            }),
            ..Default::default()
        }),
        holes: vec![],
    }
}

fn add_platform(session: &mut Session, label: &str, data: &SlabDefinition) -> CreatedBody {
    let prepared = prepare_slab(session, session.revision(), actor(), label, data, None).unwrap();
    let output = prepared.outputs[0].clone();
    session.commit(prepared.prepared).unwrap();
    output
}

#[test]
fn pedestal_dimensions_and_finish_links_round_trip_without_changing_legacy_documents() {
    let mut session = session();
    let base = add_level(&mut session, "Ground", 150.);
    let material = |name, color_rgba| {
        Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba,
                section_hatch: None,
            },
        )
    };
    let top = material("Timber", [160, 100, 40, 255]);
    let sides = material("Lime plaster", [220, 220, 220, 255]);
    let (top_id, side_id) = (top.id, sides.id);
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Add separate finishes".into(),
            edits: vec![Mutation::Insert(top), Mutation::Insert(sides)],
        })
        .unwrap();
    let mut legacy = platform(base);
    legacy.pedestal = None;
    legacy.outline = [[0., 0.], [450., 0.], [0., 300.]]
        .map(|point| point.map(length))
        .to_vec();
    let original = add_platform(&mut session, "Legacy triangle", &legacy);
    let supported = project_file::supported_capabilities();
    let mut older = supported.clone();
    older.remove(crate::model::PEDESTAL_CAPABILITY);
    let write = |document: &Document| {
        let project = ProjectFile::new(document.clone()).unwrap();
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        (project, bytes)
    };
    let (project, bytes) = write(session.document());
    assert!(
        !project
            .capabilities()
            .contains(crate::model::PEDESTAL_CAPABILITY)
    );
    let opened = project_file::read(&mut bytes.as_slice(), Default::default(), &older).unwrap();
    assert_eq!(
        read_slab(&opened.project.document, original.feature).unwrap(),
        legacy
    );

    let mut rectangular = platform(base);
    let finishes = rectangular.pedestal.as_mut().unwrap();
    finishes.top_material = Some(top_id);
    finishes.side_material = Some(side_id);
    let receiving = add_platform(&mut session, "Rectangular pedestal", &rectangular);
    let slab = resolve_slab(session.document(), session.parameters(), &rectangular).unwrap();
    assert_eq!((slab.bottom_mm, slab.top_mm), (150., 600.));
    assert_eq!(
        slab.outline,
        [[1300., -100.], [2300., -100.], [2300., 500.], [1300., 500.]]
    );
    let links = session
        .document()
        .get(receiving.feature)
        .unwrap()
        .references();
    assert!(links.contains(&Link::new(top_id, "top_material")));
    assert!(links.contains(&Link::new(side_id, "side_material")));
    let (project, bytes) = write(session.document());
    assert!(
        project
            .capabilities()
            .contains(crate::model::PEDESTAL_CAPABILITY)
    );
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());
    let opened = project_file::read(&mut bytes.as_slice(), Default::default(), &supported).unwrap();
    assert_eq!(
        read_slab(&opened.project.document, receiving.feature).unwrap(),
        rectangular
    );
    rectangular.pedestal.as_mut().unwrap().side_material = Some(base);
    assert!(
        prepare_slab_edit(
            &session,
            session.revision(),
            actor(),
            receiving.feature,
            &rectangular
        )
        .unwrap_err()
        .message
        .contains("side material")
    );
}

#[test]
fn sketch_pedestal_saves_only_the_selected_closed_loop_and_preserves_exact_arcs() {
    use crate::{
        constraint_sketch::source::Source,
        sketch::{Datum, Geometry},
    };
    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    let (sketch, edits) = Source::create(Datum::Xy, "Circular pedestal layout").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Add horizontal sketch".into(),
            edits,
        })
        .unwrap();
    let (mut source, frame, _) = Source::read(session.document(), sketch).unwrap();
    let center = source.add_point([250., 150.]);
    let ring = source.add_circle(center, 475.);
    let extension = source.add_point([255., 160.]);
    let unrelated = source.add_line(center, extension);
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw pedestal shape and an unrelated reference line".into(),
            edits,
        })
        .unwrap();
    let mut definition = platform(base);
    definition.pedestal.as_mut().unwrap().footprint = Some(PedestalFootprint::Sketch {
        sketch,
        curves: vec![ring],
    });
    let pedestal = add_platform(&mut session, "Circular pedestal", &definition);
    let authored = read_slab(session.document(), pedestal.feature).unwrap();
    assert_eq!(authored, definition);
    assert!(
        session
            .document()
            .evaluation_dependencies(pedestal.feature)
            .unwrap()
            .contains(&sketch)
    );
    let planar = source.display_geometry().unwrap();
    let route =
        crate::model::resolve_pedestal_sketch_outline(sketch, &[ring], &planar, frame).unwrap();
    assert!(route.closed);
    assert_eq!(
        route.curves,
        [Geometry::Circle {
            id: ring,
            center: [250., 150.],
            radius_mm: 475.
        }]
    );
    assert!(
        crate::model::resolve_pedestal_sketch_outline(sketch, &[unrelated], &planar, frame)
            .unwrap_err()
            .to_string()
            .contains("pedestal outline")
    );
}

#[test]
fn a_linked_platform_controls_rise_and_rebuilds_after_retarget_delete_or_undo() {
    use crate::model::stairs_for_pedestal;
    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    let second_level = add_level(&mut session, "Offset foundation", 75.);
    let first_definition = platform(base);
    let mut second_definition = platform(second_level);
    second_definition.thickness = Some(length(600.));
    let first = add_platform(&mut session, "First pedestal", &first_definition);
    let second = add_platform(&mut session, "Second pedestal", &second_definition);
    let mut staircase = stair(base);
    staircase.risers = 3;
    staircase.to_pedestal = Some(first.feature);
    assert!(
        staircase.validate().is_err(),
        "A floor stairwell and pedestal are exclusive"
    );
    staircase.automatic_stairwell = false;
    let prepared = prepare(&session, &staircase);
    let feature = prepared.outputs[0].feature;
    let created = session.commit(prepared.prepared).unwrap();
    assert_eq!(levels(session.document()).count(), 2);
    assert!(created.rebuild_order.contains(&first.feature));
    assert!(created.rebuild_order.contains(&first.body));
    assert!(!created.rebuild_order.contains(&second.feature));
    let document = session.document();
    let order = document.topological_order().unwrap();
    let rank = |id| order.iter().position(|candidate| *candidate == id).unwrap();
    assert!(rank(feature) < rank(first.feature));
    let definition = read_stair(document, feature).unwrap();
    assert_eq!(definition.to_level, None);
    assert_eq!(definition.to_pedestal, Some(first.feature));
    let rise = |session: &Session| {
        let stair = read_stair(session.document(), feature).unwrap();
        resolve_stair(session.document(), session.parameters(), &stair)
            .unwrap()
            .check
            .rise_mm
    };
    assert_eq!(rise(&session), 450.);

    staircase.to_pedestal = Some(second.feature);
    let moved =
        prepare_stair_edit(&session, session.revision(), actor(), feature, &staircase).unwrap();
    let changed = session.commit(moved.prepared).unwrap();
    for receiver in [first.feature, first.body, second.feature, second.body] {
        assert!(changed.rebuild_order.contains(&receiver));
    }
    assert!(
        stairs_for_pedestal(session.document(), first.feature)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        stairs_for_pedestal(session.document(), second.feature).unwrap()[0].0,
        feature
    );
    assert_eq!(rise(&session), 675.);

    second_definition.thickness = Some(length(650.));
    let edited = prepare_slab_edit(
        &session,
        session.revision(),
        actor(),
        second.feature,
        &second_definition,
    )
    .unwrap();
    let height_changed = session.commit(edited.prepared).unwrap();
    assert!(height_changed.rebuild_order.contains(&feature));
    assert_eq!(rise(&session), 725.);

    let deletion = hierarchy::deletion_plan(&session, staircase.output.body).unwrap();
    assert_eq!(
        deletion.removed,
        BTreeSet::from([feature, staircase.output.body])
    );
    let removed = hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        Action::Delete {
            id: staircase.output.body,
        },
    )
    .unwrap();
    let changed = session.commit(removed.prepared).unwrap();
    assert!(changed.rebuild_order.contains(&second.feature));
    assert!(changed.rebuild_order.contains(&second.body));
    assert!(
        stairs_for_pedestal(session.document(), second.feature)
            .unwrap()
            .is_empty()
    );
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(rise(&session), 725.);
}

#[test]
fn attached_stairs_require_source_edits_instead_of_downstream_part_moves() {
    use crate::model::{BodyInput, NumericTransform, TransformRequest, prepare_transform};

    let mut session = session();
    let base = add_level(&mut session, "Ground", 0.);
    let upper = add_level(&mut session, "Upper floor", 3000.);
    let pedestal = add_platform(&mut session, "Platform", &platform(base));
    let transform = |body, producer| {
        TransformRequest::new(
            BodyInput { body, producer },
            NumericTransform {
                translation: [length(200.), length(0.), length(0.)],
                ..Default::default()
            },
        )
    };
    let mut existing = stair(base);
    existing.to_level = Some(upper);
    let initial = prepare(&session, &existing);
    let feature = initial.outputs[0].feature;
    session.commit(initial.prepared).unwrap();
    let moved = prepare_transform(
        &session,
        session.revision(),
        actor(),
        &transform(existing.output.body, feature),
    )
    .expect("Level stairs still support ordinary Part movement");
    session.commit(moved.prepared).unwrap();
    existing.to_level = None;
    existing.to_pedestal = Some(pedestal.feature);
    existing.automatic_stairwell = false;
    let err =
        prepare_stair_edit(&session, session.revision(), actor(), feature, &existing).unwrap_err();
    assert!(
        err.message
            .contains("Edit the stair to move it while it is attached to a pedestal")
    );

    let mut attached = existing;
    attached.output.body = EntityId::new();
    let created = prepare(&session, &attached);
    let feature = created.outputs[0].feature;
    session.commit(created.prepared).unwrap();
    let err = prepare_transform(
        &session,
        session.revision(),
        actor(),
        &transform(attached.output.body, feature),
    )
    .unwrap_err();
    assert!(
        err.message
            .contains("Edit the stair to move it while it is attached to a pedestal")
    );
    attached.start = [length(300.), length(200.)];
    let moved = prepare_stair_edit(&session, session.revision(), actor(), feature, &attached)
        .expect("Typed Stair editing updates the cut and moves the stair");
    assert!(
        session
            .commit(moved.prepared)
            .unwrap()
            .rebuild_order
            .contains(&pedestal.feature)
    );
}

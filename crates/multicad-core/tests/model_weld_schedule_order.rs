use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Entity, EntityData, EntityId, Link, Mutation},
    drawings::{WeldSide, WeldSymbol},
    materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::*,
    project_file::{self, FileLimits, ProjectFile},
};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn fixture() -> (Session, FrameRequest, [EntityId; 3]) {
    let mut session = Session::new(Document::new("Weld schedule").unwrap()).unwrap();
    let material = Entity::new(
        "Steel",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: material.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "SHS 30×30×2".into(),
            length_mm: 6000.,
            width_mm: 30.,
            height_mm: 30.,
            wall_mm: Some(2.),
            shape: ProfileShape::Rectangular,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "SHS 30×30×2")
    .unwrap();
    let stock_id = stock.id;
    session
        .commit(prepare_library(&session, 0, actor(), &[material, stock]).unwrap())
        .unwrap();

    let mut definition = FrameDefinition::new(FramePlane::xy());
    let [start, corner, end] = [[0., 0.], [180., 0.], [180., 180.]].map(|[u, v]| {
        definition.add_node(NodePosition::Absolute {
            u: length(u),
            v: length(v),
            w: None,
        })
    });
    let first = definition.add_member(start, corner);
    let second = definition.add_member(corner, end);
    definition.set_joint(JointOverride {
        node: corner,
        weld: true,
        ..Default::default()
    });
    let frame = FrameRequest {
        frame: EntityId::new(),
        name: "Frame".into(),
        definition,
        members: [first, second]
            .into_iter()
            .map(|member| FrameMemberRequest::new(member, "Frame rail", stock_id))
            .collect(),
    };
    let prepared = prepare_frame(&session, session.revision(), actor(), &frame).unwrap();
    session.commit(prepared.prepared).unwrap();
    let frame_weld = welds(session.document()).next().unwrap().id;

    let standalone_members = [
        ([0., 260., 0.], [180., 260., 0.]),
        ([180., 260., 0.], [180., 440., 0.]),
    ]
    .map(|(start, end)| {
        MemberRequest::new(
            "Standalone rail",
            MemberDefinition {
                output: BodyOutput {
                    body: EntityId::new(),
                },
                stock: stock_id,
                path: MemberPath::Points {
                    start: start.map(length),
                    end: end.map(length),
                },
                anchor: Default::default(),
                rotation: None,
                extend_start: None,
                extend_end: None,
            },
        )
    });
    let prepared = prepare_members(
        &session,
        session.revision(),
        actor(),
        &standalone_members,
        None,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let (connection, prepared) = prepare_connection(
        &session,
        session.revision(),
        actor(),
        "Standalone corner",
        &ConnectionDefinition {
            trim_to_stock: false,
            members: standalone_members.map(|request| request.body),
            kind: ConnectionKind::Miter,
            gap: None,
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let [left, right] = ["Left", "Right"].map(|mark| {
        let (weld, prepared) = prepare_weld(
            &session,
            session.revision(),
            actor(),
            &WeldDefinition {
                connection,
                mark: mark.into(),
                symbol: WeldSymbol::Fillet,
                side: WeldSide::Arrow,
                size: Some(length(4.)),
                length: None,
                all_around: false,
                field: false,
                process: String::new(),
                notes: "Shop weld".into(),
                frame_joint: None,
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        weld
    });
    (session, frame, [left, frame_weld, right])
}

fn save_order(session: &mut Session, ids: &[EntityId]) {
    let prepared = prepare_weld_schedule_order(session, session.revision(), actor(), ids).unwrap();
    session.commit(prepared).unwrap();
}

fn save_sequence(session: &mut Session, name: &str, ids: &[EntityId]) -> EntityId {
    let (id, prepared) = prepare_sequence(
        session,
        session.revision(),
        actor(),
        None,
        name,
        &SequenceDefinition {
            steps: ids
                .iter()
                .map(|&weld| SequenceStep {
                    weld,
                    note: "Let the corner cool".into(),
                })
                .collect(),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    id
}

fn order_entity(document: &Document) -> &Entity {
    document
        .entities()
        .find(|entity| {
            matches!(&entity.data, EntityData::Extension { definition, .. }
            if definition.type_id == WELD_SCHEDULE_ORDER_KIND)
        })
        .unwrap()
}

#[test]
fn schedule_order_round_trips_without_rewriting_named_sequences() {
    let (mut session, _, [left, frame_weld, right]) = fixture();
    let documents = session.document();
    assert_eq!(weld_schedule_order(documents).unwrap(), None);
    let first = save_sequence(&mut session, "Shop", &[left, right]);
    let second = save_sequence(&mut session, "Frame", &[frame_weld]);
    let old = session.document().clone();
    save_order(&mut session, &[right, left, frame_weld]);
    let id = order_entity(session.document()).id;
    let reordered = [frame_weld, left, right];
    save_order(&mut session, &reordered);
    let saved = session.document();
    assert_eq!(order_entity(saved).id, id);
    assert_eq!(
        order_entity(saved).references(),
        [
            Link::new(frame_weld, "step/0"),
            Link::new(left, "step/1"),
            Link::new(right, "step/2"),
        ]
    );
    for existing in [first, second, left, frame_weld, right] {
        assert_eq!(saved.get(existing), old.get(existing));
    }
    for invalid in [vec![left, left], vec![first], vec![EntityId::new()]] {
        assert!(
            prepare_weld_schedule_order(&session, session.revision(), actor(), &invalid).is_err()
        );
    }

    let bytes = |document: &Document| {
        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(document.clone()).unwrap(),
            &mut bytes,
            FileLimits::default(),
        )
        .unwrap();
        project_file::read(
            &mut bytes.as_slice(),
            FileLimits::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
    };
    let reopened = bytes(saved);
    assert!(
        reopened
            .capabilities()
            .contains(WELD_SCHEDULE_ORDER_CAPABILITY)
    );
    assert_eq!(&reopened.document, saved);
    assert_eq!(
        weld_schedule_order(&reopened.document).unwrap(),
        Some(reordered.into())
    );
    let old_with_missing_weld = reopened.document.edited(&[Mutation::Remove(left)]).unwrap();
    assert_eq!(
        weld_schedule_order(&bytes(&old_with_missing_weld).document).unwrap(),
        Some(vec![frame_weld, right])
    );
}

#[test]
fn deleting_standalone_or_frame_welds_prunes_their_order_and_keeps_other_notes() {
    let (mut session, mut frame, [left, frame_weld, right]) = fixture();
    let sequence = save_sequence(&mut session, "Steps", &[left, frame_weld, right]);
    save_order(&mut session, &[right, frame_weld, left]);
    let saved = session.document().clone();
    let prepared = prepare_weld_remove(&session, session.revision(), actor(), left).unwrap();
    session.commit(prepared).unwrap();
    assert_eq!(
        weld_schedule_order(session.document()).unwrap(),
        Some(vec![right, frame_weld])
    );
    assert_eq!(
        read_sequence(session.document(), sequence)
            .unwrap()
            .steps
            .len(),
        2
    );

    let assert_remaining = |document: &Document, expected| {
        assert!(document.get(frame_weld).is_none());
        assert_eq!(weld_schedule_order(document).unwrap(), Some(expected));
        let retained = read_sequence(document, sequence).unwrap().steps;
        let original = read_sequence(&saved, sequence).unwrap();
        assert_eq!(
            retained,
            original
                .steps
                .into_iter()
                .filter(|step| document.get(step.weld).is_some())
                .collect::<Vec<_>>()
        );
        assert_eq!(order_entity(document).id, order_entity(&saved).id);
    };
    frame.members.clear();
    let mut delete_member = frame.clone();
    let joint = read_weld(&saved, frame_weld).unwrap().frame_joint.unwrap();
    delete_member
        .definition
        .remove_member(joint.member)
        .unwrap();
    delete_member.definition.joints.clear();
    let prepared = prepare_frame(&session, session.revision(), actor(), &delete_member).unwrap();
    assert_remaining(prepared.prepared.document(), vec![right]);

    frame.definition.joints.clear();
    let prepared = prepare_frame(&session, session.revision(), actor(), &frame).unwrap();
    session.commit(prepared.prepared).unwrap();
    assert_remaining(session.document(), vec![right]);
    session.undo(session.revision(), actor()).unwrap();
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(session.document(), &saved);
}

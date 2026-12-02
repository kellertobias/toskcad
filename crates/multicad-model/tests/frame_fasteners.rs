//! CAD-442: item Line 8 frames get fasteners at their nodes. Where only
//! slot profiles meet, the node butts them (the longer member through) and
//! adds the existing universal end fastener recipe, or an angle bracket
//! where its footprint does not fit; neither fitting refuses the node.
//! These tests measure the native solids, the cut list and the document.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, ChainSegment, FrameDefinition, FrameFastener, FrameMemberRequest, FramePlane,
        FrameRequest, JointOverride, NodePosition, ProfileConnectionKind, angle, length,
    },
    project_file::{self, ProjectFile},
};
use multicad_model::{Compiler, MemberRecord, Model};
use std::collections::BTreeMap;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} != {b}");
}
fn compile(s: &Session) -> Model {
    Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
}
fn record<'a>(list: &'a [MemberRecord], name: &str) -> &'a MemberRecord {
    list.iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no member {name}"))
}
fn session() -> (Session, EntityId) {
    let mut s = Session::new(Document::new("Line 8 frame").unwrap()).unwrap();
    let aluminium = Entity::new(
        "Aluminium",
        EntityData::Material {
            density_kg_m3: Some(2700.),
            color_rgba: [160, 165, 170, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: aluminium.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "item 0.0.026.03".into(),
            length_mm: 6000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: None,
            shape: ProfileShape::ItemLine8_40x40,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "Line 8 40×40")
    .unwrap();
    let id = stock.id;
    s.commit(prepare_library(&s, 0, actor(), &[aluminium, stock]).unwrap())
        .unwrap();
    (s, id)
}
fn seg(l: f64, a: f64) -> ChainSegment {
    ChainSegment {
        length: length(l),
        angle: angle(a),
        rise: None,
    }
}
fn prepare(
    s: &Session,
    id: EntityId,
    definition: &FrameDefinition,
    new: &[(EntityId, &str, EntityId)],
) -> Result<Prepared, String> {
    model::prepare_frame(
        s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: id,
            name: "Frame".into(),
            definition: definition.clone(),
            members: new
                .iter()
                .map(|(m, name, stock)| FrameMemberRequest::new(*m, *name, *stock))
                .collect(),
        },
    )
    .map(|p| p.prepared)
    .map_err(|e| e.message)
}
fn commit(
    s: &mut Session,
    id: EntityId,
    definition: &FrameDefinition,
    new: &[(EntityId, &str, EntityId)],
) {
    let prepared = prepare(s, id, definition, new).unwrap();
    if let Err(e) = Compiler::default().compile(prepared.document(), s.revision() + 1) {
        let name = e
            .entity
            .and_then(|id| prepared.document().get(id))
            .map(|e| e.name.clone());
        panic!("{name:?}: {}", e.message);
    }
    s.commit(prepared).unwrap();
}
/// A closed 1000 × 600 rectangle of Line 8 on its centre lines.
fn rectangle(s: &mut Session, stock: EntityId) -> (EntityId, FrameDefinition) {
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = frame.add_node(NodePosition::Absolute {
        u: length(0.),
        v: length(0.),
        w: None,
    });
    let members = frame
        .add_chain(
            s.parameters(),
            start,
            &[seg(1000., 0.), seg(600., 90.), seg(1000., 180.)],
            true,
        )
        .unwrap();
    let names = ["Front", "Right", "Back", "Left"];
    let new: Vec<_> = members
        .iter()
        .zip(names)
        .map(|(m, n)| (*m, n, stock))
        .collect();
    let id = EntityId::new();
    commit(s, id, &frame, &new);
    (id, frame)
}
/// The frame's fastener connections by node, with their kinds.
fn fasteners(
    s: &Session,
    frame: EntityId,
) -> BTreeMap<EntityId, (EntityId, ProfileConnectionKind)> {
    model::frame_fastener_connections(s.document(), frame)
        .into_iter()
        .map(|((node, _), id)| {
            let kind = model::read_profile_connection_request(s.document(), id)
                .unwrap()
                .kind;
            (node, (id, kind))
        })
        .collect()
}
fn parts_named(s: &Session, prefix: &str) -> Vec<EntityId> {
    s.document()
        .entities()
        .filter(|e| matches!(e.data, EntityData::Part { .. }) && e.name.starts_with(prefix))
        .map(|e| e.id)
        .collect()
}
/// The bounds of a Part's native solid.
fn bounds(m: &Model, part: EntityId) -> ([f64; 3], [f64; 3]) {
    let b = m
        .solid(m.snapshot().bodies[&part])
        .unwrap()
        .bounds()
        .unwrap();
    (b.min, b.max)
}

#[test]
fn a_line_8_rectangle_butts_with_the_longer_member_through_and_a_universal_end_fastener_at_each_corner()
 {
    let (mut s, stock) = session();
    let (frame, definition) = rectangle(&mut s, stock);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 4, "only the four members are cut-list members");
    // The long members run through to cover the short ones' ends; the
    // short ones end square on the long ones' faces. Outside 1040 × 640.
    for (name, length) in [
        ("Front", 1040.),
        ("Back", 1040.),
        ("Right", 560.),
        ("Left", 560.),
    ] {
        let r = record(&list, name);
        assert!(r.issues.is_empty(), "{name}: {:?}", r.issues);
        near(r.length_mm, length);
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for r in &list {
        let (a, b) = bounds(&m, r.part);
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(b[k]);
        }
    }
    near(hi[0] - lo[0], 1040.);
    near(hi[1] - lo[1], 640.);
    // One universal end fastener per corner, from the existing recipe: two
    // fasteners, two screws and two nuts each, and two access bores in the
    // butting member.
    let found = fasteners(&s, frame);
    assert_eq!(found.len(), 4, "a fastener at every corner");
    for node in &definition.nodes {
        assert_eq!(found[&node.id].1, ProfileConnectionKind::UniversalEnd);
    }
    assert_eq!(parts_named(&s, "Line 8 universal fastener").len(), 8);
    assert_eq!(parts_named(&s, "Line 8 M8 screw").len(), 8);
    assert_eq!(parts_named(&s, "Line 8 M8 T-slot nut").len(), 8);
    for part in parts_named(&s, "Line 8") {
        let (a, b) = bounds(&m, part);
        assert!(
            b[0] > a[0] && b[1] > a[1] && b[2] > a[2],
            "a physical solid"
        );
    }
    // Each short member carries the access bores of both its ends, and its
    // native solid loses material at both.
    for name in ["Right", "Left"] {
        let part = record(&list, name).part;
        let Some(EntityData::Part { features, .. }) = s.document().get(part).map(|e| &e.data)
        else {
            panic!()
        };
        assert_eq!(features.len(), 3, "{name}: member plus two access bores");
    }
    // No weld records for slot profiles.
    assert_eq!(model::welds(s.document()).count(), 0);
    assert!(
        m.member_cut_list(s.document())
            .unwrap()
            .iter()
            .all(|r| r.ends.iter().all(|e| e.kind.is_none())),
        "no welded end cuts"
    );
    // The joint report shows each corner as a butt with its fastener.
    let report = model::frame_joint_report(s.document(), s.parameters(), frame).unwrap();
    assert_eq!(report.len(), 4);
    for joint in &report {
        assert!(joint.problem.is_none(), "{:?}", joint.problem);
        assert_eq!(joint.fasteners.len(), 1);
        assert_eq!(
            joint.fasteners[0].kind,
            Some(ProfileConnectionKind::UniversalEnd)
        );
    }
}

#[test]
fn a_removed_fastener_is_stored_survives_node_edits_and_the_stations_follow() {
    let (mut s, stock) = session();
    let (frame, mut definition) = rectangle(&mut s, stock);
    let corner = definition.nodes[2].id;
    definition.set_joint(JointOverride {
        node: corner,
        fastener: Some(FrameFastener::None),
        ..Default::default()
    });
    commit(&mut s, frame, &definition, &[]);
    let before = fasteners(&s, frame);
    assert_eq!(before.len(), 3);
    assert!(!before.contains_key(&corner));
    let report = model::frame_joint_report(s.document(), s.parameters(), frame).unwrap();
    let joint = report.iter().find(|j| j.node == corner).unwrap();
    assert!(joint.overridden);
    assert_eq!(joint.fasteners[0].kind, None);
    let m = compile(&s);
    let hardware: BTreeMap<EntityId, _> = parts_named(&s, "Line 8")
        .into_iter()
        .map(|p| (p, bounds(&m, p)))
        .collect();

    // Widen the rectangle: the far corners move 200 mm along +x.
    // The chain places each node from the previous one: pin the last one
    // where it is, then move the two far corners.
    let placed = definition.evaluate(s.parameters()).unwrap();
    for (node, dx) in [
        (definition.nodes[3].id, 0.),
        (definition.nodes[1].id, 200.),
        (corner, 200.),
    ] {
        let p = placed.nodes[&node];
        definition
            .set_node(
                node,
                NodePosition::Absolute {
                    u: length(p[0] + dx),
                    v: length(p[1]),
                    w: None,
                },
            )
            .unwrap();
    }
    commit(&mut s, frame, &definition, &[]);
    let after = fasteners(&s, frame);
    assert_eq!(after.len(), 3, "the removal survives the node edit");
    assert!(!after.contains_key(&corner));
    for (node, (id, _)) in &before {
        assert_eq!(after[node].0, *id, "connections keep their identity");
    }
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    near(record(&list, "Front").length_mm, 1240.);
    // Hardware at the moved corner follows it; the rest stays put.
    let moved = definition.nodes[1].id;
    let moved_connection = after[&moved].0;
    for (part, (a, b)) in &hardware {
        let (na, nb) = bounds(&m, *part);
        let owner = model::profile_connection_for(s.document(), *part).unwrap();
        let shift = if owner == moved_connection { 200. } else { 0. };
        near(na[0] - a[0], shift);
        near(nb[0] - b[0], shift);
        near(na[1], a[1]);
        near(nb[2], b[2]);
    }
}

#[test]
fn undo_redo_and_files_restore_the_fasteners_exactly() {
    let (mut s, stock) = session();
    let empty = s.document().clone();
    let (frame, _) = rectangle(&mut s, stock);
    let after = s.document().clone();
    s.undo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &empty);
    s.redo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &after);

    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(project.capabilities().contains(model::FRAME_CAPABILITY));
    assert!(
        project
            .capabilities()
            .contains(model::PROFILE_CONNECTION_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(&opened.document, s.document());
    let reopened = Compiler::default().compile(&opened.document, 0).unwrap();
    let list = reopened.member_cut_list(&opened.document).unwrap();
    near(record(&list, "Front").length_mm, 1040.);
    assert_eq!(
        model::frame_fastener_connections(&opened.document, frame).len(),
        4
    );
}

/// A rail with a short branch standing on it at `at` mm from its start.
fn tee(
    s: &mut Session,
    stock: EntityId,
    at: f64,
    branch: f64,
) -> (EntityId, FrameDefinition, EntityId) {
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let a = frame.add_node(NodePosition::Absolute {
        u: length(0.),
        v: length(0.),
        w: None,
    });
    let rail = frame
        .add_chain(s.parameters(), a, &[seg(800., 0.)], false)
        .unwrap()[0];
    let station = frame.add_station(rail, length(at), false).unwrap();
    let post = frame
        .add_chain(s.parameters(), station, &[seg(branch, 90.)], false)
        .unwrap()[0];
    let id = EntityId::new();
    let new = [(rail, "Rail", stock), (post, "Post", stock)];
    let prepared = prepare(s, id, &frame, &new).unwrap();
    s.commit(prepared).unwrap();
    (id, frame, station)
}

#[test]
fn a_tee_too_near_the_rail_end_for_the_t_slot_nuts_uses_an_angle_bracket() {
    let (mut s, stock) = session();
    // 15 mm from the rail end: the universal end fastener's nuts need 19.5.
    let (frame, _, station) = tee(&mut s, stock, 15., 300.);
    let found = fasteners(&s, frame);
    assert_eq!(found[&station].1, ProfileConnectionKind::AngleBracket);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    near(record(&list, "Rail").length_mm, 800.);
    near(record(&list, "Post").length_mm, 280.);
    assert_eq!(parts_named(&s, "Line 8 angle bracket").len(), 1);
    assert_eq!(parts_named(&s, "Line 8 M8 screw").len(), 2);
    // Away from the end the universal end fastener fits.
    let (mut s, stock) = session();
    let (frame, _, station) = tee(&mut s, stock, 400., 300.);
    assert_eq!(
        fasteners(&s, frame)[&station].1,
        ProfileConnectionKind::UniversalEnd
    );
    compile(&s);
}

#[test]
fn a_node_where_neither_fastener_fits_is_refused_with_the_reason() {
    let (mut s, stock) = session();
    // A 25 mm stub keeps 5 mm after its butt: too short for the access
    // bores and for the bracket's 20 mm screw station.
    let (frame, _, station) = tee(&mut s, stock, 400., 25.);
    assert!(fasteners(&s, frame).is_empty());
    let report = model::frame_joint_report(s.document(), s.parameters(), frame).unwrap();
    let problem = report
        .iter()
        .find(|j| j.node == station)
        .and_then(|j| j.problem.clone())
        .expect("the node is refused");
    assert!(
        problem.contains("Neither Line 8 fastener fits"),
        "{problem}"
    );
    assert!(problem.contains("access bores"), "{problem}");
    let error = Compiler::default()
        .compile(s.document(), s.revision())
        .err()
        .expect("the evaluator refuses the node")
        .message;
    assert!(error.contains("Neither Line 8 fastener fits"), "{error}");
}

#[test]
fn a_chosen_angle_bracket_replaces_the_universal_end_fastener_at_one_corner() {
    let (mut s, stock) = session();
    let (frame, mut definition) = rectangle(&mut s, stock);
    let corner = definition.nodes[0].id;
    let before = fasteners(&s, frame);
    definition.set_joint(JointOverride {
        node: corner,
        fastener: Some(FrameFastener::AngleBracket),
        ..Default::default()
    });
    commit(&mut s, frame, &definition, &[]);
    let after = fasteners(&s, frame);
    assert_eq!(after[&corner].1, ProfileConnectionKind::AngleBracket);
    for (node, (id, kind)) in &before {
        if *node != corner {
            assert_eq!(after[node], (*id, *kind), "other corners untouched");
        }
    }
    assert_eq!(parts_named(&s, "Line 8 angle bracket").len(), 1);
    assert_eq!(parts_named(&s, "Line 8 universal fastener").len(), 6);
    compile(&s);
    // Back to automatic: the universal end fastener returns.
    definition.set_joint(JointOverride {
        node: corner,
        ..Default::default()
    });
    commit(&mut s, frame, &definition, &[]);
    assert_eq!(
        fasteners(&s, frame)[&corner].1,
        ProfileConnectionKind::UniversalEnd
    );
    assert!(parts_named(&s, "Line 8 angle bracket").is_empty());
    compile(&s);
}

#[test]
fn frame_fasteners_are_changed_only_through_their_frame() {
    let (mut s, stock) = session();
    let (frame, _) = rectangle(&mut s, stock);
    let (_, id) = model::frame_fastener_connections(s.document(), frame)
        .into_iter()
        .next()
        .unwrap();
    let error = model::prepare_remove_profile_connection(&s, s.revision(), actor(), id)
        .unwrap_err()
        .message;
    assert!(error.contains("belongs to a frame node"), "{error}");
    let request = model::read_profile_connection_request(s.document(), id).unwrap();
    let error = model::prepare_profile_connection(&s, s.revision(), actor(), &request)
        .err()
        .unwrap()
        .message;
    assert!(error.contains("belongs to a frame node"), "{error}");
}

#[test]
fn removing_a_member_removes_its_fasteners_and_access_bores() {
    let (mut s, stock) = session();
    let (frame, mut definition) = rectangle(&mut s, stock);
    // Open the rectangle: remove Left, the short member closing it.
    let left = definition.members[3].id;
    definition.remove_member(left).unwrap();
    commit(&mut s, frame, &definition, &[]);
    assert_eq!(
        fasteners(&s, frame).len(),
        2,
        "the two corners Left closed have none"
    );
    assert_eq!(parts_named(&s, "Line 8 universal fastener").len(), 4);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    // Front and Back no longer cover Left: they end at their nodes there.
    near(record(&list, "Front").length_mm, 1020.);
    near(record(&list, "Right").length_mm, 560.);
}

/// The display triangles of each Line 8 member's native solid.
fn member_triangles(s: &Session, m: &Model) -> BTreeMap<String, usize> {
    m.member_cut_list(s.document())
        .unwrap()
        .iter()
        .map(|r| {
            let mesh = m
                .solid(m.snapshot().bodies[&r.part])
                .unwrap()
                .mesh(multicad_kernel::MeshOptions::default())
                .unwrap();
            (r.name.clone(), mesh.indices.len() / 3)
        })
        .collect()
}

#[test]
fn access_bores_across_the_width_and_the_height_mesh_alike_in_either_order() {
    // CAD-450: the same rectangle with its sections turned a quarter about
    // their axes moves every access bore from across the section's width
    // to across its height; drawing it the other way round bores each
    // member's ends in the opposite order.
    let mut counts = Vec::new();
    for roll in [0., 90.] {
        for turn in [90., -90.] {
            let (mut s, stock) = session();
            let mut frame = FrameDefinition::new(FramePlane::xy());
            let start = frame.add_node(NodePosition::Absolute {
                u: length(0.),
                v: length(0.),
                w: None,
            });
            let members = frame
                .add_chain(
                    s.parameters(),
                    start,
                    &[seg(1000., 0.), seg(600., turn), seg(1000., 180.)],
                    true,
                )
                .unwrap();
            for member in &mut frame.members {
                member.roll = Some(angle(roll));
            }
            let new: Vec<_> = members
                .iter()
                .zip(["Front", "Right", "Back", "Left"])
                .map(|(m, n)| (*m, n, stock))
                .collect();
            commit(&mut s, EntityId::new(), &frame, &new);
            assert_eq!(parts_named(&s, "Line 8 universal fastener").len(), 8);
            let triangles = member_triangles(&s, &compile(&s));
            counts.push(triangles);
        }
    }
    for name in ["Front", "Right", "Back", "Left"] {
        let each: Vec<usize> = counts.iter().map(|c| c[name]).collect();
        let (low, high) = (each.iter().min().unwrap(), each.iter().max().unwrap());
        assert!(
            *high as f64 <= 1.1 * *low as f64,
            "{name}: {each:?} triangles across the orientations and orders"
        );
    }
}

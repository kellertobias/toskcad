//! CAD-444: overlap and notch joints at frame nodes and as stored weldment
//! connections. Each joint builds exact geometry on the members' own Parts;
//! these tests measure the native solids and the cut list.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, ConnectionKind, FrameDefinition, FrameMemberRequest, FramePlane, FrameRequest,
        JointOverride, NodePosition, length,
    },
    project_file::{self, ProjectFile},
};
use multicad_model::{Compiler, MemberRecord, Model};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-6, "{a} != {b}");
}
fn rel(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-7 * b.abs().max(1.), "{a} != {b}");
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

struct Stocks {
    flat: EntityId,
    angle: EntityId,
    channel: EntityId,
    shs: EntityId,
}
fn stock(
    material: EntityId,
    name: &str,
    shape: ProfileShape,
    [w, h]: [f64; 2],
    wall: Option<f64>,
    web: Option<f64>,
) -> Entity {
    LibraryDefinition::Stock(Stock {
        material,
        specification: StockKind::Profile {
            designation: name.into(),
            length_mm: 6000.,
            width_mm: w,
            height_mm: h,
            wall_mm: wall,
            shape,
            section: None,
            corner_radius_mm: None,
            web_mm: web,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap()
}
fn session() -> (Session, Stocks) {
    let mut s = Session::new(Document::new("Frame joints").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let entities = vec![
        stock(
            steel.id,
            "Flat 40×8",
            ProfileShape::Rectangular,
            [40., 8.],
            None,
            None,
        ),
        stock(
            steel.id,
            "L 40×40×4",
            ProfileShape::Angle,
            [40., 40.],
            Some(4.),
            None,
        ),
        stock(
            steel.id,
            "UPE 100",
            ProfileShape::Channel,
            [55., 100.],
            Some(7.5),
            Some(4.5),
        ),
        stock(
            steel.id,
            "SHS 40×40×2",
            ProfileShape::Rectangular,
            [40., 40.],
            Some(2.),
            None,
        ),
    ];
    let ids: Vec<EntityId> = entities.iter().map(|e| e.id).collect();
    let mut all = vec![steel];
    all.extend(entities);
    s.commit(prepare_library(&s, 0, actor(), &all).unwrap())
        .unwrap();
    (
        s,
        Stocks {
            flat: ids[0],
            angle: ids[1],
            channel: ids[2],
            shs: ids[3],
        },
    )
}
fn point(frame: &mut FrameDefinition, u: f64, v: f64) -> EntityId {
    frame.add_node(NodePosition::Absolute {
        u: length(u),
        v: length(v),
        w: None,
    })
}
/// An L corner at the origin: "Long" along +x (500 mm) and "Short" along
/// +y (300 mm), both starting at the corner node.
struct Corner {
    frame: EntityId,
    definition: FrameDefinition,
    node: EntityId,
    long: EntityId,
    short: EntityId,
}
fn corner(kind: Option<ConnectionKind>) -> Corner {
    let mut definition = FrameDefinition::new(FramePlane::xy());
    let node = point(&mut definition, 0., 0.);
    let x = point(&mut definition, 500., 0.);
    let y = point(&mut definition, 0., 300.);
    let long = definition.add_member(node, x);
    let short = definition.add_member(node, y);
    if kind.is_some() {
        definition.set_joint(JointOverride {
            node,
            kind,
            ..Default::default()
        });
    }
    Corner {
        frame: EntityId::new(),
        definition,
        node,
        long,
        short,
    }
}
fn prepare(s: &Session, c: &Corner, stocks: [EntityId; 2], created: bool) -> Prepared {
    let members = if created {
        vec![]
    } else {
        vec![
            FrameMemberRequest::new(c.long, "Long", stocks[0]),
            FrameMemberRequest::new(c.short, "Short", stocks[1]),
        ]
    };
    model::prepare_frame(
        s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: c.frame,
            name: "Corner".into(),
            definition: c.definition.clone(),
            members,
        },
    )
    .unwrap()
    .prepared
}
/// Build the corner; the evaluator's refusal when it cannot be built.
fn build(s: &mut Session, c: &Corner, stocks: [EntityId; 2], created: bool) -> Result<(), String> {
    let prepared = prepare(s, c, stocks, created);
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .map_err(|e| e.message)?;
    s.commit(prepared).unwrap();
    Ok(())
}

#[test]
fn overlapping_flats_run_past_each_other_side_by_side_and_refuse_to_intersect() {
    let (mut s, st) = session();
    let mut c = corner(Some(ConnectionKind::Overlap));
    // Both flats centred in the plane intersect: refused, nothing changes.
    let before = s.document().clone();
    let message = build(&mut s, &c, [st.flat, st.flat], false).unwrap_err();
    assert!(message.contains("side by side"), "{message}");
    assert!(message.contains("share 8.000 mm"), "{message}");
    assert_eq!(s.document(), &before);

    // The short flat lies on top of the long one: each runs past the node
    // to the other's far side, square.
    c.definition.members[1].offset = Some([length(0.), length(8.)]);
    build(&mut s, &c, [st.flat, st.flat], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let long = record(&list, "Long");
    let short = record(&list, "Short");
    assert!(long.issues.is_empty(), "{:?}", long.issues);
    near(long.length_mm, 520.);
    near(short.length_mm, 320.);
    rel(long.volume_mm3, 40. * 8. * 520.);
    rel(short.volume_mm3, 40. * 8. * 320.);
    near(long.span_mm[0], -20.);
    near(short.span_mm[0], -20.);
    for r in [long, short] {
        assert_eq!(r.ends[0].kind, Some(ConnectionKind::Overlap), "{}", r.name);
        assert_eq!(r.ends[0].connection, Some(c.frame));
        assert!(r.ends[0].terminates);
        near(r.ends[0].angle_deg, 0.);
        assert_eq!(r.ends[1].kind, None);
    }
    // The flats touch on one face and share no material.
    let solid = |r: &MemberRecord| m.solid(m.snapshot().bodies[&r.part]).unwrap();
    let (a, b) = (
        solid(long).bounds().unwrap(),
        solid(short).bounds().unwrap(),
    );
    near(a.max[2], 4.);
    near(b.min[2], 4.);

    // The joint report names the overlap at the node.
    let report = model::frame_joint_report(s.document(), s.parameters(), c.frame).unwrap();
    let joint = report.iter().find(|j| j.node == c.node).unwrap();
    assert_eq!(joint.problem, None);
    assert_eq!(joint.pairs[0].kind, ConnectionKind::Overlap);

    // A weld gap does not apply to an overlap.
    c.definition.joints[0].gap = Some(length(2.));
    let message = build(&mut s, &c, [st.flat, st.flat], true).unwrap_err();
    assert!(message.contains("no weld gap"), "{message}");
}

#[test]
fn a_notched_angle_runs_on_with_its_outside_leg_and_the_partner_ends_inside_it() {
    let (mut s, st) = session();
    let c = corner(Some(ConnectionKind::Notch));
    build(&mut s, &c, [st.angle, st.angle], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let area = 40. * 4. + 36. * 4.;
    // Long (the notched member) has its section x along +y: its 4 mm leg
    // at y ∈ [−20, −16] runs on to the short angle's far side x = −20. Its
    // other leg is removed for x < 20 (the short angle's width).
    let long = record(&list, "Long");
    assert!(long.issues.is_empty(), "{:?}", long.issues);
    near(long.length_mm, 520.);
    rel(long.volume_mm3, area * 520. - 36. * 4. * 40.);
    assert_eq!(long.ends[0].kind, Some(ConnectionKind::Notch));
    assert!(!long.ends[0].terminates, "the notched angle runs on");
    // Short ends square on the inside face of that leg, y = −16.
    let short = record(&list, "Short");
    near(short.span_mm[0], -16.);
    near(short.length_mm, 316.);
    rel(short.volume_mm3, area * 316.);
    assert_eq!(short.ends[0].kind, Some(ConnectionKind::Notch));
    assert!(short.ends[0].terminates);
    // The two Parts share no material.
    let solid = |r: &MemberRecord| m.solid(m.snapshot().bodies[&r.part]).unwrap();
    let common = solid(long)
        .boolean(
            solid(short),
            multicad_kernel::BooleanOperation::Intersect,
            Default::default(),
        )
        .unwrap();
    assert!(
        common.map_or(0., |c| c.volume_mm3().unwrap()) < 1e-6,
        "the notched corner members do not intersect"
    );
}

#[test]
fn a_notched_channel_keeps_its_web_and_a_gap_clears_the_partner() {
    let (mut s, st) = session();
    let mut c = corner(Some(ConnectionKind::Notch));
    c.definition.joints[0].gap = Some(length(2.));
    build(&mut s, &c, [st.channel, st.channel], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let area = 55. * 100. - 50.5 * 85.;
    let flanges = 2. * 7.5 * 50.5;
    // The web y ∈ [−27.5, −23] runs on to x = −27.5; both flanges are
    // removed over the partner's 55 mm width plus the 2 mm gap.
    let long = record(&list, "Long");
    near(long.length_mm, 527.5);
    rel(long.volume_mm3, area * 527.5 - flanges * 57.);
    // The partner ends the gap short of the web's inside face.
    let short = record(&list, "Short");
    near(short.span_mm[0], -21.);
    rel(short.volume_mm3, area * 321.);
}

#[test]
fn notches_on_sections_without_an_outside_leg_are_refused_with_the_reason() {
    let (mut s, st) = session();
    let c = corner(Some(ConnectionKind::Notch));
    let before = s.document().clone();
    let message = build(&mut s, &c, [st.shs, st.shs], false).unwrap_err();
    assert!(message.contains("angle and channel members"), "{message}");
    // A channel whose web faces the partner cannot keep it outside: roll
    // the long channel half a turn and keep the short one a tube.
    let mut rolled = c;
    rolled.definition.members[0].roll = Some(model::angle(180.));
    let message = build(&mut s, &rolled, [st.channel, st.shs], false).unwrap_err();
    assert!(message.contains("web on the outside"), "{message}");
    assert_eq!(s.document(), &before);
}

#[test]
fn overlap_and_notch_joints_need_their_capability_in_files() {
    let (mut s, st) = session();
    let c = corner(Some(ConnectionKind::Notch));
    build(&mut s, &c, [st.angle, st.angle], false).unwrap();
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(model::JOINT_KINDS_CAPABILITY)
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
    assert_eq!(
        model::read_frame(&opened.document, c.frame).unwrap(),
        c.definition
    );
    let mut older = project_file::supported_capabilities();
    older.remove(model::JOINT_KINDS_CAPABILITY);
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());

    // Without an overlap or notch the capability is not required.
    let (mut s, st) = session();
    let c = corner(None);
    build(&mut s, &c, [st.shs, st.shs], false).unwrap();
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        !project
            .capabilities()
            .contains(model::JOINT_KINDS_CAPABILITY)
    );
}

//! CAD-439: frames drawn as lines. A `weldment.frame` holds nodes, members
//! and joint overrides; each member is a `weldment.member` feature with its
//! own Part; joints are derived at every node and built natively. These
//! tests measure the native solids and the cut list.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Request, Session},
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityData, EntityId, Mutation},
    materials::*,
    model::{
        self, ChainSegment, ConnectionKind, FrameCorner, FrameDefinition, FrameMemberRequest,
        FramePlane, FrameRequest, FrameSide, JointOverride, NodePosition, angle, length,
    },
    parameters::BoundExpression,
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
fn checked(s: &mut Session, prepared: Prepared) {
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    s.commit(prepared).unwrap();
}
/// The evaluator's refusal of a prepared change.
fn refused(s: &Session, prepared: &Prepared) -> String {
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .err()
        .expect("the change is refused")
        .message
}
fn record<'a>(list: &'a [MemberRecord], name: &str) -> &'a MemberRecord {
    list.iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no member {name}"))
}

struct Stocks {
    shs: EntityId,
    small: EntityId,
    chs: EntityId,
    big_chs: EntityId,
    channel: EntityId,
    chs_60_3_2: EntityId,
}
fn stock(material: EntityId, name: &str, shape: ProfileShape, w: f64, h: f64, wall: f64) -> Entity {
    LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification: StockKind::Profile {
            designation: name.into(),
            length_mm: 6000.,
            width_mm: w,
            height_mm: h,
            wall_mm: Some(wall),
            shape,
            section: None,
            corner_radius_mm: None,
            web_mm: (shape == ProfileShape::Channel).then_some(4.5),
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap()
}
fn session() -> (Session, Stocks) {
    let mut s = Session::new(Document::new("Frames").unwrap()).unwrap();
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
            "SHS 40×40×2",
            ProfileShape::Rectangular,
            40.,
            40.,
            2.,
        ),
        stock(
            steel.id,
            "SHS 30×30×2",
            ProfileShape::Rectangular,
            30.,
            30.,
            2.,
        ),
        stock(
            steel.id,
            "CHS 33.7×2.6",
            ProfileShape::Round,
            33.7,
            33.7,
            2.6,
        ),
        stock(steel.id, "CHS 60.3×3", ProfileShape::Round, 60.3, 60.3, 3.),
        stock(steel.id, "UPE 100", ProfileShape::Channel, 55., 100., 7.5),
        stock(
            steel.id,
            "CHS 60.3×3.2",
            ProfileShape::Round,
            60.3,
            60.3,
            3.2,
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
            shs: ids[0],
            small: ids[1],
            chs: ids[2],
            big_chs: ids[3],
            channel: ids[4],
            chs_60_3_2: ids[5],
        },
    )
}
fn seg(l: f64, a: f64) -> ChainSegment {
    ChainSegment {
        length: length(l),
        angle: angle(a),
        rise: None,
    }
}
fn origin(frame: &mut FrameDefinition, u: f64, v: f64) -> EntityId {
    frame.add_node(NodePosition::Absolute {
        u: length(u),
        v: length(v),
        w: None,
    })
}
/// Commit a frame (new or edited), giving every new member `stock` and a
/// name from `names` in order.
fn commit_frame(
    s: &mut Session,
    id: EntityId,
    definition: &FrameDefinition,
    new: &[(EntityId, &str, EntityId)],
) {
    let prepared = prepare(s, id, definition, new);
    checked(s, prepared);
}
fn prepare(
    s: &Session,
    id: EntityId,
    definition: &FrameDefinition,
    new: &[(EntityId, &str, EntityId)],
) -> Prepared {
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
    .unwrap()
    .prepared
}
/// A closed 1000 × 600 rectangle of `stock` drawn from the origin by
/// lengths and angles, side = inner.
fn rectangle(s: &mut Session, stock: EntityId, width: Dimension) -> (EntityId, FrameDefinition) {
    let mut frame = FrameDefinition::new(FramePlane::xy());
    frame.side = FrameSide::Inner;
    let start = origin(&mut frame, 0., 0.);
    let members = frame
        .add_chain(
            s.parameters(),
            start,
            &[
                ChainSegment {
                    length: width.clone(),
                    angle: angle(0.),
                    rise: None,
                },
                seg(600., 90.),
                ChainSegment {
                    length: width,
                    angle: angle(180.),
                    rise: None,
                },
            ],
            true,
        )
        .unwrap();
    assert_eq!(members.len(), 4);
    let names = ["Front", "Right", "Back", "Left"];
    let new: Vec<_> = members
        .iter()
        .zip(names)
        .map(|(m, n)| (*m, n, stock))
        .collect();
    let id = EntityId::new();
    commit_frame(s, id, &frame, &new);
    (id, frame)
}
fn shs_area() -> f64 {
    1600. - 36. * 36.
}

#[test]
fn a_closed_inner_rectangle_is_exactly_1000_by_600_outside_with_four_mitres() {
    let (mut s, st) = session();
    let (frame, _) = rectangle(&mut s, st.shs, length(1000.));
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 4, "four member Parts");
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for r in &list {
        assert!(r.issues.is_empty(), "{}: {:?}", r.name, r.issues);
        let b = m
            .solid(m.snapshot().bodies[&r.part])
            .unwrap()
            .bounds()
            .unwrap();
        for k in 0..3 {
            lo[k] = lo[k].min(b.min[k]);
            hi[k] = hi[k].max(b.max[k]);
        }
        let nominal = if ["Front", "Back"].contains(&r.name.as_str()) {
            1000.
        } else {
            600.
        };
        near(r.length_mm, nominal);
        for end in &r.ends {
            assert_eq!(end.kind, Some(ConnectionKind::Miter), "{}", r.name);
            assert_eq!(end.connection, Some(frame));
            near(end.angle_deg, 45.);
            // Long points on the outer face: the section width runs inward.
            assert_eq!(end.long_point.unwrap().face, "-x", "{}", r.name);
        }
        // A 45° mitre at each end: area × length at the section centroid.
        rel(r.volume_mm3, shs_area() * (nominal - 40.));
        rel(r.mass_kg.unwrap(), r.volume_mm3 * 1e-9 * 7850.);
    }
    near(lo[0], 0.);
    near(lo[1], 0.);
    near(hi[0], 1000.);
    near(hi[1], 600.);
    near(hi[2] - lo[2], 40.);
}

#[test]
fn a_parameter_drives_a_polar_length_keeping_member_ids_with_undo_and_redo() {
    let (mut s, st) = session();
    let parameter = Entity::new(
        "width",
        EntityData::Parameter {
            expression: "1000".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    let parameter_id = parameter.id;
    let p = s
        .prepare(Request {
            expected_revision: s.revision(),
            actor: actor(),
            label: "Add width".into(),
            edits: vec![Mutation::Insert(parameter)],
        })
        .unwrap();
    s.commit(p).unwrap();
    let width = Dimension::Expression {
        expression: BoundExpression::bind(s.document(), "=$width", "mm", None).unwrap(),
    };
    let (frame, _) = rectangle(&mut s, st.shs, width);
    let ids = |s: &Session| {
        let mut v = model::frame_member_features(s.document(), frame);
        v.sort();
        v.into_iter()
            .map(|(m, f)| {
                (
                    m,
                    f,
                    model::read_member(s.document(), f).unwrap().output.body,
                )
            })
            .collect::<Vec<_>>()
    };
    let before_ids = ids(&s);
    let before = s.document().clone();
    let mut p = s.document().get(parameter_id).unwrap().clone();
    let EntityData::Parameter { expression, .. } = &mut p.data else {
        unreachable!()
    };
    *expression = "1200".into();
    let prepared = s
        .prepare(Request {
            expected_revision: s.revision(),
            actor: actor(),
            label: "Edit width".into(),
            edits: vec![Mutation::Replace(p)],
        })
        .unwrap();
    checked(&mut s, prepared);
    let after = s.document().clone();
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    near(record(&list, "Front").length_mm, 1200.);
    near(record(&list, "Back").length_mm, 1200.);
    near(record(&list, "Right").length_mm, 600.);
    assert_eq!(ids(&s), before_ids, "member feature and Part ids are kept");
    s.undo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &before);
    near(
        record(&compile(&s).member_cut_list(s.document()).unwrap(), "Front").length_mm,
        1000.,
    );
    s.redo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &after);
}

/// An L corner of two members drawn from one node.
fn corner(
    s: &mut Session,
    a: EntityId,
    b: EntityId,
) -> (EntityId, FrameDefinition, EntityId, [EntityId; 2]) {
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = origin(&mut frame, 0., 0.);
    let first = frame
        .add_chain(
            s.parameters(),
            start,
            &[seg(800., 0.), seg(500., 90.)],
            false,
        )
        .unwrap();
    let node = frame.member(first[0]).unwrap().end;
    let id = EntityId::new();
    commit_frame(s, id, &frame, &[(first[0], "A", a), (first[1], "B", b)]);
    (id, frame, node, [first[0], first[1]])
}

#[test]
fn defaults_cope_round_branches_butt_smaller_ends_and_overrides_persist() {
    // A round branch onto a larger round tube is coped, the larger tube
    // running through, here as a T (the L corner is measured in
    // `a_round_l_corner_copes_the_smaller_tube_onto_the_larger_extended_past_the_node`).
    let (mut s, st) = session();
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = origin(&mut frame, 0., 0.);
    let rail = frame
        .add_chain(s.parameters(), start, &[seg(800., 0.)], false)
        .unwrap()[0];
    let station = frame.add_station(rail, length(400.), false).unwrap();
    let branch = frame
        .add_chain(s.parameters(), station, &[seg(500., 90.)], false)
        .unwrap()[0];
    commit_frame(
        &mut s,
        EntityId::new(),
        &frame,
        &[(rail, "A", st.big_chs), (branch, "B", st.chs)],
    );
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    let (a, b) = (record(&list, "A"), record(&list, "B"));
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Cope));
    assert_eq!(b.ends[0].partner, Some(a.part));
    assert!(
        a.ends.iter().all(|e| e.kind.is_none()),
        "the larger tube runs through"
    );
    assert!(b.issues.is_empty() && a.issues.is_empty());

    // A 30×30 end on a 40×40 is butted with the 40×40 through.
    let (mut s, st) = session();
    let (frame, mut definition, node, [ma, mb]) = corner(&mut s, st.shs, st.small);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    let (a, b) = (record(&list, "A"), record(&list, "B"));
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Butt));
    assert!(b.ends[0].terminates);
    assert_eq!(a.ends[1].kind, Some(ConnectionKind::Butt));
    assert!(!a.ends[1].terminates, "the 40×40 runs through");
    near(b.length_mm, 500. - 20.);
    near(a.length_mm, 800. + 15.);

    // Override: the 30×30 runs through. It is stored and survives an edit.
    definition.set_joint(JointOverride {
        node,
        through: Some(mb),
        ..Default::default()
    });
    commit_frame(&mut s, frame, &definition, &[]);
    let tail = definition.member(mb).unwrap().end;
    definition
        .set_node(
            tail,
            NodePosition::Polar {
                from: node,
                length: length(650.),
                angle: angle(90.),
                rise: None,
            },
        )
        .unwrap();
    commit_frame(&mut s, frame, &definition, &[]);
    let stored = model::read_frame(s.document(), frame).unwrap();
    assert_eq!(stored.joint(node).unwrap().through, Some(mb));
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    let (a, b) = (record(&list, "A"), record(&list, "B"));
    assert!(a.ends[1].terminates && !b.ends[0].terminates);
    near(b.length_mm, 650. + 20.);
    near(a.length_mm, 800. - 15.);

    // Deleting the through member reports the stale override, never
    // replacing it with an automatic joint.
    definition.remove_member(mb).unwrap();
    let prepared = prepare(&s, frame, &definition, &[]);
    let message = refused(&s, &prepared);
    assert!(message.contains("joint override"), "{message}");
    let _ = ma;
}

/// Closed-form volume of a round tube of radii `[inner, outer]` coped
/// square onto an envelope cylinder of radius `rc`, `length` from the axes'
/// meeting point to its square far end: each generator at radius `rho` and
/// angle `theta` starts at `sqrt(rc^2 - rho^2 sin^2 theta)`.
fn square_cope_volume([inner, outer]: [f64; 2], rc: f64, length: f64) -> f64 {
    use multicad_precision::PortableMath as _;
    let nodes = 1 << 12;
    // int rho sqrt(rc^2 - s^2 rho^2) drho from inner to outer.
    let radial = |s: f64| {
        let (a, b) = (
            rc * rc - s * s * inner * inner,
            rc * rc - s * s * outer * outer,
        );
        (outer * outer - inner * inner) * (a + (a * b).sqrt() + b) / (3. * (a.sqrt() + b.sqrt()))
    };
    let saddle = (0..nodes)
        .map(|k| radial((std::f64::consts::TAU * k as f64 / nodes as f64).portable_sin()))
        .sum::<f64>()
        * std::f64::consts::TAU
        / nodes as f64;
    std::f64::consts::PI * length * (outer * outer - inner * inner) - saddle
}

#[test]
fn a_round_l_corner_copes_the_smaller_tube_onto_the_larger_extended_past_the_node() {
    // CAD-448: CHS 33.7×2.6 ending on CHS 60.3×3.2 at an L corner. The
    // smaller tube is coped (§5.4 rule 4), and the larger runs on past the
    // node by the branch radius so the whole saddle sits on it.
    let (mut s, st) = session();
    let (frame, _, _, _) = corner(&mut s, st.chs_60_3_2, st.chs);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let (a, b) = (record(&list, "A"), record(&list, "B"));
    let (r, ri) = (33.7 / 2., 33.7 / 2. - 2.6);
    let (rc, rci) = (60.3 / 2., 60.3 / 2. - 3.2);
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Cope));
    assert_eq!(b.ends[0].partner, Some(a.part));
    assert!(b.ends[0].terminates);
    near(b.ends[0].angle_deg, 90.);
    assert_eq!(a.ends[1].kind, Some(ConnectionKind::Cope));
    assert!(!a.ends[1].terminates, "the larger tube runs through");
    assert!(a.issues.is_empty() && b.issues.is_empty());
    // The receiver: open, square, and longer by the branch radius.
    near(a.length_mm, 800. + r);
    rel(
        a.volume_mm3,
        std::f64::consts::PI * (rc * rc - rci * rci) * (800. + r),
    );
    // The branch: one closed solid whose volume is the closed form.
    let solid = |part| m.solid(m.snapshot().bodies[&part]).unwrap();
    let branch = solid(b.part);
    assert_eq!(branch.solid_count().unwrap(), 1);
    rel(b.volume_mm3, square_cope_volume([ri, r], rc, 500.));
    rel(branch.volume_mm3().unwrap(), b.volume_mm3);
    // The saddle profile: it reaches down the receiver's sides to
    // sqrt(Rc^2 - r^2) and spans the branch diameter around the node.
    let bounds = branch.bounds().unwrap();
    near(bounds.min[1], (rc * rc - r * r).sqrt());
    near(bounds.max[1], 500.);
    near(bounds.min[0], 800. - r);
    near(bounds.max[0], 800. + r);
    near(bounds.max[0], solid(a.part).bounds().unwrap().max[0]);
    let role = format!("connection.{frame}.cope");
    assert!(
        m.snapshot().shapes[&m.snapshot().bodies[&b.part]]
            .topology
            .elements
            .iter()
            .any(|e| e.origins.iter().any(|o| o.role == role)),
        "the saddle face is named {role}"
    );
    // Nothing of the branch is left inside the receiving tube.
    let overlap = branch
        .boolean(
            solid(a.part),
            multicad_kernel::BooleanOperation::Intersect,
            Default::default(),
        )
        .unwrap();
    assert!(overlap.is_none_or(|s| s.volume_mm3().unwrap() < 1e-6));
}

#[test]
fn a_gap_on_one_mitre_shortens_both_members_by_their_share() {
    let (mut s, st) = session();
    let (frame, mut definition) = rectangle(&mut s, st.shs, length(1000.));
    // The corner where Front meets Right.
    let front = definition.members[0].clone();
    definition.set_joint(JointOverride {
        node: front.end,
        gap: Some(length(2.)),
        ..Default::default()
    });
    commit_frame(&mut s, frame, &definition, &[]);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    // Each cut moves back 1 mm square to the mitre plane: √2 mm along a
    // member at 45°, measured at the long point.
    let share = std::f64::consts::SQRT_2;
    near(record(&list, "Front").length_mm, 1000. - share);
    near(record(&list, "Right").length_mm, 600. - share);
    near(record(&list, "Back").length_mm, 1000.);
    near(record(&list, "Left").length_mm, 600.);
}

#[test]
fn stations_make_t_and_x_joints_and_a_straight_chain_stays_one_member() {
    let (mut s, st) = session();
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = origin(&mut frame, 0., 0.);
    // Two collinear segments: one member.
    let rail = frame
        .add_chain(
            s.parameters(),
            start,
            &[seg(600., 0.), seg(400., 0.)],
            false,
        )
        .unwrap();
    assert_eq!(rail.len(), 1, "a straight chain stays one member");
    let rail = rail[0];
    // A T at 300 mm and an X at 700 mm.
    let t = frame.add_station(rail, length(300.), false).unwrap();
    let x = frame.add_station(rail, length(700.), false).unwrap();
    let branch = frame
        .add_chain(s.parameters(), t, &[seg(500., 90.)], false)
        .unwrap()[0];
    let up = frame
        .add_chain(s.parameters(), x, &[seg(500., 90.)], false)
        .unwrap()[0];
    let down = frame
        .add_chain(s.parameters(), x, &[seg(500., 270.)], false)
        .unwrap()[0];
    let id = EntityId::new();
    commit_frame(
        &mut s,
        id,
        &frame,
        &[
            (rail, "Rail", st.shs),
            (branch, "Branch", st.small),
            (up, "Up", st.small),
            (down, "Down", st.small),
        ],
    );
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 4);
    let rail_r = record(&list, "Rail");
    near(rail_r.length_mm, 1000.);
    assert!(
        rail_r.ends.iter().all(|e| e.kind.is_none()),
        "the rail runs through"
    );
    rel(rail_r.volume_mm3, shs_area() * 1000.);
    for name in ["Branch", "Up", "Down"] {
        let r = record(&list, name);
        assert_eq!(r.ends[0].kind, Some(ConnectionKind::Butt), "{name}");
        assert_eq!(r.ends[0].partner, Some(rail_r.part));
        near(r.length_mm, 500. - 20.);
        rel(r.volume_mm3, (900. - 26. * 26.) * 480.);
    }
}

#[test]
fn a_table_frame_puts_legs_through_its_rectangle_corners() {
    let (mut s, st) = session();
    let (frame, mut definition) = rectangle(&mut s, st.shs, length(1000.));
    let corners: Vec<EntityId> = definition.members.iter().map(|m| m.start).collect();
    let mut new = vec![];
    for (i, corner) in corners.iter().enumerate() {
        let leg = definition
            .add_chain(
                s.parameters(),
                *corner,
                &[ChainSegment {
                    length: length(0.),
                    angle: angle(0.),
                    rise: Some(length(-700.)),
                }],
                false,
            )
            .unwrap()[0];
        new.push((leg, ["Leg 1", "Leg 2", "Leg 3", "Leg 4"][i], st.shs));
    }
    commit_frame(&mut s, frame, &definition, &new);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 8, "eight separate Parts");
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for r in &list {
        assert!(r.issues.is_empty(), "{}: {:?}", r.name, r.issues);
        let b = m
            .solid(m.snapshot().bodies[&r.part])
            .unwrap()
            .bounds()
            .unwrap();
        for k in 0..2 {
            lo[k] = lo[k].min(b.min[k]);
            hi[k] = hi[k].max(b.max[k]);
        }
    }
    // The outside stays exactly 1000 × 600.
    near(lo[0], 0.);
    near(lo[1], 0.);
    near(hi[0], 1000.);
    near(hi[1], 600.);
    for i in 1..=4 {
        let leg = record(&list, &format!("Leg {i}"));
        // The leg runs through to the top of the rails: 700 mm plus the
        // 20 mm of rail above the frame plane, both ends square.
        near(leg.length_mm, 720.);
        assert!(leg.ends.iter().all(|e| e.angle_deg.abs() < 1e-9));
        assert!(!leg.ends[0].terminates);
        rel(leg.volume_mm3, shs_area() * 720.);
    }
    for (name, span) in [
        ("Front", 1000.),
        ("Right", 600.),
        ("Back", 1000.),
        ("Left", 600.),
    ] {
        let r = record(&list, name);
        // Each rail butts square onto the two legs at its ends.
        for end in &r.ends {
            assert_eq!(end.kind, Some(ConnectionKind::Butt), "{name}");
            assert!(end.terminates);
        }
        near(r.length_mm, span - 80.);
        rel(r.volume_mm3, shs_area() * (span - 80.));
    }
}

/// The 1000 × 600 inner rectangle with four 700 mm legs down from its
/// corners; returns the frame, its definition and the corner nodes.
fn table(s: &mut Session, stock: EntityId) -> (EntityId, FrameDefinition, Vec<EntityId>) {
    let (frame, mut definition) = rectangle(s, stock, length(1000.));
    let corners: Vec<EntityId> = definition.members.iter().map(|m| m.start).collect();
    let mut new = vec![];
    for (i, corner) in corners.iter().enumerate() {
        let leg = definition
            .add_chain(
                s.parameters(),
                *corner,
                &[ChainSegment {
                    length: length(0.),
                    angle: angle(0.),
                    rise: Some(length(-700.)),
                }],
                false,
            )
            .unwrap()[0];
        new.push((leg, ["Leg 1", "Leg 2", "Leg 3", "Leg 4"][i], stock));
    }
    commit_frame(s, frame, &definition, &new);
    (frame, definition, corners)
}
fn set_corners(definition: &mut FrameDefinition, corners: &[EntityId], corner: FrameCorner) {
    for node in corners {
        definition.set_joint(JointOverride {
            node: *node,
            corner: Some(corner),
            ..Default::default()
        });
    }
}
/// The bounds of every Part of the model, by name.
fn bounds(m: &Model, list: &[MemberRecord]) -> Vec<(String, [f64; 3], [f64; 3])> {
    list.iter()
        .map(|r| {
            let b = m
                .solid(m.snapshot().bodies[&r.part])
                .unwrap()
                .bounds()
                .unwrap();
            (r.name.clone(), b.min, b.max)
        })
        .collect()
}
/// The volume a rail of the inner SHS 40×40×2 loses at one end cut back to
/// u = max(v, c) across its section, v the distance from the outer face:
/// the integral of the section's width at v times max(v, c).
fn rail_end_loss(c: f64) -> f64 {
    let steps = 400_000;
    let h = 40. / f64::from(steps);
    (0..steps)
        .map(|i| {
            let v = (f64::from(i) + 0.5) * h;
            let width = if !(2. ..=38.).contains(&v) { 40. } else { 4. };
            width * v.max(c) * h
        })
        .sum()
}

#[test]
fn each_leg_corner_construction_builds_as_a_joint_override() {
    let (mut s, st) = session();
    let (frame, mut definition, corners) = table(&mut s, st.shs);

    // Leg through, chosen explicitly, builds exactly the automatic corner.
    let automatic = compile(&s).member_cut_list(s.document()).unwrap();
    set_corners(&mut definition, &corners, FrameCorner::LegThrough);
    commit_frame(&mut s, frame, &definition, &[]);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    for r in &automatic {
        let same = record(&list, &r.name);
        near(same.length_mm, r.length_mm);
        rel(same.volume_mm3, r.volume_mm3);
    }
    near(record(&list, "Leg 1").length_mm, 720.);

    // Rails mitred, leg below: the rails mitre exactly as the plain
    // rectangle; each leg butts square onto the underside of a rail, 20 mm
    // below the frame plane, and stays inside its corner.
    set_corners(&mut definition, &corners, FrameCorner::MitreOnLeg);
    commit_frame(&mut s, frame, &definition, &[]);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 8);
    for (name, span) in [
        ("Front", 1000.),
        ("Right", 600.),
        ("Back", 1000.),
        ("Left", 600.),
    ] {
        let r = record(&list, name);
        assert!(r.issues.is_empty(), "{name}: {:?}", r.issues);
        for end in &r.ends {
            assert_eq!(end.kind, Some(ConnectionKind::Miter), "{name}");
            near(end.angle_deg, 45.);
        }
        near(r.length_mm, span);
        rel(r.volume_mm3, shs_area() * (span - 40.));
    }
    for i in 1..=4 {
        let leg = record(&list, &format!("Leg {i}"));
        assert!(leg.issues.is_empty(), "{:?}", leg.issues);
        near(leg.length_mm, 680.);
        assert!(
            leg.ends
                .iter()
                .all(|e| e.angle_deg.abs() < 1e-9 && e.terminates)
        );
        assert_eq!(leg.ends[0].kind, Some(ConnectionKind::Butt));
        rel(leg.volume_mm3, shs_area() * 680.);
    }
    let boxes = bounds(&m, &list);
    let (_, lo, hi) = boxes.iter().find(|(n, ..)| n == "Leg 1").unwrap();
    near(lo[0], 0.);
    near(lo[1], 0.);
    near(hi[0], 40.);
    near(hi[1], 40.);
    near(hi[2], -20.);
    near(lo[2], -700.);
    let lo_all = |k: usize| boxes.iter().map(|b| b.1[k]).fold(f64::INFINITY, f64::min);
    let hi_all = |k: usize| {
        boxes
            .iter()
            .map(|b| b.2[k])
            .fold(f64::NEG_INFINITY, f64::max)
    };
    near(lo_all(0), 0.);
    near(lo_all(1), 0.);
    near(hi_all(0), 1000.);
    near(hi_all(1), 600.);

    // Rails mitred, leg outside: each leg is centred on its node and runs to
    // the top of the rails; the rails mitre and are cut back to the leg
    // faces, so the legs stand 20 mm outside the 1000 × 600 rectangle.
    set_corners(&mut definition, &corners, FrameCorner::MitreAroundLeg);
    commit_frame(&mut s, frame, &definition, &[]);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    assert_eq!(list.len(), 8);
    let boxes = bounds(&m, &list);
    for i in 1..=4 {
        let leg = record(&list, &format!("Leg {i}"));
        assert!(leg.issues.is_empty(), "{:?}", leg.issues);
        near(leg.length_mm, 720.);
        assert!(leg.ends.iter().all(|e| e.angle_deg.abs() < 1e-9));
        rel(leg.volume_mm3, shs_area() * 720.);
    }
    let (_, lo, hi) = boxes.iter().find(|(n, ..)| n == "Leg 1").unwrap();
    for k in 0..2 {
        near(lo[k], -20.);
        near(hi[k], 20.);
    }
    near(hi[2], 20.);
    near(lo[2], -700.);
    for (name, span) in [
        ("Front", 1000.),
        ("Right", 600.),
        ("Back", 1000.),
        ("Left", 600.),
    ] {
        let r = record(&list, name);
        assert!(r.issues.is_empty(), "{name}: {:?}", r.issues);
        // Mitre and leg-face cut together: 304 × span less the material
        // behind u = max(v, 20) at both ends.
        let expected = shs_area() * span - 2. * rail_end_loss(20.);
        assert!(
            (r.volume_mm3 - expected).abs() <= 1e-6 * expected,
            "{name}: {} != {expected}",
            r.volume_mm3
        );
        let (_, lo, hi) = boxes.iter().find(|(n, ..)| n == name).unwrap();
        // The rail starts at the leg face, 20 mm in from the node.
        let along = if span == 1000. { 0 } else { 1 };
        near(lo[along], 20.);
        near(hi[along], span - 20.);
    }
    near(
        boxes.iter().map(|b| b.1[0]).fold(f64::INFINITY, f64::min),
        -20.,
    );
    near(
        boxes
            .iter()
            .map(|b| b.2[0])
            .fold(f64::NEG_INFINITY, f64::max),
        1020.,
    );
    near(
        boxes
            .iter()
            .map(|b| b.2[1])
            .fold(f64::NEG_INFINITY, f64::max),
        620.,
    );

    // Clearing the choice returns to the automatic corner.
    definition.joints.clear();
    commit_frame(&mut s, frame, &definition, &[]);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    near(record(&list, "Leg 1").length_mm, 720.);
    near(record(&list, "Front").length_mm, 920.);
}

#[test]
fn a_corner_construction_off_a_leg_corner_or_with_a_kind_is_refused() {
    let (mut s, st) = session();
    let (frame, mut definition) = rectangle(&mut s, st.shs, length(1000.));
    let node = definition.members[0].end;
    definition.set_joint(JointOverride {
        node,
        corner: Some(FrameCorner::MitreOnLeg),
        ..Default::default()
    });
    let message = refused(&s, &prepare(&s, frame, &definition, &[]));
    assert!(message.contains("no longer a leg corner"), "{message}");

    let (frame, mut definition, corners) = table(&mut s, st.shs);
    definition.set_joint(JointOverride {
        node: corners[0],
        corner: Some(FrameCorner::MitreOnLeg),
        kind: Some(ConnectionKind::Butt),
        ..Default::default()
    });
    let message = refused(&s, &prepare(&s, frame, &definition, &[]));
    assert!(message.contains("cannot be combined"), "{message}");
}

#[test]
fn joints_a_section_or_angle_cannot_take_are_refused_at_the_node() {
    // Members meeting at 10°: refused with the reason.
    let (mut s, st) = session();
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = origin(&mut frame, 0., 0.);
    let members = frame
        .add_chain(
            s.parameters(),
            start,
            &[seg(500., 0.), seg(500., 170.)],
            false,
        )
        .unwrap();
    let new: Vec<_> = members.iter().map(|m| (*m, "Bar", st.shs)).collect();
    let new = [(new[0].0, "Bar 1", st.shs), (new[1].0, "Bar 2", st.shs)];
    let prepared = prepare(&s, EntityId::new(), &frame, &new);
    let message = refused(&s, &prepared);
    assert!(message.contains("at least 15°"), "{message}");
    assert!(message.contains("frame node"), "{message}");

    // A tube branch into a channel's open side (CAD-444): coped to the
    // channel's outside, reaching its web's inside face at y = −23.
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let start = origin(&mut frame, 0., 0.);
    let rail = frame
        .add_chain(s.parameters(), start, &[seg(1000., 0.)], false)
        .unwrap()[0];
    let station = frame.add_station(rail, length(500.), false).unwrap();
    let branch = frame
        .add_chain(s.parameters(), station, &[seg(400., 90.)], false)
        .unwrap()[0];
    let prepared = prepare(
        &s,
        EntityId::new(),
        &frame,
        &[(rail, "Channel", st.channel), (branch, "Post", st.shs)],
    );
    let built = Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    let list = built.member_cut_list(prepared.document()).unwrap();
    let post = record(&list, "Post");
    assert_eq!(post.ends[0].kind, Some(ConnectionKind::Cope));
    near(post.span_mm[0], -23.);
    near(post.length_mm, 423.);
    rel(post.volume_mm3, shs_area() * 423.);
    // Butted instead, it ends on the plane of the flange faces, y = 27.5.
    frame.set_joint(JointOverride {
        node: station,
        kind: Some(ConnectionKind::Butt),
        ..Default::default()
    });
    let prepared = prepare(
        &s,
        EntityId::new(),
        &frame,
        &[(rail, "Channel", st.channel), (branch, "Post", st.shs)],
    );
    let built = Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    let list = built.member_cut_list(prepared.document()).unwrap();
    let post = record(&list, "Post");
    assert_eq!(post.ends[0].kind, Some(ConnectionKind::Butt));
    near(post.span_mm[0], 27.5);
    near(post.length_mm, 372.5);
    rel(post.volume_mm3, shs_area() * 372.5);

    // Two separate nodes at one place: their members do not meet.
    let mut frame = FrameDefinition::new(FramePlane::xy());
    let a = origin(&mut frame, 0., 0.);
    let first = frame
        .add_chain(s.parameters(), a, &[seg(500., 0.)], false)
        .unwrap();
    let b = origin(&mut frame, 500., 0.);
    let error = frame
        .add_chain(s.parameters(), b, &[seg(300., 90.)], false)
        .unwrap_err()
        .to_string();
    assert!(error.contains("do not meet"), "{error}");
    let _ = (first, &mut s);
}

#[test]
fn frames_round_trip_in_files_requiring_their_capability() {
    let (mut s, st) = session();
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(!project.capabilities().contains(model::FRAME_CAPABILITY));
    let (frame, definition) = rectangle(&mut s, st.shs, length(1000.));
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(project.capabilities().contains(model::FRAME_CAPABILITY));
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
        model::read_frame(&opened.document, frame).unwrap(),
        definition
    );
    let reopened = Compiler::default().compile(&opened.document, 0).unwrap();
    let list = reopened.member_cut_list(&opened.document).unwrap();
    near(record(&list, "Front").length_mm, 1000.);
    let mut older = project_file::supported_capabilities();
    older.remove(model::FRAME_CAPABILITY);
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());
}

#[test]
fn centroid_placement_offset_and_roll_place_the_section_exactly() {
    let (mut s, _) = session();
    let steel = s
        .document()
        .entities()
        .find(|e| matches!(e.data, EntityData::Material { .. }))
        .unwrap()
        .id;
    let angle_stock = stock(steel, "L 40×40×4", ProfileShape::Angle, 40., 40., 4.);
    let angle_id = angle_stock.id;
    s.commit(prepare_library(&s, s.revision(), actor(), &[angle_stock]).unwrap())
        .unwrap();
    let build = |s: &mut Session, side: FrameSide, offset: Option<[f64; 2]>, roll: Option<f64>| {
        let mut frame = FrameDefinition::new(FramePlane::xy());
        let a = origin(&mut frame, 0., 0.);
        let m = frame
            .add_chain(s.parameters(), a, &[seg(500., 0.)], false)
            .unwrap()[0];
        let member = frame.members.iter_mut().find(|x| x.id == m).unwrap();
        member.side = Some(side);
        member.offset = offset.map(|o| o.map(length));
        member.roll = roll.map(angle);
        let id = EntityId::new();
        commit_frame(s, id, &frame, &[(m, "Angle", angle_id)]);
        let model = compile(s);
        let r = model
            .member_cut_list(s.document())
            .unwrap()
            .into_iter()
            .find(|r| {
                r.path
                    == model::MemberPath::FrameMember {
                        frame: id,
                        member: m,
                    }
            })
            .unwrap();
        model
            .solid(model.snapshot().bodies[&r.part])
            .unwrap()
            .bounds()
            .unwrap()
    };
    // An equal angle 40×40×4: its centroid from the heel on both legs.
    let area = 40. * 4. + 36. * 4.;
    let centroid = (40. * 4. * 20. + 36. * 4. * 2.) / area;
    // Section x runs along +y (world), section y along +z for a +x member.
    let b = build(&mut s, FrameSide::Centroid, None, None);
    near(-b.min[1], centroid);
    near(-b.min[2], centroid);
    // An offset of 10 mm along the section width moves it 10 mm along +y.
    let b = build(&mut s, FrameSide::Centroid, Some([10., 0.]), None);
    near(-b.min[1], centroid - 10.);
    near(-b.min[2], centroid);
    // A 90° roll about the axis through the centroid: the section width
    // turns to +z and its height to −y.
    let b = build(&mut s, FrameSide::Centroid, None, Some(90.));
    near(-b.min[1], 40. - centroid);
    near(-b.min[2], centroid);
}

#[test]
fn a_member_order_at_a_three_member_corner_cuts_each_member_against_earlier_ones() {
    let (mut s, st) = session();
    let (frame, mut definition, corners) = table(&mut s, st.shs);
    let (front, left) = (definition.members[0].id, definition.members[3].id);
    let leg = definition
        .members
        .iter()
        .find(|m| m.start == corners[0] && m.id != front)
        .unwrap()
        .id;
    // Front runs through, Left is cut against it, the leg against both.
    definition.set_joint(JointOverride {
        node: corners[0],
        order: Some(vec![front, left, leg]),
        ..Default::default()
    });
    commit_frame(&mut s, frame, &definition, &[]);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    for r in &list {
        assert!(r.issues.is_empty(), "{}: {:?}", r.name, r.issues);
    }
    let boxes = bounds(&m, &list);
    let b = |name: &str| boxes.iter().find(|(n, ..)| n == name).unwrap().clone();
    // Front now reaches the outer corner; Left stops at Front's inner
    // face; Leg 1 stops under the rails.
    near(b("Front").1[0], 0.);
    near(b("Left").1[1], 40.);
    near(b("Leg 1").2[2], -20.);
    near(record(&list, "Leg 1").length_mm, 680.);
    // An order that no longer lists the members ending there is refused.
    definition.set_joint(JointOverride {
        node: corners[0],
        order: Some(vec![front, leg]),
        ..Default::default()
    });
    let message = refused(&s, &prepare(&s, frame, &definition, &[]));
    assert!(message.contains("member order"), "{message}");
}

#[test]
fn a_diagonal_brace_butts_at_an_angle_and_split_and_merge_keep_part_ids() {
    let (mut s, st) = session();
    let (frame, mut definition, corners) = table(&mut s, st.shs);
    let evaluated = definition.evaluate(s.parameters()).unwrap();
    // Leg 2's foot: the far end of the leg on the second corner.
    let foot = definition
        .members
        .iter()
        .filter(|m| m.start == corners[1])
        .map(|m| m.end)
        .find(|n| (evaluated.nodes[n][2] + 700.).abs() < 1e-9)
        .unwrap();
    let brace = definition.add_member(corners[0], foot);
    commit_frame(&mut s, frame, &definition, &[(brace, "Brace", st.shs)]);
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let r = record(&list, "Brace");
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    for (i, end) in r.ends.iter().enumerate() {
        eprintln!("brace end {i}: {:?} {}", end.kind, end.angle_deg);
        assert!(end.kind.is_some(), "joined at both nodes");
    }
    // At the corner the leg runs through and the brace is cut along its
    // face, (90° − the brace's angle to the leg) from square.
    let incline = multicad_precision::PortableMath::portable_atan2(1000.0_f64, 700.).to_degrees();
    assert_eq!(r.ends[0].kind, Some(ConnectionKind::Butt));
    near(r.ends[0].angle_deg, 90. - incline);

    // Split Front at a station: Front keeps its Part to the station.
    let parts = |s: &Session| -> Vec<(EntityId, EntityId)> {
        model::frame_member_features(s.document(), frame)
            .into_iter()
            .map(|(m, f)| (m, model::read_member(s.document(), f).unwrap().output.body))
            .collect()
    };
    let front = definition.members[0].id;
    let before_parts = parts(&s);
    let station = definition.add_station(front, length(400.), false).unwrap();
    let half = definition
        .split_member(s.parameters(), front, station)
        .unwrap();
    let before = s.document().clone();
    commit_frame(&mut s, frame, &definition, &[(half, "Front 2", st.shs)]);
    let after_parts = parts(&s);
    for (m, part) in &before_parts {
        assert!(after_parts.contains(&(*m, *part)), "kept Part ids");
    }
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    // Front ends square at the station, 400 mm from the node.
    near(record(&list, "Front").span_mm[1], 400.);
    // Undo / redo restore exactly.
    let after = s.document().clone();
    s.undo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &before);
    s.redo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &after);
    // Merge them back: Front keeps its Part; Front 2's is removed.
    definition
        .merge_members(s.parameters(), front, half)
        .unwrap();
    commit_frame(&mut s, frame, &definition, &[]);
    assert_eq!(parts(&s), before_parts);
    let list = compile(&s).member_cut_list(s.document()).unwrap();
    near(record(&list, "Front").length_mm, 920.);
}

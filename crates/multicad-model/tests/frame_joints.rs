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
use multicad_precision::PortableMath as _;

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
    chs: EntityId,
    sheet: EntityId,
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
        paneling: None,
        specification: StockKind::Profile {
            saw_kerf_mm: None,
            standard_size: None,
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
        stock(
            steel.id,
            "CHS 42.4×3",
            ProfileShape::Round,
            [42.4, 42.4],
            Some(3.),
            None,
        ),
        LibraryDefinition::Stock(Stock {
            material: steel.id,
            paneling: None,
            specification: StockKind::Sheet {
                thickness_mm: 5.,
                length_mm: 2000.,
                width_mm: 1000.,
                inside_bend_radius_mm: 5.,
                k_factor: 0.44,
            },
        })
        .entity(EntityId::new(), "Plate 5 mm")
        .unwrap(),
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
            chs: ids[4],
            sheet: ids[5],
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

// ---- Weld preparation and frame weld records -------------------------

/// A convex polyhedron as outward-oriented planar faces, for an
/// independent exact volume of plane-bounded solids.
#[derive(Clone)]
struct Polyhedron(Vec<Vec<[f64; 3]>>);
fn v_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn v_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn v_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
impl Polyhedron {
    fn cuboid(lo: [f64; 3], hi: [f64; 3]) -> Self {
        let p = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        Self(
            faces
                .iter()
                .map(|f| f.iter().map(|i| p(*i)).collect())
                .collect(),
        )
    }
    /// Keep the side of the plane `normal` points to.
    fn keep(&self, point: [f64; 3], normal: [f64; 3]) -> Self {
        let side = |q: [f64; 3]| v_dot(v_sub(q, point), normal);
        let mut faces = vec![];
        let mut cap = vec![];
        for face in &self.0 {
            let mut out = vec![];
            for i in 0..face.len() {
                let (a, b) = (face[i], face[(i + 1) % face.len()]);
                let (sa, sb) = (side(a), side(b));
                if sa >= 0. {
                    out.push(a);
                }
                if (sa >= 0.) != (sb >= 0.) {
                    let t = sa / (sa - sb);
                    let q = [0, 1, 2].map(|k| a[k] + t * (b[k] - a[k]));
                    out.push(q);
                    cap.push(q);
                }
            }
            if out.len() >= 3 {
                faces.push(out);
            }
        }
        if cap.len() >= 3 {
            let n = cap.len() as f64;
            let c = [0, 1, 2].map(|k| cap.iter().map(|q| q[k]).sum::<f64>() / n);
            let u = v_sub(cap[0], c);
            let u = u.map(|x| x / v_dot(u, u).sqrt());
            // Outward for the kept side is −normal.
            let w = v_cross(normal.map(|x| -x), u);
            cap.sort_by(|a, b| {
                let (da, db) = (v_sub(*a, c), v_sub(*b, c));
                v_dot(da, w)
                    .portable_atan2(v_dot(da, u))
                    .total_cmp(&v_dot(db, w).portable_atan2(v_dot(db, u)))
            });
            cap.dedup_by(|a, b| v_dot(v_sub(*a, *b), v_sub(*a, *b)) < 1e-24);
            faces.push(cap);
        }
        Self(faces)
    }
    fn volume(&self) -> f64 {
        self.0
            .iter()
            .map(|f| {
                (1..f.len() - 1)
                    .map(|i| v_dot(f[0], v_cross(f[i], f[i + 1])))
                    .sum::<f64>()
            })
            .sum::<f64>()
            / 6.
    }
}
fn prep(groove: model::Groove, angle: f64, land: f64) -> model::WeldPrep {
    model::WeldPrep {
        groove,
        angle: model::angle(angle),
        land: (land > 0.).then(|| length(land)),
    }
}

#[test]
fn a_bevelled_butt_chamfers_every_outside_edge_and_creates_its_weld_record() {
    let (mut s, st) = session();
    let mut c = corner(None);
    c.definition.set_joint(JointOverride {
        node: c.node,
        kind: Some(ConnectionKind::Butt),
        prep: Some(prep(model::Groove::Bevel, 45., 0.)),
        weld: true,
        ..Default::default()
    });
    build(&mut s, &c, [st.shs, st.shs], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let area = 1600. - 36. * 36.;
    // Long ends square on Short's face at x = 20; each 2 mm wall is
    // chamfered at 45° back 2 mm along the axis, the corners mitred:
    // removed ∫₀² 40² − (36 + 2s)² ds = 3200 − (40³ − 36³)/6.
    let long = record(&list, "Long");
    assert!(long.issues.is_empty(), "{:?}", long.issues);
    near(long.length_mm, 480.);
    let removed = 3200. - (40f64.powi(3) - 36f64.powi(3)) / 6.;
    rel(long.volume_mm3, area * 480. - removed);
    // The same by clipping the outside box with the four bevel planes.
    let outer = [
        ([20., 0., 0.], [1., 0., 0.]),
        ([20., -18., 0.], [0.5f64.sqrt(), 0.5f64.sqrt(), 0.]),
        ([20., 18., 0.], [0.5f64.sqrt(), -(0.5f64.sqrt()), 0.]),
        ([20., 0., -18.], [0.5f64.sqrt(), 0., 0.5f64.sqrt()]),
        ([20., 0., 18.], [0.5f64.sqrt(), 0., -(0.5f64.sqrt())]),
    ]
    .iter()
    .fold(
        Polyhedron::cuboid([0., -20., -20.], [500., 20., 20.]),
        |p, (q, n)| p.keep(*q, *n),
    );
    let bore = 36. * 36. * 480.;
    rel(long.volume_mm3, outer.volume() - bore);
    let p = long.ends[0].prep.expect("the cut end is bevelled");
    assert_eq!(p.groove, model::Groove::Bevel);
    near(p.angle_deg, 45.);
    near(p.land_mm, 0.);
    let short = record(&list, "Short");
    assert_eq!(short.ends[0].prep, None, "the covering end is not bevelled");
    rel(short.volume_mm3, area * 320.);

    // One weld record for the node's pair, a bevel groove, carried to the
    // weld schedule with the preparation.
    let schedule = m.weld_schedule(s.document()).unwrap();
    assert_eq!(schedule.len(), 1);
    let weld = &schedule[0];
    assert_eq!(weld.mark, "W1");
    assert_eq!(weld.connection, c.frame);
    assert_eq!(weld.kind, ConnectionKind::Butt);
    assert_eq!(weld.members, [long.part, short.part]);
    assert_eq!(
        weld.symbol,
        multicad_core::drawings::WeldSymbol::BevelGroove
    );
    assert_eq!(weld.prep, Some(p));
    // The cut groups name the treatment with its preparation.
    let groups = multicad_model::group_cuts(&list);
    assert!(
        groups
            .iter()
            .any(|g| g.ends.iter().any(|e| e.0 == "butt, bevel 45° land 0 mm")),
        "{:?}",
        groups.iter().map(|g| &g.ends).collect::<Vec<_>>()
    );

    // Its annotations can be edited; the frame keeps the weld through
    // node edits and removes it when the node stops asking for one.
    let weld_id = weld.weld;
    let mut edited = model::read_weld(s.document(), weld_id).unwrap();
    edited.size = Some(length(3.));
    edited.process = "135 MAG".into();
    let prepared = model::prepare_weld_edit(&s, s.revision(), actor(), weld_id, &edited).unwrap();
    s.commit(prepared).unwrap();
    c.definition.nodes[1].position = NodePosition::Absolute {
        u: length(600.),
        v: length(0.),
        w: None,
    };
    build(&mut s, &c, [st.shs, st.shs], true).unwrap();
    let kept = model::read_weld(s.document(), weld_id).unwrap();
    assert_eq!(kept.process, "135 MAG");
    assert_eq!(kept.size, Some(length(3.)));
    c.definition.joints[0].weld = false;
    build(&mut s, &c, [st.shs, st.shs], true).unwrap();
    assert!(s.document().get(weld_id).is_none(), "the weld is removed");
    assert!(compile(&s).weld_schedule(s.document()).unwrap().is_empty());
    // A frame weld is not created by hand.
    let message = model::prepare_weld(&s, s.revision(), actor(), &edited)
        .unwrap_err()
        .to_string();
    assert!(message.contains("created by their frame node"), "{message}");
}

#[test]
fn a_v_prepared_mitre_bevels_both_ends_exactly_and_defaults_to_a_v_groove() {
    let (mut s, st) = session();
    let mut c = corner(None);
    c.definition.set_joint(JointOverride {
        node: c.node,
        prep: Some(prep(model::Groove::V, 30., 0.5)),
        weld: true,
        ..Default::default()
    });
    build(&mut s, &c, [st.shs, st.shs], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    // Long: the box from x = −20 cut on the mitre plane through the origin
    // (normal into Long (1, −1)/√2 … for its section at y ∈ [−20, 20]),
    // then each outside wall bevelled 30° from the cut, 1.5 mm deep.
    let r = 0.5f64.sqrt();
    let cut = ([0., 0., 0.], [r, r, 0.]);
    let n = cut.1;
    let (sin, cos) = (
        30f64.to_radians().portable_sin(),
        30f64.to_radians().portable_cos(),
    );
    let depth = 1.5;
    let mut planes = vec![cut];
    for outward in [[0., 1., 0.], [0., -1., 0.], [0., 0., 1.], [0., 0., -1.]] {
        // The outer face of this wall, and the root line `depth` inside it
        // on the cut plane: the in-plane direction nearest `outward`.
        let face = outward.map(|x: f64| x * 20.);
        let along = v_sub(outward, n.map(|x| x * v_dot(outward, n)));
        let along = along.map(|x| x / v_dot(along, along).sqrt());
        let lambda = (-depth - v_dot(v_sub(cut.0, face), outward)) / v_dot(along, outward);
        let root = [0, 1, 2].map(|k| cut.0[k] + lambda * along[k]);
        planes.push((root, [0, 1, 2].map(|k| cos * n[k] - sin * along[k])));
    }
    let outer = planes.iter().fold(
        Polyhedron::cuboid([-20., -20., -20.], [500., 20., 20.]),
        |p, (q, n)| p.keep(*q, *n),
    );
    let inner = Polyhedron::cuboid([-20., -18., -18.], [500., 18., 18.]).keep(cut.0, cut.1);
    let long = record(&list, "Long");
    assert!(long.issues.is_empty(), "{:?}", long.issues);
    rel(long.volume_mm3, outer.volume() - inner.volume());
    let short = record(&list, "Short");
    let unprepared = (1600. - 36. * 36.) * (300. - 20.) + (1600. - 36. * 36.) * 20.;
    assert!(short.volume_mm3 < unprepared);
    // The two mirrored members lose the same material: 500 − 300 longer.
    rel(
        long.volume_mm3 - short.volume_mm3,
        (1600. - 36. * 36.) * 200.,
    );
    for r in [long, short] {
        assert_eq!(r.ends[0].kind, Some(ConnectionKind::Miter));
        let p = r.ends[0].prep.expect("both mitre ends are bevelled");
        assert_eq!(p.groove, model::Groove::V);
        near(p.land_mm, 0.5);
    }
    let schedule = m.weld_schedule(s.document()).unwrap();
    assert_eq!(schedule.len(), 1);
    assert_eq!(
        schedule[0].symbol,
        multicad_core::drawings::WeldSymbol::VGroove
    );
    assert_eq!(schedule[0].kind, ConnectionKind::Miter);
}

#[test]
fn weld_preparation_a_joint_or_section_cannot_take_is_refused_with_the_reason() {
    let (mut s, st) = session();
    let before = s.document().clone();
    // A V groove needs two cut ends.
    let mut c = corner(Some(ConnectionKind::Butt));
    c.definition.joints[0].prep = Some(prep(model::Groove::V, 30., 0.));
    let message = build(&mut s, &c, [st.shs, st.shs], false).unwrap_err();
    assert!(
        message.contains("A V groove needs two cut ends"),
        "{message}"
    );
    // An overlap has no cut end to bevel.
    let mut c = corner(Some(ConnectionKind::Overlap));
    c.definition.joints[0].prep = Some(prep(model::Groove::Bevel, 30., 0.));
    let message = build(&mut s, &c, [st.flat, st.flat], false).unwrap_err();
    assert!(message.contains("overlap has none to bevel"), "{message}");
    // Angles are not bevelled yet; a land must be thinner than the wall.
    let mut c = corner(Some(ConnectionKind::Butt));
    c.definition.joints[0].prep = Some(prep(model::Groove::Bevel, 30., 0.));
    let message = build(&mut s, &c, [st.angle, st.shs], false).unwrap_err();
    assert!(message.contains("rectangular tubes"), "{message}");
    let mut c = corner(Some(ConnectionKind::Butt));
    c.definition.joints[0].prep = Some(prep(model::Groove::Bevel, 30., 2.));
    let message = build(&mut s, &c, [st.shs, st.shs], false).unwrap_err();
    assert!(message.contains("thinner than the 2 mm wall"), "{message}");
    assert_eq!(s.document(), &before);
}

// ---- Gussets and end caps -----------------------------------------------

#[test]
fn a_gusset_and_end_caps_are_their_own_parts_of_project_sheet_stock() {
    let (mut s, st) = session();
    let mut c = corner(None);
    c.definition.set_joint(JointOverride {
        node: c.node,
        gusset: Some(model::GussetSpec {
            stock: st.sheet,
            leg: length(100.),
            chamfer: Some(length(10.)),
        }),
        ..Default::default()
    });
    // The long member's free end at (500, 0) gets a cap.
    let free = c.definition.members[0].end;
    c.definition.set_joint(JointOverride {
        node: free,
        end_cap: Some(model::EndCapSpec { stock: st.sheet }),
        ..Default::default()
    });
    build(&mut s, &c, [st.shs, st.shs], false).unwrap();
    let m = compile(&s);
    let plates = m.plate_list(s.document()).unwrap();
    assert_eq!(plates.len(), 2);
    // The gusset sits in the inside corner (20, 20), centred on the plane:
    // a right triangle of 100 mm legs less the 10 mm chamfer, 5 mm thick.
    let gusset = plates
        .iter()
        .find(|p| p.kind == model::PlateKind::Gusset)
        .unwrap();
    assert_eq!(gusset.name, "Gusset 1");
    assert_eq!(gusset.stock, st.sheet);
    near(gusset.thickness_mm, 5.);
    rel(gusset.volume_mm3, (100. * 100. / 2. - 10. * 10. / 2.) * 5.);
    rel(gusset.mass_kg.unwrap(), gusset.volume_mm3 * 1e-9 * 7850.);
    let b = m
        .solid(m.snapshot().bodies[&gusset.part])
        .unwrap()
        .bounds()
        .unwrap();
    for (got, want) in b.min.iter().zip([20., 20., -2.5]) {
        near(*got, want);
    }
    for (got, want) in b.max.iter().zip([120., 120., 2.5]) {
        near(*got, want);
    }
    // The cap closes the 40 × 40 end, 5 mm beyond it.
    let cap = plates
        .iter()
        .find(|p| p.kind == model::PlateKind::EndCap)
        .unwrap();
    assert_eq!(cap.name, "End cap 1");
    rel(cap.volume_mm3, 40. * 40. * 5.);
    let b = m
        .solid(m.snapshot().bodies[&cap.part])
        .unwrap()
        .bounds()
        .unwrap();
    near(b.min[0], 500.);
    near(b.max[0], 505.);
    // Neither plate shares material with the members.
    let list = m.member_cut_list(s.document()).unwrap();
    for plate in [gusset, cap] {
        let p = m.solid(m.snapshot().bodies[&plate.part]).unwrap();
        for r in &list {
            let common = p
                .boolean(
                    m.solid(m.snapshot().bodies[&r.part]).unwrap(),
                    multicad_kernel::BooleanOperation::Intersect,
                    Default::default(),
                )
                .unwrap();
            assert!(
                common.map_or(0., |c| c.volume_mm3().unwrap()) < 1e-6,
                "{} and {} do not intersect",
                plate.name,
                r.name
            );
        }
    }
    // Each plate is a BOM row of its sheet stock.
    let bom = m
        .bom(
            s.document(),
            &multicad_model::schedules::BomOptions::default(),
        )
        .unwrap();
    for name in ["Gusset 1", "End cap 1"] {
        let row = bom.rows.iter().find(|r| r.name == name).unwrap();
        assert_eq!(row.quantity, 1);
        assert_eq!(row.stock.as_ref().map(|s| s.0), Some(st.sheet), "{name}");
    }

    // The plates follow a node move and keep their Parts; removing the
    // override removes the Part.
    let (gusset_part, cap_part) = (gusset.part, cap.part);
    c.definition.nodes[1].position = NodePosition::Absolute {
        u: length(600.),
        v: length(0.),
        w: None,
    };
    build(&mut s, &c, [st.shs, st.shs], true).unwrap();
    let m = compile(&s);
    let plates = m.plate_list(s.document()).unwrap();
    let cap = plates.iter().find(|p| p.part == cap_part).unwrap();
    let b = m
        .solid(m.snapshot().bodies[&cap.part])
        .unwrap()
        .bounds()
        .unwrap();
    near(b.max[0], 605.);
    assert!(plates.iter().any(|p| p.part == gusset_part));
    c.definition.joints.retain(|j| j.node != c.node);
    build(&mut s, &c, [st.shs, st.shs], true).unwrap();
    assert!(
        s.document().get(gusset_part).is_none(),
        "the gusset is removed"
    );
    assert_eq!(compile(&s).plate_list(s.document()).unwrap().len(), 1);
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(project.capabilities().contains(model::PLATE_CAPABILITY));
}

#[test]
fn round_tube_end_caps_close_both_ends_exactly() {
    let (mut s, st) = session();
    let mut definition = FrameDefinition::new(FramePlane::xy());
    let a = point(&mut definition, 0., 0.);
    let b = point(&mut definition, 800., 0.);
    let tube = definition.add_member(a, b);
    for node in [a, b] {
        definition.set_joint(JointOverride {
            node,
            end_cap: Some(model::EndCapSpec { stock: st.sheet }),
            ..Default::default()
        });
    }
    let prepared = model::prepare_frame(
        &s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: EntityId::new(),
            name: "Post".into(),
            definition,
            members: vec![FrameMemberRequest::new(tube, "Tube", st.chs)],
        },
    )
    .unwrap()
    .prepared;
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    s.commit(prepared).unwrap();
    let m = compile(&s);
    let plates = m.plate_list(s.document()).unwrap();
    assert_eq!(plates.len(), 2);
    let disc = std::f64::consts::PI * 21.2 * 21.2 * 5.;
    let mut spans = vec![];
    for p in &plates {
        rel(p.volume_mm3, disc);
        let b = m
            .solid(m.snapshot().bodies[&p.part])
            .unwrap()
            .bounds()
            .unwrap();
        spans.push([b.min[0], b.max[0]]);
    }
    spans.sort_by(|x, y| x[0].total_cmp(&y[0]));
    near(spans[0][0], -5.);
    near(spans[0][1], 0.);
    near(spans[1][0], 800.);
    near(spans[1][1], 805.);
}

/// A change to the test corner's definition.
type Edit<'a> = Box<dyn Fn(&mut Corner) + 'a>;

#[test]
fn plates_a_node_cannot_take_are_refused_with_the_reason() {
    let (mut s, st) = session();
    let before = s.document().clone();
    let cases: [(Edit, [EntityId; 2], &str); 4] = [
        (
            Box::new(|c: &mut Corner| {
                let free = c.definition.members[0].end;
                c.definition.set_joint(JointOverride {
                    node: free,
                    gusset: Some(model::GussetSpec {
                        stock: st.sheet,
                        leg: length(100.),
                        chamfer: None,
                    }),
                    ..Default::default()
                });
            }),
            [st.shs, st.shs],
            "A gusset joins the two members of a corner",
        ),
        (
            Box::new(|c: &mut Corner| {
                c.definition.set_joint(JointOverride {
                    node: c.node,
                    end_cap: Some(model::EndCapSpec { stock: st.sheet }),
                    ..Default::default()
                });
            }),
            [st.shs, st.shs],
            "closes a member's free end",
        ),
        (
            Box::new(|c: &mut Corner| {
                let free = c.definition.members[0].end;
                c.definition.set_joint(JointOverride {
                    node: free,
                    end_cap: Some(model::EndCapSpec { stock: st.sheet }),
                    ..Default::default()
                });
            }),
            [st.angle, st.angle],
            "End caps close rectangular or round tubes",
        ),
        (
            Box::new(|c: &mut Corner| {
                c.definition.set_joint(JointOverride {
                    node: c.node,
                    gusset: Some(model::GussetSpec {
                        stock: st.shs,
                        leg: length(100.),
                        chamfer: None,
                    }),
                    ..Default::default()
                });
            }),
            [st.shs, st.shs],
            "not sheet stock",
        ),
    ];
    for (edit, stocks, needle) in cases {
        let mut c = corner(None);
        edit(&mut c);
        let message = match model::prepare_frame(
            &s,
            s.revision(),
            actor(),
            &FrameRequest {
                frame: c.frame,
                name: "Corner".into(),
                definition: c.definition.clone(),
                members: vec![
                    FrameMemberRequest::new(c.long, "Long", stocks[0]),
                    FrameMemberRequest::new(c.short, "Short", stocks[1]),
                ],
            },
        ) {
            Err(e) => e.to_string(),
            Ok(p) => {
                Compiler::default()
                    .compile(p.prepared.document(), s.revision() + 1)
                    .err()
                    .expect("refused")
                    .message
            }
        };
        assert!(message.contains(needle), "{needle}: {message}");
    }
    let _ = &mut s;
    assert_eq!(s.document(), &before);
}

// ---- Tab and slot ---------------------------------------------------------

/// A 40 mm rail along +x (800 mm) and a 30 mm branch from a station at
/// x = 400 to y = 500, tab-and-slot with a 0.5 mm clearance.
fn tabbed_tee(
    s: &mut Session,
    st: &Stocks,
    branch_stock: EntityId,
    rise: f64,
) -> Result<EntityId, String> {
    let mut definition = FrameDefinition::new(FramePlane::xy());
    let a = point(&mut definition, 0., 0.);
    let b = point(&mut definition, 800., 0.);
    let rail = definition.add_member(a, b);
    let station = definition.add_station(rail, length(400.), false).unwrap();
    let tip = point(&mut definition, 400., 500.);
    let branch = definition.add_member(station, tip);
    if rise != 0. {
        definition.members[1].offset = Some([length(0.), length(rise)]);
    }
    definition.set_joint(JointOverride {
        node: station,
        kind: Some(ConnectionKind::TabSlot),
        gap: Some(length(0.5)),
        ..Default::default()
    });
    let frame = EntityId::new();
    let prepared = model::prepare_frame(
        s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame,
            name: "Tee".into(),
            definition,
            members: vec![
                FrameMemberRequest::new(rail, "Rail", st.shs),
                FrameMemberRequest::new(branch, "Branch", branch_stock),
            ],
        },
    )
    .unwrap()
    .prepared;
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .map_err(|e| e.message)?;
    s.commit(prepared).unwrap();
    Ok(frame)
}

#[test]
fn a_tab_and_slot_tee_tabs_the_branch_through_slots_in_the_rail() {
    let (mut s, st) = session();
    // A 30 × 30 × 2 branch from the shared stock list.
    let small = {
        let steel = s
            .document()
            .entities()
            .find(|e| matches!(e.data, EntityData::Material { .. }))
            .unwrap()
            .id;
        let e = stock(
            steel,
            "SHS 30×30×2",
            ProfileShape::Rectangular,
            [30., 30.],
            Some(2.),
            None,
        );
        let id = e.id;
        s.commit(prepare_library(&s, s.revision(), actor(), &[e]).unwrap())
            .unwrap();
        id
    };
    let frame = tabbed_tee(&mut s, &st, small, 0.).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    // The branch ends on the rail's face y = 20; two tabs 13 mm wide (half
    // its inside width) of its walls square to the rail run on 2 mm through
    // the rail's wall.
    let branch = record(&list, "Branch");
    assert!(branch.issues.is_empty(), "{:?}", branch.issues);
    assert_eq!(branch.ends[0].kind, Some(ConnectionKind::TabSlot));
    assert_eq!(branch.ends[0].connection, Some(frame));
    near(branch.span_mm[0], 18.);
    near(branch.length_mm, 482.);
    let tube = |w: f64| w * w - (w - 4.) * (w - 4.);
    rel(branch.volume_mm3, tube(30.) * 480. + 2. * 13. * 2. * 2.);
    // The rail gets a slot around each tab, 0.5 mm clear: 14 × 3 through
    // its 2 mm wall.
    let rail = record(&list, "Rail");
    assert_eq!(rail.slots.len(), 2);
    for (owner, hole) in &rail.slots {
        assert_eq!(*owner, frame);
        near(hole.size_mm[0], 14.);
        near(hole.size_mm[1], 3.);
        near(hole.depth_mm, 2.);
    }
    rel(rail.volume_mm3, tube(40.) * 800. - 2. * 14. * 3. * 2.);
    // The tabs sit in the slots without touching the rail.
    let solid = |r: &MemberRecord| m.solid(m.snapshot().bodies[&r.part]).unwrap();
    let common = solid(branch)
        .boolean(
            solid(rail),
            multicad_kernel::BooleanOperation::Intersect,
            Default::default(),
        )
        .unwrap();
    assert!(common.map_or(0., |c| c.volume_mm3().unwrap()) < 1e-6);
    // The cut groups name the treatment.
    assert!(
        multicad_model::group_cuts(&list)
            .iter()
            .any(|g| g.ends.iter().any(|e| e.0 == "tab and slot"))
    );
    let project = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(model::JOINT_KINDS_CAPABILITY)
    );
}

#[test]
fn tab_and_slot_on_other_sections_or_an_l_corner_is_refused_with_the_reason() {
    let (mut s, st) = session();
    let before = s.document().clone();
    let message = tabbed_tee(&mut s, &st, st.angle, 0.).unwrap_err();
    assert!(
        message.contains("square-cornered rectangular tubes"),
        "{message}"
    );
    // At an L corner neither member runs through.
    let c = corner(Some(ConnectionKind::TabSlot));
    let message = build(&mut s, &c, [st.shs, st.shs], false).unwrap_err();
    assert!(message.contains("run through the joint"), "{message}");
    // Raised 15 mm on the rail's face, the tabs' slots (18 mm wide tabs of
    // the 40 mm branch) would reach the rail's side walls.
    let message = tabbed_tee(&mut s, &st, st.shs, 15.).unwrap_err();
    assert!(message.contains("side walls"), "{message}");
    assert_eq!(s.document(), &before);
}

/// CAD-453: a frame butt at a non-right angle ends on the receiving face
/// plane, not square at that plane's station along the axis.
#[test]
fn an_angled_frame_butt_ends_exactly_on_the_receiving_face_plane() {
    for theta in [60f64, 75.] {
        let (mut s, st) = session();
        let (sin, cos) = (
            theta.to_radians().portable_sin(),
            theta.to_radians().portable_cos(),
        );
        // "Long" along +x; "Short" leaves the corner at `theta` from it and
        // runs on. Long butts onto Short's face toward it: outward normal
        // n = (sin θ, −cos θ, 0), the plane n · q = 20.
        let mut definition = FrameDefinition::new(FramePlane::xy());
        let node = point(&mut definition, 0., 0.);
        let x = point(&mut definition, 500., 0.);
        let y = point(&mut definition, 500. * cos, 500. * sin);
        let long = definition.add_member(node, x);
        let short = definition.add_member(node, y);
        definition.set_joint(JointOverride {
            node,
            kind: Some(ConnectionKind::Butt),
            ..Default::default()
        });
        let c = Corner {
            frame: EntityId::new(),
            definition,
            node,
            long,
            short,
        };
        build(&mut s, &c, [st.shs, st.shs], false).unwrap();
        let m = compile(&s);
        let list = m.member_cut_list(s.document()).unwrap();
        let area = 1600. - 36. * 36.;

        let long = record(&list, "Long");
        assert!(long.issues.is_empty(), "{:?}", long.issues);
        assert!(long.ends[0].terminates);
        assert_eq!(long.ends[0].kind, Some(ConnectionKind::Butt));
        // The plane crosses Long's axis at x = 20 / sin θ. The cut is linear
        // across the symmetric section, so the volume is the area times the
        // axis length from there to the square far end at x = 500.
        rel(long.volume_mm3, area * (500. - 20. / sin));
        let solid = m.solid(m.snapshot().bodies[&long.part]).unwrap();
        let bounds = solid.bounds().unwrap();
        // The nearest corner (y = −20) reaches x = 20 tan(θ/2).
        let reach = 20. * (theta / 2.).to_radians().portable_tan();
        near(bounds.min[0], reach);
        near(bounds.max[0], 500.);
        // The cut list carries that long-point length and the cut angle.
        near(long.length_mm, 500. - reach);
        near(long.span_mm[0], reach);
        near(long.ends[0].angle_deg, 90. - theta);
        assert!(long.ends[0].long_point.is_some());
        // One end face on n · q = 20, facing −n, with the section area over
        // the cosine between n and the axis, sin θ.
        let faces = solid.faces().unwrap();
        let end: Vec<_> = faces
            .iter()
            .filter(|f| {
                f.plane.is_some_and(|(o, n)| {
                    (o[0] * sin - o[1] * cos - 20.).abs() <= 1e-9
                        && (n[0] + sin).abs() <= 1e-9
                        && (n[1] - cos).abs() <= 1e-9
                        && n[2].abs() <= 1e-9
                })
            })
            .collect();
        assert_eq!(end.len(), 1, "{faces:?}");
        rel(end[0].area_mm2, area / sin);

        // Short runs on, cut square to cover Long's far side, 20 sin θ
        // behind the node along its axis.
        let short = record(&list, "Short");
        assert!(short.issues.is_empty(), "{:?}", short.issues);
        assert!(!short.ends[0].terminates);
        near(short.span_mm[0], -20. * sin);
        rel(short.volume_mm3, area * (500. + 20. * sin));
        // The two members share no material.
        let common = solid
            .boolean(
                m.solid(m.snapshot().bodies[&short.part]).unwrap(),
                multicad_kernel::BooleanOperation::Intersect,
                Default::default(),
            )
            .unwrap();
        assert!(
            common.map_or(0., |c| c.volume_mm3().unwrap()) < 1e-6,
            "the members overlap"
        );
    }
}

/// CAD-453: a round tube butted onto a flat face at an angle ends on that
/// plane in an exact ellipse.
#[test]
fn an_angled_frame_butt_of_a_round_tube_ends_on_the_receiving_face_plane() {
    let theta = 60f64;
    let (mut s, st) = session();
    let (sin, cos) = (
        theta.to_radians().portable_sin(),
        theta.to_radians().portable_cos(),
    );
    let mut definition = FrameDefinition::new(FramePlane::xy());
    let node = point(&mut definition, 0., 0.);
    let x = point(&mut definition, 500., 0.);
    let y = point(&mut definition, 500. * cos, 500. * sin);
    let long = definition.add_member(node, x);
    let short = definition.add_member(node, y);
    definition.set_joint(JointOverride {
        node,
        kind: Some(ConnectionKind::Butt),
        through: Some(short),
        ..Default::default()
    });
    let c = Corner {
        frame: EntityId::new(),
        definition,
        node,
        long,
        short,
    };
    build(&mut s, &c, [st.chs, st.shs], false).unwrap();
    let m = compile(&s);
    let list = m.member_cut_list(s.document()).unwrap();
    let long = record(&list, "Long");
    assert!(long.issues.is_empty(), "{:?}", long.issues);
    assert!(long.ends[0].terminates);
    let area = std::f64::consts::PI * (21.2f64.powi(2) - 18.2f64.powi(2));
    rel(long.volume_mm3, area * (500. - 20. / sin));
    let solid = m.solid(m.snapshot().bodies[&long.part]).unwrap();
    let faces = solid.faces().unwrap();
    let end: Vec<_> = faces
        .iter()
        .filter(|f| {
            f.plane.is_some_and(|(o, n)| {
                (o[0] * sin - o[1] * cos - 20.).abs() <= 1e-9
                    && (n[0] + sin).abs() <= 1e-9
                    && (n[1] - cos).abs() <= 1e-9
                    && n[2].abs() <= 1e-9
            })
        })
        .collect();
    assert_eq!(end.len(), 1, "{faces:?}");
    rel(end[0].area_mm2, area / sin);
    let short = record(&list, "Short");
    rel(short.volume_mm3, (1600. - 36. * 36.) * (500. + 21.2));
}

//! CAD-444: copes and through-butt joints against channel, T and I/H
//! sections at frame nodes. A branch is butted onto a full flat face, or
//! fitted to the section's real outside (into a beam's web, a channel's
//! opening). These tests measure the native solids.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::*,
    model::{
        self, ConnectionKind, FrameDefinition, FrameMemberRequest, FramePlane, FrameRequest,
        JointOverride, NodePosition, length,
    },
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
fn record<'a>(list: &'a [MemberRecord], name: &str) -> &'a MemberRecord {
    list.iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no member {name}"))
}

struct Stocks {
    beam: EntityId,
    channel: EntityId,
    tee: EntityId,
    shs: EntityId,
    small: EntityId,
    chs: EntityId,
}
fn profile(
    material: EntityId,
    name: &str,
    shape: ProfileShape,
    [w, h]: [f64; 2],
    wall: f64,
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
            wall_mm: Some(wall),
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
    let mut s = Session::new(Document::new("Open sections").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let m = steel.id;
    let entities = vec![
        profile(
            m,
            "IPE 200",
            ProfileShape::Beam,
            [100., 200.],
            8.5,
            Some(5.6),
        ),
        profile(
            m,
            "UPE 100",
            ProfileShape::Channel,
            [55., 100.],
            7.5,
            Some(4.5),
        ),
        profile(m, "T 30", ProfileShape::Tee, [30., 30.], 4., Some(4.)),
        profile(
            m,
            "SHS 40×40×2",
            ProfileShape::Rectangular,
            [40., 40.],
            2.,
            None,
        ),
        profile(
            m,
            "SHS 30×30×2",
            ProfileShape::Rectangular,
            [30., 30.],
            2.,
            None,
        ),
        profile(
            m,
            "CHS 33.7×2.6",
            ProfileShape::Round,
            [33.7, 33.7],
            2.6,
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
            beam: ids[0],
            channel: ids[1],
            tee: ids[2],
            shs: ids[3],
            small: ids[4],
            chs: ids[5],
        },
    )
}
const BEAM_AREA: f64 = 2. * 100. * 8.5 + 5.6 * (200. - 17.);
const CHANNEL_AREA: f64 = 55. * 100. - 50.5 * 85.;
const TEE_AREA: f64 = 30. * 4. + 4. * 26.;
fn tube_area(w: f64, t: f64) -> f64 {
    w * w - (w - 2. * t) * (w - 2. * t)
}

/// A rail along +x (800 mm) and a branch from a station at x = 400 to
/// `end` (plane coordinates u, v, w), with optional joint override and
/// branch offset.
struct Tee {
    frame: EntityId,
    definition: FrameDefinition,
    station: EntityId,
}
fn tee(end: [f64; 3], offset: Option<[f64; 2]>) -> (Tee, EntityId, EntityId) {
    let mut definition = FrameDefinition::new(FramePlane::xy());
    let a = definition.add_node(NodePosition::Absolute {
        u: length(0.),
        v: length(0.),
        w: None,
    });
    let b = definition.add_node(NodePosition::Absolute {
        u: length(800.),
        v: length(0.),
        w: None,
    });
    let rail = definition.add_member(a, b);
    let station = definition.add_station(rail, length(400.), false).unwrap();
    let tip = definition.add_node(NodePosition::Absolute {
        u: length(end[0]),
        v: length(end[1]),
        w: (end[2] != 0.).then(|| length(end[2])),
    });
    let branch = definition.add_member(station, tip);
    if let Some([x, y]) = offset {
        definition.members[1].offset = Some([length(x), length(y)]);
    }
    (
        Tee {
            frame: EntityId::new(),
            definition,
            station,
        },
        rail,
        branch,
    )
}
fn build(
    s: &mut Session,
    t: &Tee,
    [rail, branch]: [EntityId; 2],
    stocks: [EntityId; 2],
) -> Result<Model, String> {
    let prepared = model::prepare_frame(
        s,
        s.revision(),
        actor(),
        &FrameRequest {
            frame: t.frame,
            name: "Tee".into(),
            definition: t.definition.clone(),
            members: vec![
                FrameMemberRequest::new(rail, "Rail", stocks[0]),
                FrameMemberRequest::new(branch, "Branch", stocks[1]),
            ],
        },
    )
    .map_err(|e| e.to_string())?
    .prepared;
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .map_err(|e| e.message)?;
    s.commit(prepared).unwrap();
    Ok(Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap())
}

#[test]
fn a_post_butts_on_a_beam_flange_running_through() {
    let (mut s, st) = session();
    // The beam's height runs along the plane normal: its flanges face ±z.
    let (t, rail, post) = tee([400., 0., 700.], None);
    let m = build(&mut s, &t, [rail, post], [st.beam, st.shs]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let branch = record(&list, "Branch");
    assert!(branch.issues.is_empty(), "{:?}", branch.issues);
    assert_eq!(branch.ends[0].kind, Some(ConnectionKind::Butt));
    near(branch.span_mm[0], 100.);
    near(branch.length_mm, 600.);
    rel(branch.volume_mm3, tube_area(40., 2.) * 600.);
    let rail = record(&list, "Rail");
    rel(rail.volume_mm3, BEAM_AREA * 800.);
    assert!(rail.ends.iter().all(|e| e.kind.is_none()));
}

#[test]
fn a_branch_into_a_beams_side_is_fitted_to_its_web() {
    let (mut s, st) = session();
    // In the plane the branch meets the beam's open side: its flange tips
    // and web. Centred, the 40 mm tube lies between the flanges and is cut
    // on the web face, 2.8 mm from the beam's axis.
    let (t, rail, branch) = tee([400., 500., 0.], None);
    let m = build(&mut s, &t, [rail, branch], [st.beam, st.shs]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let b = record(&list, "Branch");
    assert!(b.issues.is_empty(), "{:?}", b.issues);
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Cope));
    near(b.span_mm[0], 2.8);
    rel(b.volume_mm3, tube_area(40., 2.) * (500. - 2.8));

    // Raised 75 mm, the tube's top 3.5 mm passes the flange: that part
    // stops at the flange tips (50 mm), the rest reaches the web.
    let (mut s, st) = session();
    let (t, rail, branch) = tee([400., 500., 0.], Some([0., 75.]));
    let m = build(&mut s, &t, [rail, branch], [st.beam, st.shs]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let b = record(&list, "Branch");
    assert!(b.issues.is_empty(), "{:?}", b.issues);
    // The tube spans z ∈ [55, 95]; below z = 91.5 its section is
    // 40 × 36.5 outside less 36 × 34.5 inside.
    let below = 40. * 36.5 - 36. * 34.5;
    rel(
        b.volume_mm3,
        tube_area(40., 2.) * (500. - 50.) + below * (50. - 2.8),
    );
    near(b.span_mm[0], 2.8);
    // The coped branch and the beam share no material.
    let solid = |r: &MemberRecord| m.solid(m.snapshot().bodies[&r.part]).unwrap();
    let common = solid(b)
        .boolean(
            solid(record(&list, "Rail")),
            multicad_kernel::BooleanOperation::Intersect,
            Default::default(),
        )
        .unwrap();
    assert!(common.map_or(0., |c| c.volume_mm3().unwrap()) < 1e-6);
}

#[test]
fn a_branch_into_a_channels_opening_reaches_its_web() {
    let (mut s, st) = session();
    // The channel's opening faces +y (its web on the −y side): a 30 mm
    // tube fits between the flanges and is cut on the web's inside face,
    // y = −27.5 + 4.5.
    let (t, rail, branch) = tee([400., 500., 0.], None);
    let m = build(&mut s, &t, [rail, branch], [st.channel, st.small]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let b = record(&list, "Branch");
    assert!(b.issues.is_empty(), "{:?}", b.issues);
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Cope));
    near(b.span_mm[0], -23.);
    rel(b.volume_mm3, tube_area(30., 2.) * 523.);
    rel(record(&list, "Rail").volume_mm3, CHANNEL_AREA * 800.);

    // From the web side the channel has one flat face: butted on it.
    let (mut s, st) = session();
    let (t, rail, branch) = tee([400., -500., 0.], None);
    let m = build(&mut s, &t, [rail, branch], [st.channel, st.small]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let b = record(&list, "Branch");
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Butt));
    near(b.length_mm, 500. - 27.5);
    rel(b.volume_mm3, tube_area(30., 2.) * 472.5);
}

#[test]
fn a_t_section_branch_is_coped_onto_a_tube() {
    let (mut s, st) = session();
    let (mut t, rail, branch) = tee([400., 0., 600.], None);
    t.definition.set_joint(JointOverride {
        node: t.station,
        kind: Some(ConnectionKind::Cope),
        ..Default::default()
    });
    let m = build(&mut s, &t, [rail, branch], [st.shs, st.tee]).unwrap();
    let list = m.member_cut_list(s.document()).unwrap();
    let b = record(&list, "Branch");
    assert!(b.issues.is_empty(), "{:?}", b.issues);
    assert_eq!(b.ends[0].kind, Some(ConnectionKind::Cope));
    near(b.span_mm[0], 20.);
    rel(b.volume_mm3, TEE_AREA * 580.);
}

#[test]
fn open_section_joints_without_an_exact_boundary_are_still_refused() {
    let (mut s, st) = session();
    let before = s.document().clone();
    // A round branch across the channel's flange and opening has no exact
    // Rust boundary yet.
    let (t, rail, branch) = tee([400., 500., 0.], Some([0., 40.]));
    let message = build(&mut s, &t, [rail, branch], [st.channel, st.chs])
        .err()
        .expect("refused");
    assert!(message.contains("straight-sided"), "{message}");
    // A gap that would close the channel's opening.
    let (mut t, rail, branch) = tee([400., 500., 0.], None);
    t.definition.set_joint(JointOverride {
        node: t.station,
        gap: Some(length(43.)),
        ..Default::default()
    });
    let message = build(&mut s, &t, [rail, branch], [st.channel, st.small])
        .err()
        .expect("refused");
    assert!(message.contains("closes the 85 mm opening"), "{message}");
    assert_eq!(s.document(), &before);
}

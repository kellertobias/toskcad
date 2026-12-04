//! Frame fabrication outputs (CAD-443): cope wrap templates sampled from the
//! exact cut solid, the cutting sheet, bar nesting with saw kerf and
//! per-member STEP files in the member frame.
use crate::weldment::{Fixture, fixture, points};
use multicad_core::{
    commands::{Actor, Channel, Prepared},
    document::EntityId,
    drawings::{AnnotationKind, pdf::PT_PER_MM},
    materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{self, ConnectionDefinition, ConnectionKind, MemberEnd, MemberRequest, length},
};
use multicad_kernel::{GeometryPolicy, Solid};
use multicad_model::{
    Compiler, Model,
    frame_outputs::{self, CopeTemplate, TEMPLATE_SAMPLES},
};
use multicad_precision::PortableMath as _;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn checked(f: &mut Fixture, prepared: Prepared) {
    Compiler::default()
        .compile(prepared.document(), f.s.revision() + 1)
        .unwrap();
    f.s.commit(prepared).unwrap();
}
fn create(f: &mut Fixture, requests: &[MemberRequest]) {
    let p = model::prepare_members(&f.s, f.s.revision(), actor(), requests, None).unwrap();
    checked(f, p.prepared);
}
fn connect(f: &mut Fixture, name: &str, kind: ConnectionKind, members: [EntityId; 2], gap: f64) {
    let (_, p) = model::prepare_connection(
        &f.s,
        f.s.revision(),
        actor(),
        name,
        &ConnectionDefinition {
            trim_to_stock: false,
            kind,
            members,
            gap: (gap != 0.).then(|| length(gap)),
        },
    )
    .unwrap();
    checked(f, p);
}
/// Add a profile stock to the fixture's Project.
fn profile_stock(
    f: &mut Fixture,
    name: &str,
    shape: ProfileShape,
    size: [f64; 2],
    wall: Option<f64>,
    saw_kerf_mm: Option<f64>,
) -> EntityId {
    let entity = LibraryDefinition::Stock(Stock {
        material: f.steel,
        paneling: None,
        specification: StockKind::Profile {
            standard_size: None,
            designation: name.into(),
            length_mm: 6000.,
            width_mm: size[0],
            height_mm: size[1],
            wall_mm: wall,
            shape,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            saw_kerf_mm,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap();
    let id = entity.id;
    let prepared = prepare_library(&f.s, f.s.revision(), actor(), &[entity]).unwrap();
    f.s.commit(prepared).unwrap();
    id
}
fn compile(f: &Fixture) -> Model {
    Compiler::default()
        .compile(f.s.document(), f.s.revision())
        .unwrap()
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The closed-form saddle of a round branch of outside radius `r` on an
/// envelope cylinder of radius `rc`: the generator at `e(θ)` leaves the
/// envelope at `t0 = (r cos cos θ' + sqrt(rc² - r² sin² θ')) / sin` along
/// the branch axis from where the axes meet, with `θ'` measured from the
/// envelope axis' component across the branch axis.
fn closed_form(t: &CopeTemplate, envelope_axis: [f64; 3], r: f64, rc: f64) -> Vec<f64> {
    let a = t.into_tube;
    let cos = dot(a, envelope_axis);
    let across: [f64; 3] = std::array::from_fn(|i| envelope_axis[i] - cos * a[i]);
    let sin = dot(across, across).sqrt();
    let e1 = across.map(|v| v / sin);
    let e2 = cross(a, e1);
    let t0: Vec<f64> = t
        .samples
        .iter()
        .map(|s| {
            let (sn, cs) = s.angle_deg.to_radians().portable_sin_cos();
            let e: [f64; 3] =
                std::array::from_fn(|i| cs * t.zero_direction[i] + sn * t.quarter_direction[i]);
            let theta = dot(e, e2).portable_atan2(dot(e, e1));
            let st = theta.portable_sin();
            (r * cos * theta.portable_cos() + (rc * rc - r * r * st * st).sqrt()) / sin
        })
        .collect();
    let tip = t0.iter().copied().fold(f64::INFINITY, f64::min);
    t0.into_iter().map(|v| v - tip).collect()
}

/// Paper lengths of the strip's top edge on every tile page: the first
/// stroked line of each tile's content stream.
fn printed_strip_width(pdf: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(pdf);
    let mut width = 0.;
    for stream in text.split("stream\n").skip(1) {
        let stream = stream.split("endstream").next().unwrap();
        if !stream.contains("Tile ") {
            continue;
        }
        // "1 J 1 j" then the top border: "<w> w [] 0 d x0 y0 m x1 y1 l S".
        let line = stream.lines().nth(1).unwrap();
        let words: Vec<&str> = line.split_whitespace().collect();
        let m = words.iter().position(|w| *w == "m").unwrap();
        let (x0, x1): (f64, f64) = (words[m - 2].parse().unwrap(), words[m + 1].parse().unwrap());
        width += (x1 - x0) / PT_PER_MM;
    }
    width
}

#[test]
fn cope_templates_unroll_the_exact_saddle_at_full_size() {
    let mut f = fixture();
    let r: f64 = 33.7 / 2.;
    let (c, s) = (
        60_f64.to_radians().portable_cos(),
        60_f64.to_radians().portable_sin(),
    );
    let main = MemberRequest::new("Main", points(f.chs, [0., 0., 0.], [600., 0., 0.]));
    let branch = MemberRequest::new("Branch", points(f.chs, [300., 0., 0.], [300., 0., 400.]));
    let angled = MemberRequest::new(
        "Angled",
        points(f.chs, [100., 0., 0.], [100. + 300. * c, 0., 300. * s]),
    );
    let ids = [main.body, branch.body, angled.body];
    create(&mut f, &[main, branch, angled]);
    connect(&mut f, "Saddle", ConnectionKind::Cope, [ids[1], ids[0]], 1.);
    connect(
        &mut f,
        "Angled saddle",
        ConnectionKind::Cope,
        [ids[2], ids[0]],
        0.,
    );
    let m = compile(&f);
    let templates = m.marked_cope_templates(f.s.document()).unwrap();
    assert_eq!(templates.len(), 2);
    for (t, mark) in &templates {
        let (gap, angle) = if t.part == ids[1] {
            (1., 90.)
        } else {
            (0., 60.)
        };
        assert!(mark.starts_with('M'), "{mark}");
        assert_eq!(t.end, MemberEnd::Start);
        assert!((t.branch_angle_deg - angle).abs() < 1e-9);
        assert_eq!(t.samples.len(), TEMPLATE_SAMPLES);
        // The strip is the outside circumference.
        assert_eq!(t.outside_diameter_mm, 33.7);
        assert!((t.circumference_mm - std::f64::consts::PI * 33.7).abs() < 1e-12);
        // Every sampled depth matches the closed-form saddle of the actual
        // receiving envelope, within 1e-5 mm.
        let expected = closed_form(t, [1., 0., 0.], r, r + gap);
        let worst = t
            .samples
            .iter()
            .zip(&expected)
            .map(|(s, e)| (s.depth_mm - e).abs())
            .fold(0., f64::max);
        assert!(worst <= 1e-5, "{} depth off by {worst} mm", t.name);
        // Every sample lies on the branch's outside wall and on the
        // envelope cylinder around the receiving axis.
        for s in &t.samples {
            let p = s.point_mm;
            let to_axis = (p[1] * p[1] + p[2] * p[2]).sqrt();
            assert!(
                (to_axis - (r + gap)).abs() <= 1e-5,
                "{} off the envelope",
                t.name
            );
        }
        // The deepest point of the measured solid along the axis is the
        // template's deepest depth below the tip.
        let solid = m.solid(m.snapshot().bodies[&t.part]).unwrap();
        let b = solid.bounds().unwrap();
        let tip_height = t
            .samples
            .iter()
            .map(|s| dot(s.point_mm, t.into_tube))
            .fold(f64::INFINITY, f64::min);
        if t.part == ids[1] {
            // Along +z: the solid starts at the tip.
            assert!((b.min[2] - tip_height).abs() <= 1e-5);
        }
        // The depth table runs 0° to 360° every 15°.
        let table = t.depth_table();
        assert_eq!(table.len(), 25);
        assert_eq!(table[24].2, table[0].2);
    }
    // A 90° saddle on an envelope 1 mm wider: the deepest cut is
    // rc - sqrt(rc² - r²) below the tip, at ±90° from the envelope axis.
    let (t, _) = templates.iter().find(|(t, _)| t.part == ids[1]).unwrap();
    let rc = r + 1.;
    assert!((t.max_depth_mm - (rc - (rc * rc - r * r).sqrt())).abs() <= 1e-5);

    // The 1:1 PDF prints the strip at the outside circumference.
    let refs: Vec<(&CopeTemplate, String)> =
        templates.iter().map(|(t, m)| (t, m.clone())).collect();
    let pdf = frame_outputs::templates_pdf(&refs[..1], "Cope templates");
    assert!(pdf.starts_with(b"%PDF-1.4"));
    let printed = printed_strip_width(&pdf);
    assert!(
        (printed - refs[0].0.circumference_mm).abs() <= 1e-5,
        "printed {printed} mm, circumference {} mm",
        refs[0].0.circumference_mm
    );
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("PRINT AT 100 %"));
    assert!(text.contains("Check: 100 mm"));
}

/// A small welded frame: two SHS rails mitred at a corner, a square-cut
/// SHS rail, and a CHS brace coped onto a CHS main.
struct Frame {
    f: Fixture,
    shs: EntityId,
    members: Vec<EntityId>,
}
fn welded_frame(kerf: Option<f64>) -> Frame {
    let mut f = fixture();
    let shs = profile_stock(
        &mut f,
        "SHS 40×40×2 kerf",
        ProfileShape::Rectangular,
        [40.; 2],
        Some(2.),
        kerf,
    );
    let requests = [
        MemberRequest::new("Rail A", points(shs, [0., 0., 0.], [1000., 0., 0.])),
        MemberRequest::new("Rail B", points(shs, [1000., 0., 0.], [1000., 800., 0.])),
        MemberRequest::new("Rail C", points(shs, [0., 1200., 0.], [1000., 1200., 0.])),
        MemberRequest::new("Main", points(f.chs, [0., 2000., 0.], [600., 2000., 0.])),
        MemberRequest::new(
            "Brace",
            points(f.chs, [300., 2000., 0.], [300., 2000., 400.]),
        ),
    ];
    let members: Vec<EntityId> = requests.iter().map(|r| r.body).collect();
    create(&mut f, &requests);
    connect(
        &mut f,
        "Corner",
        ConnectionKind::Miter,
        [members[0], members[1]],
        0.,
    );
    connect(
        &mut f,
        "Saddle",
        ConnectionKind::Cope,
        [members[4], members[3]],
        0.,
    );
    Frame { f, shs, members }
}

#[test]
fn bar_nesting_uses_the_stock_kerf() {
    let frame = welded_frame(Some(5.));
    let m = compile(&frame.f);
    let plans = m.bar_nesting(frame.f.s.document()).unwrap();
    let shs = plans.iter().find(|p| p.stock == frame.shs).unwrap();
    assert_eq!(shs.kerf_mm, 5.);
    assert!(!shs.default_kerf);
    let list = m.member_cut_list(frame.f.s.document()).unwrap();
    let lengths: Vec<f64> = list
        .iter()
        .filter(|r| r.stock == frame.shs)
        .map(|r| r.length_mm)
        .collect();
    assert_eq!(lengths.len(), 3);
    let placed: usize = shs.bars.iter().map(|b| b.pieces.len()).sum();
    assert_eq!(placed, 3);
    // Each bar: pieces + one kerf per cut (the last may end at the bar end)
    // + offcut = bar length.
    for b in &shs.bars {
        let pieces: f64 = b.pieces.iter().map(|p| p.length_mm).sum();
        assert!((pieces + b.kerf_total_mm + b.offcut_mm - 6000.).abs() < 1e-9);
        assert!((b.kerf_total_mm - 5. * b.pieces.len() as f64).abs() < 1e-9);
    }
    // The CHS stock keeps the 3 mm default.
    let chs = plans.iter().find(|p| p.stock == frame.f.chs).unwrap();
    assert!(chs.default_kerf);
    assert_eq!(chs.kerf_mm, 3.);
    // Without a stock kerf the default applies.
    let frame = welded_frame(None);
    let m = compile(&frame.f);
    let plans = m.bar_nesting(frame.f.s.document()).unwrap();
    assert_eq!(
        plans.iter().find(|p| p.stock == frame.shs).unwrap().kerf_mm,
        3.
    );
}

fn sheet_rows(page: &multicad_core::drawings::Page) -> Vec<Vec<String>> {
    page.annotations
        .iter()
        .find_map(|a| match &a.kind {
            AnnotationKind::Table {
                schedule: Some(_),
                rows,
                ..
            } => Some(rows.clone()),
            _ => None,
        })
        .unwrap()
}
fn notes(page: &multicad_core::drawings::Page) -> String {
    page.annotations
        .iter()
        .filter_map(|a| match &a.kind {
            AnnotationKind::Note { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_cutting_sheet_lists_every_cut_group_and_follows_edits() {
    let mut frame = welded_frame(None);
    let m = compile(&frame.f);
    let document = frame.f.s.document().clone();
    let list = m.member_cut_list(&document).unwrap();
    let groups = multicad_model::group_cuts(&list);
    let page = m
        .cutting_sheet(&document, frame.f.s.revision(), None, "1")
        .unwrap();
    assert_eq!(page.info.title, frame_outputs::CUTTING_SHEET_TITLE);
    multicad_core::drawings::DrawingBook {
        pages: vec![page.clone()],
    }
    .validate()
    .unwrap();
    // The linked cut-list table has one row per cut group with its length,
    // both end cuts and the long points; it checks current.
    let rows = sheet_rows(&page);
    assert_eq!(rows.len(), groups.len());
    let schedule =
        multicad_model::schedules::member_cut_schedule(&document, frame.f.s.revision(), &groups)
            .unwrap();
    let table = page
        .annotations
        .iter()
        .find(|a| {
            matches!(
                a.kind,
                AnnotationKind::Table {
                    schedule: Some(_),
                    ..
                }
            )
        })
        .unwrap();
    schedule.check_table(&table.kind).unwrap();
    // Every cut group has an elevation row: its mark, quantity, length and
    // both ends in words.
    let text = notes(&page);
    for (i, g) in groups.iter().enumerate() {
        let mark = frame_outputs::cut_group_mark(i);
        assert!(text.contains(&format!("{mark} × {}", g.quantity)), "{text}");
        let length = format!("{:.1}", g.length_mm);
        let length = length.trim_end_matches('0').trim_end_matches('.');
        assert!(text.contains(length), "{length} missing:\n{text}");
    }
    let rail = list.iter().find(|r| r.name == "Rail A").unwrap();
    assert!(
        text.contains(&format!(
            "miter 45° · long point {}",
            rail.ends[1].long_point.unwrap().face
        )),
        "{text}"
    );
    assert!(text.contains("cope 90° onto Main"), "{text}");
    assert!(text.contains("Start: square"), "{text}");
    // The nesting table is on the page.
    assert!(page.annotations.iter().any(|a| matches!(
        &a.kind,
        AnnotationKind::Table { title, .. } if title.starts_with("Bar nesting")
    )));

    // A geometry edit: Rail C gets 250 mm longer. The placed table is now
    // stale; regenerating keeps the page and shows the new length.
    let rail_c = frame.members[2];
    let feature = model::member_feature(frame.f.s.document(), rail_c).unwrap();
    let mut definition = model::read_member(frame.f.s.document(), feature).unwrap();
    definition.path = points(frame.shs, [0., 1200., 0.], [1250., 1200., 0.]).path;
    let prepared = model::prepare_member_edit(
        &frame.f.s,
        frame.f.s.revision(),
        actor(),
        feature,
        &definition,
    )
    .unwrap();
    checked(&mut frame.f, prepared.prepared);
    let m = compile(&frame.f);
    let document = frame.f.s.document().clone();
    let groups = multicad_model::group_cuts(&m.member_cut_list(&document).unwrap());
    let fresh =
        multicad_model::schedules::member_cut_schedule(&document, frame.f.s.revision(), &groups)
            .unwrap();
    assert!(
        fresh
            .check_table(&table.kind)
            .unwrap_err()
            .contains("stale")
    );
    let again = m
        .cutting_sheet(&document, frame.f.s.revision(), Some(&page), "1")
        .unwrap();
    assert_eq!(again.id, page.id);
    let table = again
        .annotations
        .iter()
        .find(|a| {
            matches!(
                a.kind,
                AnnotationKind::Table {
                    schedule: Some(_),
                    ..
                }
            )
        })
        .unwrap();
    fresh.check_table(&table.kind).unwrap();
    assert!(notes(&again).contains("1250"), "{}", notes(&again));
}

#[test]
fn member_step_files_hold_one_member_in_its_member_frame() {
    let frame = welded_frame(None);
    let m = compile(&frame.f);
    let document = frame.f.s.document();
    let list = m.member_cut_list(document).unwrap();
    let groups = multicad_model::group_cuts(&list);
    let dir = std::env::temp_dir().join(format!("multicad-member-steps-{}", EntityId::new()));
    std::fs::create_dir_all(&dir).unwrap();
    let files = m.write_member_steps(document, &dir).unwrap();
    assert_eq!(files.len(), groups.len());
    for (i, file) in files.iter().enumerate() {
        assert_eq!(file.mark, frame_outputs::cut_group_mark(i));
        assert_eq!(file.path, dir.join(format!("{}.step", file.mark)));
        let record = list.iter().find(|r| r.part == file.part).unwrap();
        // One solid with the member's volume, axis along +X from 0 to the
        // overall length, the section centred on the axis.
        let back = Solid::read_step(&file.path, GeometryPolicy::default()).unwrap();
        assert_eq!(back.solid_count().unwrap(), 1);
        assert!((back.volume_mm3().unwrap() - record.volume_mm3).abs() <= 1e-9 * record.volume_mm3);
        let b = back.bounds().unwrap();
        assert!(
            b.min[0].abs() <= 1e-5,
            "{} starts at {}",
            file.mark,
            b.min[0]
        );
        assert!((b.max[0] - record.length_mm).abs() <= 1e-5);
        let [w, h] = record.section_mm;
        assert!((b.max[1] - b.min[1] - w).abs() <= 1e-5);
        assert!((b.max[2] - b.min[2] - h).abs() <= 1e-5);
        assert!((b.max[1] + b.min[1]).abs() <= 1e-5 && (b.max[2] + b.min[2]).abs() <= 1e-5);
    }
    // Nothing else is left in the folder.
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), files.len());
    std::fs::remove_dir_all(&dir).unwrap();
}

//! Frame fabrication outputs (CAD-443): cope wrap templates sampled from the
//! exact cut solid, the cutting sheet, bar nesting with saw kerf and
//! per-member STEP files in the member frame.
use crate::weldment::{Fixture, fixture, points};
use multicad_core::{
    commands::{Actor, Channel, Prepared},
    document::EntityId,
    drawings::pdf::PT_PER_MM,
    model::{self, ConnectionDefinition, ConnectionKind, MemberEnd, MemberRequest, length},
};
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
            kind,
            members,
            gap: (gap != 0.).then(|| length(gap)),
        },
    )
    .unwrap();
    checked(f, p);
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

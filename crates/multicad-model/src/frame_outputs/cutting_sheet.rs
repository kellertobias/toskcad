//! The cutting sheet (CAD-443): a drawing page generated from the measured
//! cut list. It holds the member cut list as a linked schedule table (so a
//! geometry edit reports it stale until the sheet is regenerated), the bar
//! nesting per stock, and one row per cut group with a small dimensioned
//! elevation of the member: both end cuts drawn at their true angle, the
//! long point marked, the overall length dimensioned, and the quantity and
//! mark. A long member is drawn with a break so both ends keep a readable
//! size; the elevation is then not to scale along its length, which the
//! dimension states. The page is regenerated in place, keeping its
//! identity, by [`cutting_sheet_page`] with the previous page.
use super::{CopeTemplate, StockNesting, cut_group_mark};
use crate::{CutGroup, MemberRecord, schedules::Schedule};
use multicad_core::{
    document::EntityId,
    drawings::{
        Annotation, AnnotationKind, DraftGeometry, Orientation, Page, PaperSize, graphic_bounds,
        sheet_graphic,
    },
    materials::ProfileShape,
    model::{ConnectionKind, MemberEnd},
    schedules::{ScheduleKind, ScheduleSpec},
};
use multicad_precision::PortableMath as _;

/// The page title that marks a generated cutting sheet.
pub const CUTTING_SHEET_TITLE: &str = "Cutting sheet";
const MARGIN: f64 = 15.;
/// Room kept free above the bottom edge for the title block.
const TITLE_ROOM: f64 = 50.;
const ROW: f64 = 26.;
/// Paper height of a drawn section.
const SECTION: f64 = 10.;
/// Paper length of each end region of a broken elevation.
const END: f64 = 55.;
const ELEVATION_X: f64 = 95.;
const ELEVATION_W: f64 = 230.;
/// Saddle samples drawn per cope.
const COPE_STEPS: usize = 72;

fn number(v: f64) -> String {
    let s = format!("{v:.1}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn note(at: [f64; 2], text: String) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Note {
            position_mm: at,
            text,
        },
    }
}
fn draft(a: [f64; 2], b: [f64; 2], width: f64) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Draft {
            geometry: DraftGeometry::Line { a, b },
            line_width_mm: width,
        },
    }
}
fn arrow(tip: [f64; 2], tail: [f64; 2]) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Leader {
            points_mm: vec![tip, tail],
            text: String::new(),
        },
    }
}

/// How one end reads in words: "square", "miter 45° · long point +y",
/// "cope 90° onto Main".
pub fn end_text(
    record: &MemberRecord,
    index: usize,
    partner: &dyn Fn(EntityId) -> String,
) -> String {
    let e = &record.ends[index];
    match e.kind {
        None => "square".into(),
        Some(kind) if !e.terminates => format!("square (continues past the {})", kind.label()),
        Some(ConnectionKind::Cope) => format!(
            "cope {}° onto {}",
            number(e.angle_deg),
            e.partner.map(partner).unwrap_or_default()
        ),
        Some(kind) if e.angle_deg <= 0.01 => format!("{} square", kind.label()),
        Some(kind) => match e.long_point {
            Some(lp) => format!(
                "{} {}° · long point {}",
                kind.label(),
                number(e.angle_deg),
                lp.face
            ),
            None => format!("{} {}°", kind.label(), number(e.angle_deg)),
        },
    }
}

/// The section extent of a record along a world direction square to its
/// axis.
fn extent(record: &MemberRecord, d: [f64; 3]) -> f64 {
    let [w, h] = record.section_mm;
    if record.shape == ProfileShape::Round {
        return w;
    }
    dot(d, record.frame.x).abs() * w + dot(d, record.frame.y).abs() * h
}

/// Axial positions from the start long point (0) of one end's cut where
/// the elevation's top (`+v`) and bottom (`-v`) silhouettes meet it, and
/// the short point of an angled cut that the view sees edge-on (dashed).
fn end_profile(
    record: &MemberRecord,
    index: usize,
    v: [f64; 3],
    template: Option<&CopeTemplate>,
) -> ([f64; 2], Option<f64>, Option<Vec<[f64; 2]>>) {
    let length = record.length_mm;
    let e = &record.ends[index];
    // Long point position and the direction into the member.
    let (long, inward) = if index == 0 { (0., 1.) } else { (length, -1.) };
    if let Some(t) = template {
        // The saddle edge projected onto the view plane: (s, v offset).
        let r = t.outside_diameter_mm / 2.;
        let curve: Vec<[f64; 2]> = (0..=COPE_STEPS)
            .map(|k| {
                let sample = &t.samples[(k * t.samples.len() / COPE_STEPS) % t.samples.len()];
                let (s, c) = sample.angle_deg.to_radians().portable_sin_cos();
                let e: [f64; 3] =
                    std::array::from_fn(|i| c * t.zero_direction[i] + s * t.quarter_direction[i]);
                [long + inward * sample.depth_mm, r * dot(e, v)]
            })
            .collect();
        let top = curve
            .iter()
            .max_by(|a, b| a[1].total_cmp(&b[1]))
            .map_or(long, |p| p[0]);
        let bottom = curve
            .iter()
            .min_by(|a, b| a[1].total_cmp(&b[1]))
            .map_or(long, |p| p[0]);
        return ([top, bottom], None, Some(curve));
    }
    let (Some(lp), true) = (e.long_point, e.terminates && e.angle_deg > 0.01) else {
        return ([long, long], None, None);
    };
    let span = extent(record, lp.direction) * e.angle_deg.to_radians().portable_tan();
    let c = dot(lp.direction, v);
    // Along v the cut runs from the long side (c > 0: top) to the short
    // side; a cut seen edge-on (c = 0) shows its long point, with the short
    // point dashed behind it.
    let top = long + inward * span * (1. - c) / 2.;
    let bottom = long + inward * span * (1. + c) / 2.;
    let hidden = (c.abs() < 1. - 1e-6).then_some(long + inward * span);
    ([top, bottom], hidden, None)
}

/// What a cutting sheet is built from, all measured from one model.
pub struct SheetSource<'a> {
    /// The member cut list schedule, placed as the linked table.
    pub schedule: &'a Schedule,
    pub records: &'a [MemberRecord],
    pub groups: &'a [CutGroup],
    pub nesting: &'a [StockNesting],
    /// The cope templates of the members.
    pub templates: &'a [CopeTemplate],
    /// The name of a partner member Part.
    pub partner: &'a dyn Fn(EntityId) -> String,
}

/// The cut-list schedule table and the rows of every cut group on one
/// page. `page` is the page to regenerate (its id and number are kept).
pub fn cutting_sheet_page(page: Option<&Page>, number_: &str, source: &SheetSource<'_>) -> Page {
    let SheetSource {
        schedule,
        records,
        groups,
        nesting,
        templates,
        partner,
    } = *source;
    let mut out = page.cloned().unwrap_or_else(|| Page::new(number_));
    out.views.clear();
    out.projections.clear();
    out.part_filters.clear();
    out.view_poses.clear();
    out.weld_symbol_views.clear();
    out.reference_image_views.clear();
    out.renders.clear();
    out.notes.clear();
    out.info.title = CUTTING_SHEET_TITLE.into();
    let mut annotations = vec![note(
        [MARGIN, MARGIN + 3.],
        format!(
            "{CUTTING_SHEET_TITLE} · revision {} · lengths in mm, long point to long point, measured from the member solids · cope templates: Export › Cope templates (1:1 PDF)",
            schedule.revision
        ),
    )];
    let table = Annotation {
        id: EntityId::new(),
        kind: schedule.placed_table(
            ScheduleSpec::new(ScheduleKind::MemberCutList),
            [MARGIN, MARGIN + 8.],
        ),
    };
    let bottom = |a: &Annotation| graphic_bounds(&sheet_graphic(a)).map_or(0., |b| b[3]);
    let mut y = bottom(&table) + 6.;
    annotations.push(table);
    // Bar nesting per stock.
    let rows: Vec<Vec<String>> = nesting
        .iter()
        .map(|n| {
            vec![
                n.designation.clone(),
                number(n.bar_length_mm),
                format!(
                    "{}{}",
                    number(n.kerf_mm),
                    if n.default_kerf { " (default)" } else { "" }
                ),
                format!("{} (≥ {})", n.bars.len(), n.lower_bound_bars),
                n.bars
                    .iter()
                    .enumerate()
                    .map(|(i, b)| {
                        format!(
                            "{}: {} · offcut {}",
                            i + 1,
                            b.summary(),
                            number(b.offcut_mm)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
                if n.too_long.is_empty() {
                    String::new()
                } else {
                    format!(
                        "too long: {}",
                        n.too_long
                            .iter()
                            .map(|p| p.name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                },
            ]
        })
        .collect();
    let nest = Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Table {
            position_mm: [MARGIN, y],
            title: "Bar nesting (first-fit decreasing, kerf per cut; ≥ lower bound)".into(),
            columns: ["Stock", "Bar", "Kerf", "Bars", "Bars and offcuts", "Notes"]
                .map(String::from)
                .to_vec(),
            widths_mm: vec![34., 14., 22., 18., 220., 40.],
            rows,
            row_height_mm: 5.,
            schedule: None,
        },
    };
    y = bottom(&nest) + 8.;
    annotations.push(nest);
    for (index, g) in groups.iter().enumerate() {
        let Some(record) = records.iter().find(|r| r.part == g.parts[0]) else {
            continue;
        };
        group_row(&mut annotations, y, index, g, record, templates, partner);
        y += ROW;
    }
    // Paper: the smallest landscape sheet that holds every row.
    let needed = y + TITLE_ROOM;
    let paper = [PaperSize::A3, PaperSize::A2, PaperSize::A1, PaperSize::A0]
        .into_iter()
        .find(|p| p.dimensions()[0] >= needed)
        .unwrap_or(PaperSize::Custom {
            width_mm: needed.ceil(),
            height_mm: 1189.,
        });
    out.settings.paper = paper;
    out.settings.orientation = Orientation::Landscape;
    out.annotations = annotations;
    out
}

fn group_row(
    out: &mut Vec<Annotation>,
    y: f64,
    index: usize,
    g: &CutGroup,
    record: &MemberRecord,
    templates: &[CopeTemplate],
    partner: &dyn Fn(EntityId) -> String,
) {
    let mark = cut_group_mark(index);
    out.push(note(
        [MARGIN, y + 4.],
        format!(
            "{mark} × {}\n{}\n{}",
            g.quantity,
            g.designation,
            g.names.join(", ").chars().take(40).collect::<String>()
        ),
    ));
    // The view: the axis to the right, `v` up — the start end's long-point
    // direction, else the end's, else the section height.
    let v = record.ends[0]
        .long_point
        .or(record.ends[1].long_point)
        .map_or(record.frame.y, |lp| lp.direction);
    let h = extent(record, v);
    let k = SECTION / h;
    let length = record.length_mm;
    let broken = k * length > ELEVATION_W;
    let x0 = ELEVATION_X;
    let x1 = if broken {
        x0 + ELEVATION_W
    } else {
        x0 + k * length
    };
    let x = |s: f64| {
        if !broken || s <= length / 2. {
            x0 + k * s
        } else {
            x1 - k * (length - s)
        }
    };
    let mid = y + 8.;
    let yv = |offset: f64| mid - k * offset;
    let template = |end: MemberEnd| {
        templates
            .iter()
            .find(|t| t.part == record.part && t.end == end)
    };
    let starts = end_profile(record, 0, v, template(MemberEnd::Start));
    let ends = end_profile(record, 1, v, template(MemberEnd::End));
    let (top, bot) = (yv(h / 2.), yv(-h / 2.));
    // Silhouettes, broken in the middle of a long member.
    let (break_a, break_b) = (x0 + END, x1 - END);
    for (s0, s1, yy) in [(starts.0[0], ends.0[0], top), (starts.0[1], ends.0[1], bot)] {
        if broken {
            out.push(draft([x(s0), yy], [break_a, yy], 0.35));
            out.push(draft([break_b, yy], [x(s1), yy], 0.35));
        } else {
            out.push(draft([x(s0), yy], [x(s1), yy], 0.35));
        }
    }
    if broken {
        for bx in [break_a, break_b] {
            let z = [
                [bx, top - 1.],
                [bx + 1.5, mid - 2.],
                [bx - 1.5, mid + 2.],
                [bx, bot + 1.],
            ];
            for pair in z.windows(2) {
                out.push(draft(pair[0], pair[1], 0.18));
            }
        }
    }
    for profile in [&starts, &ends] {
        match &profile.2 {
            Some(curve) => {
                for pair in curve.windows(2) {
                    out.push(draft(
                        [x(pair[0][0]), yv(pair[0][1])],
                        [x(pair[1][0]), yv(pair[1][1])],
                        0.35,
                    ));
                }
            }
            None => out.push(draft([x(profile.0[0]), top], [x(profile.0[1]), bot], 0.35)),
        }
        if let Some(hidden) = profile.1 {
            // Dashed short point: three dashes.
            for i in 0..3 {
                let t = |j: f64| top + (bot - top) * j;
                let (a, b) = (i as f64 / 3., (i as f64 + 0.6) / 3.);
                out.push(draft([x(hidden), t(a)], [x(hidden), t(b)], 0.18));
            }
        }
    }
    // Long points: a small triangle under each angled plane-cut end's long
    // side in this view.
    for (i, s) in [(0, 0.), (1, length)] {
        if record.ends[i].long_point.is_some() {
            let px = x(s);
            out.push(draft([px, top - 1.], [px - 1.2, top - 3.], 0.25));
            out.push(draft([px - 1.2, top - 3.], [px + 1.2, top - 3.], 0.25));
            out.push(draft([px + 1.2, top - 3.], [px, top - 1.], 0.25));
        }
    }
    // Overall length: extension lines at both long points and a dimension
    // line with arrows.
    let dim = bot + 5.;
    let (xa, xb) = (x(0.), x(length));
    out.push(draft([xa, bot + 1.], [xa, dim + 1.5], 0.18));
    out.push(draft([xb, bot + 1.], [xb, dim + 1.5], 0.18));
    let centre = (xa + xb) / 2.;
    out.push(arrow([xa, dim], [centre, dim]));
    out.push(arrow([xb, dim], [centre, dim]));
    out.push(note(
        [centre - 10., dim - 0.8],
        format!(
            "{}{}",
            number(length),
            if broken { " (broken view)" } else { "" }
        ),
    ));
    // Both ends in words.
    out.push(note(
        [ELEVATION_X + ELEVATION_W + 8., y + 4.],
        format!(
            "Start: {}\nEnd: {}{}",
            end_text(record, 0, partner),
            end_text(record, 1, partner),
            g.long_points
                .map(|p| format!("\nLong points: {p}"))
                .unwrap_or_default()
        ),
    ));
}

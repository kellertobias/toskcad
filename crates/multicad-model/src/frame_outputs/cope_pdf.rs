//! 1:1 printable cope wrap templates. Each template is laid out on A4
//! landscape pages in paper millimeters; a strip wider or taller than one
//! page continues on further pages, each showing its angle range and the
//! joining edges. Every page carries a 100 mm check bar, and the last page
//! of each template the depth-per-angle table.
use super::cope_template::{CopeTemplate, TABLE_STEP_DEG};
use multicad_core::model::MemberEnd;
use multicad_core::{
    document::EntityId,
    drawings::render::{Layer, PageRender, Polyline, Text},
};

/// A4 landscape.
pub const TEMPLATE_PAGE_MM: [f64; 2] = [297., 210.];
const MARGIN_MM: f64 = 12.;
/// Where the strip starts on paper, below the header.
const STRIP_TOP_MM: f64 = 46.;
/// Paper room of one strip tile.
const TILE_MM: [f64; 2] = [
    TEMPLATE_PAGE_MM[0] - 2. * MARGIN_MM,
    TEMPLATE_PAGE_MM[1] - STRIP_TOP_MM - MARGIN_MM - 8.,
];
/// Strip below the deepest cut, for the square reference edge.
pub const REFERENCE_BAND_MM: f64 = 20.;
const TEXT_MM: f64 = 3.;
const LINE: f64 = 0.25;
const CUT_LINE: f64 = 0.5;

/// The strip of one template in template millimeters (x along the
/// circumference from 0°, y depth below the tube end): the cut line, closed
/// at 360°.
pub fn cut_line(t: &CopeTemplate) -> Vec<[f64; 2]> {
    let mut points: Vec<[f64; 2]> = t.samples.iter().map(|s| [s.arc_mm, s.depth_mm]).collect();
    points.push([t.circumference_mm, t.samples[0].depth_mm]);
    points
}

/// The part of a polyline with `lo <= x <= hi`, cut where it crosses.
fn clip(points: &[[f64; 2]], lo: f64, hi: f64) -> Vec<[f64; 2]> {
    let mut out = vec![];
    let at = |a: [f64; 2], b: [f64; 2], x: f64| {
        let t = (x - a[0]) / (b[0] - a[0]);
        [x, a[1] + t * (b[1] - a[1])]
    };
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if b[0] < lo || a[0] > hi {
            continue;
        }
        let start = if a[0] < lo { at(a, b, lo) } else { a };
        let end = if b[0] > hi { at(a, b, hi) } else { b };
        if out.last() != Some(&start) {
            out.push(start);
        }
        out.push(end);
    }
    out
}

fn line(layer: Layer, points: Vec<[f64; 2]>, width_mm: f64, dashed: bool) -> Polyline {
    Polyline {
        color_rgb: None,
        layer,
        points,
        closed: false,
        width_mm,
        dashed,
    }
}
fn text(page: &mut PageRender, at: [f64; 2], height_mm: f64, value: String) {
    page.texts.push(Text {
        layer: Layer::Note,
        at,
        height_mm,
        angle_deg: 0.,
        text: value,
    });
}
fn number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}
fn end_label(end: MemberEnd) -> &'static str {
    match end {
        MemberEnd::Start => "start",
        MemberEnd::End => "end",
    }
}

/// The pages of one template. `mark` is its cut-group mark.
pub fn template_pages(t: &CopeTemplate, mark: &str) -> Vec<PageRender> {
    let width = t.circumference_mm;
    let height = t.max_depth_mm + REFERENCE_BAND_MM;
    let columns = (width / TILE_MM[0]).ceil().max(1.) as usize;
    let rows = (height / TILE_MM[1]).ceil().max(1.) as usize;
    let tile = [width / columns as f64, height / rows as f64];
    let cut = cut_line(t);
    let total = columns * rows + 1;
    let mut pages = vec![];
    let origin = [MARGIN_MM, STRIP_TOP_MM];
    for row in 0..rows {
        for column in 0..columns {
            let (u0, u1) = (tile[0] * column as f64, tile[0] * (column + 1) as f64);
            let (v0, v1) = (tile[1] * row as f64, tile[1] * (row + 1) as f64);
            let paper = |p: [f64; 2]| [origin[0] + p[0] - u0, origin[1] + p[1] - v0];
            let mut page = PageRender {
                id: EntityId::new(),
                number: format!("{}", pages.len() + 1),
                title: format!("Cope template {mark} {}", t.name),
                size_mm: TEMPLATE_PAGE_MM,
                ..PageRender::default()
            };
            header(&mut page, t, mark, pages.len() + 1, total);
            text(
                &mut page,
                [MARGIN_MM, 40.],
                TEXT_MM,
                format!(
                    "Tile {}/{}: {}° to {}°, depth {} to {} mm",
                    pages.len() + 1,
                    columns * rows,
                    number(u0 / width * 360.),
                    number(u1 / width * 360.),
                    number(v0),
                    number(v1)
                ),
            );
            // The strip edges: solid where the strip ends, dashed where the
            // next tile joins.
            let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]].map(paper);
            let edges = [
                (corners[0], corners[1], row > 0),
                (corners[1], corners[2], column + 1 < columns),
                (corners[2], corners[3], row + 1 < rows),
                (corners[3], corners[0], column > 0),
            ];
            for (a, b, joins) in edges {
                page.polylines
                    .push(line(Layer::Border, vec![a, b], LINE, joins));
            }
            // Angle lines every 15°: dashed guides, labelled at the top.
            let steps = (360. / TABLE_STEP_DEG).round() as usize;
            for k in 0..=steps {
                let u = width * k as f64 / steps as f64;
                if u < u0 - 1e-9 || u > u1 + 1e-9 {
                    continue;
                }
                let quarter = k % (steps / 4) == 0;
                page.polylines.push(line(
                    Layer::Draft,
                    vec![paper([u, v0]), paper([u, v1])],
                    if quarter { LINE } else { 0.13 },
                    !quarter,
                ));
                if row == 0 {
                    let at = paper([u, v0]);
                    text(
                        &mut page,
                        [at[0] + 0.6, at[1] - 1.],
                        2.5,
                        format!("{}°", number(k as f64 * TABLE_STEP_DEG)),
                    );
                }
            }
            // The cut line, clipped to the tile in both directions.
            let along = clip(&cut, u0, u1);
            let mut run: Vec<[f64; 2]> = vec![];
            for p in along {
                if (v0 - 1e-9..=v1 + 1e-9).contains(&p[1]) {
                    run.push(paper(p));
                } else if run.len() > 1 {
                    page.polylines.push(line(
                        Layer::Visible,
                        std::mem::take(&mut run),
                        CUT_LINE,
                        false,
                    ));
                } else {
                    run.clear();
                }
            }
            if run.len() > 1 {
                page.polylines
                    .push(line(Layer::Visible, run, CUT_LINE, false));
            }
            check_bar(&mut page);
            pages.push(page);
        }
    }
    pages.push(table_page(t, mark, total));
    pages
}

fn header(page: &mut PageRender, t: &CopeTemplate, mark: &str, number_: usize, total: usize) {
    text(
        page,
        [MARGIN_MM, 16.],
        4.,
        format!(
            "Cope wrap template {mark} · {} {} end · page {number_}/{total} · PRINT AT 100 % (no fit to page)",
            t.name,
            end_label(t.end)
        ),
    );
    text(
        page,
        [MARGIN_MM, 23.],
        TEXT_MM,
        format!(
            "{} · outside Ø {} mm · strip width = circumference {} mm · branch angle {}° · deepest cut {} mm at {}°",
            t.designation,
            number(t.outside_diameter_mm),
            number(t.circumference_mm),
            number(t.branch_angle_deg),
            number(t.max_depth_mm),
            number(t.deepest_angle_deg)
        ),
    );
    text(
        page,
        [MARGIN_MM, 29.],
        TEXT_MM,
        "Wrap print side out with the top edge on the square tube end (the tip, depth 0) and the 0° line on the section +x face; angles run toward +y. Cut on the heavy line.".into(),
    );
    text(
        page,
        [MARGIN_MM, 34.],
        TEXT_MM,
        "Sampled from the exact cut solid every 0.5°; the 360° edge meets the 0° edge.".into(),
    );
}

/// A 100 mm bar to check the print scale.
fn check_bar(page: &mut PageRender) {
    let y = TEMPLATE_PAGE_MM[1] - MARGIN_MM;
    let x = TEMPLATE_PAGE_MM[0] - MARGIN_MM - 100.;
    page.polylines.push(line(
        Layer::Border,
        vec![[x, y], [x + 100., y]],
        LINE,
        false,
    ));
    for k in 0..=10 {
        let tick = if k % 5 == 0 { 3. } else { 1.5 };
        let at = x + 10. * k as f64;
        page.polylines.push(line(
            Layer::Border,
            vec![[at, y], [at, y - tick]],
            LINE,
            false,
        ));
    }
    text(page, [x, y - 4.], 2.5, "Check: 100 mm".into());
}

fn table_page(t: &CopeTemplate, mark: &str, total: usize) -> PageRender {
    let mut page = PageRender {
        id: EntityId::new(),
        number: format!("{total}"),
        title: format!("Cope depth table {mark} {}", t.name),
        size_mm: TEMPLATE_PAGE_MM,
        ..PageRender::default()
    };
    header(&mut page, t, mark, total, total);
    text(
        &mut page,
        [MARGIN_MM, 42.],
        TEXT_MM,
        "Cut depth per angle, measured along the tube from the tube end through the tip; arc = distance around the outside from 0°".into(),
    );
    let rows = t.depth_table();
    let per_column = rows.len().div_ceil(3);
    for (i, (angle, arc, depth)) in rows.iter().enumerate() {
        let column = (i / per_column) as f64;
        let row = (i % per_column) as f64;
        let x = MARGIN_MM + 90. * column;
        let y = 52. + 6. * row;
        if row == 0. {
            text(
                &mut page,
                [x, y - 4.],
                TEXT_MM,
                "Angle    Arc mm    Depth mm".into(),
            );
        }
        text(
            &mut page,
            [x, y + 2.],
            TEXT_MM,
            format!("{:>5}°  {:>8.2}  {:>9.3}", number(*angle), arc, depth),
        );
    }
    check_bar(&mut page);
    page
}

/// One PDF of templates, in order, each with its cut-group mark.
pub fn templates_pdf(templates: &[(&CopeTemplate, String)], title: &str) -> Vec<u8> {
    let pages: Vec<PageRender> = templates
        .iter()
        .flat_map(|(t, mark)| template_pages(t, mark))
        .collect();
    multicad_core::drawings::pdf::render_template_pdf(&pages, title)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame_outputs::{CopeSample, TEMPLATE_SAMPLES};
    use multicad_core::drawings::pdf::PT_PER_MM;
    use multicad_precision::PortableMath as _;

    /// Equal tubes at 90°: the cut hangs `r |cos θ|` below the tip.
    fn template(diameter: f64, stretch: f64) -> CopeTemplate {
        let r = diameter / 2.;
        let samples: Vec<CopeSample> = (0..TEMPLATE_SAMPLES)
            .map(|k| {
                let theta = std::f64::consts::TAU * k as f64 / TEMPLATE_SAMPLES as f64;
                CopeSample {
                    angle_deg: theta.to_degrees(),
                    arc_mm: r * theta,
                    depth_mm: stretch * r * theta.portable_cos().abs(),
                    point_mm: [0.; 3],
                }
            })
            .collect();
        CopeTemplate {
            part: EntityId::new(),
            name: "Branch".into(),
            stock: EntityId::new(),
            designation: "CHS".into(),
            end: MemberEnd::Start,
            connection: EntityId::new(),
            partner: None,
            branch_angle_deg: 90.,
            outside_diameter_mm: diameter,
            circumference_mm: std::f64::consts::TAU * r,
            max_depth_mm: stretch * r,
            tip_angle_deg: 90.,
            deepest_angle_deg: 0.,
            into_tube: [0., 0., 1.],
            zero_direction: [1., 0., 0.],
            quarter_direction: [0., 1., 0.],
            samples,
        }
    }
    /// Printed widths of every tile's top strip edge, and the tile count.
    fn printed(pdf: &[u8]) -> (f64, usize) {
        let text = String::from_utf8_lossy(pdf);
        let (mut width, mut tiles) = (0., 0);
        for stream in text.split("stream\n").skip(1) {
            let stream = stream.split("endstream").next().unwrap();
            if !stream.contains("(Tile ") {
                continue;
            }
            tiles += 1;
            // Tiles of the first row start their content with the top edge.
            if !stream.contains("depth 0 to") {
                continue;
            }
            let line = stream.lines().nth(1).unwrap();
            let words: Vec<&str> = line.split_whitespace().collect();
            let m = words.iter().position(|w| *w == "m").unwrap();
            let (x0, x1): (f64, f64) =
                (words[m - 2].parse().unwrap(), words[m + 1].parse().unwrap());
            width += (x1 - x0) / PT_PER_MM;
        }
        (width, tiles)
    }

    #[test]
    fn wide_and_deep_strips_tile_at_full_size() {
        // A 114.3 mm tube: its 359 mm strip takes two A4 tiles side by side.
        let t = template(114.3, 1.);
        let pages = template_pages(&t, "M1");
        assert_eq!(pages.len(), 3);
        assert!(pages.iter().all(|p| p.size_mm == TEMPLATE_PAGE_MM));
        let pdf = templates_pdf(&[(&t, "M1".into())], "Cope templates");
        let (width, tiles) = printed(&pdf);
        assert_eq!(tiles, 2);
        assert!((width - t.circumference_mm).abs() <= 1e-5, "{width}");
        // A strip deeper than a tile continues on a second row.
        let t = template(60.3, 6.);
        let pages = template_pages(&t, "M2");
        assert_eq!(pages.len(), 3);
        let pdf = templates_pdf(&[(&t, "M2".into())], "Cope templates");
        let (width, tiles) = printed(&pdf);
        assert_eq!(tiles, 2);
        assert!((width - t.circumference_mm).abs() <= 1e-5, "{width}");
        // The cut line stays inside each tile.
        for page in &pages[..2] {
            for poly in page.polylines.iter().filter(|p| p.layer == Layer::Visible) {
                for p in &poly.points {
                    assert!(p[0] >= MARGIN_MM - 1e-9 && p[0] <= MARGIN_MM + TILE_MM[0] + 1e-9);
                    assert!(
                        p[1] >= STRIP_TOP_MM - 1e-9 && p[1] <= STRIP_TOP_MM + TILE_MM[1] + 1e-9
                    );
                }
            }
        }
    }

    #[test]
    fn clipping_keeps_the_line_inside_the_range() {
        let line = [[0., 0.], [10., 10.], [20., 0.]];
        assert_eq!(clip(&line, 5., 15.), vec![[5., 5.], [10., 10.], [15., 5.]]);
        assert!(clip(&line, 30., 40.).is_empty());
    }
}

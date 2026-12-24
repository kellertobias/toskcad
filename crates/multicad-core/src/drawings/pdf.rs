//! Multi-page vector PDF from shared page renders. Each drawing page becomes
//! one PDF page at its paper size and orientation; geometry stays vector and
//! text uses the standard Courier font, matching the monospaced layout.
//! Output is deterministic: no timestamps or random identifiers.
use super::DrawingEvaluation;
use super::render::{Fill, PageRender, render_page};
use crate::document::{Document, EntityId};
use multicad_precision::PortableMath as _;
use std::fmt::Write;

/// PDF points per millimeter.
pub const PT_PER_MM: f64 = 72. / 25.4;
/// Arc segments per full turn when arcs are written as polylines.
const ARC_SEGMENTS: f64 = 96.;

/// Coordinate steps per PDF point of ordinary drawing output.
const DRAWING_STEPS: f64 = 1000.;
/// Coordinate steps per PDF point of 1:1 shop templates: 1e-5 pt is
/// 3.5e-6 mm, below the 1e-5 mm uncertainty of the template geometry.
const TEMPLATE_STEPS: f64 = 100_000.;

fn rounded(v: f64, steps: f64) -> String {
    let r = (v * steps).round() / steps;
    if r == 0. { "0".into() } else { format!("{r}") }
}
fn n(v: f64) -> String {
    rounded(v, DRAWING_STEPS)
}
fn paint_color(path: String, rgb: Option<[u8; 3]>, operator: &str) -> String {
    let Some(rgb) = rgb else {
        return path;
    };
    let [r, g, b] = rgb.map(|value| n(f64::from(value) / 255.));
    format!("q {r} {g} {b} {operator} {path} Q")
}
/// WinAnsi bytes for a PDF literal string, escaping delimiters. Characters
/// outside WinAnsi become '?'.
fn literal(text: &str) -> Vec<u8> {
    let mut out = vec![b'('];
    for c in text.chars() {
        let byte = match c {
            '(' | ')' | '\\' => {
                out.push(b'\\');
                c as u8
            }
            ' '..='~' => c as u8,
            '°' => 0xB0,
            'Ø' => 0xD8,
            'ø' => 0xF8,
            '±' => 0xB1,
            '·' => 0xB7,
            '×' => 0xD7,
            '—' => 0x97,
            '–' => 0x96,
            'µ' => 0xB5,
            '²' => 0xB2,
            '³' => 0xB3,
            c if (0xA0..=0xFF).contains(&(c as u32)) => c as u32 as u8,
            _ => b'?',
        };
        out.push(byte);
    }
    out.push(b')');
    out
}

fn content(page: &PageRender, steps: f64) -> Vec<u8> {
    let h = page.size_mm[1];
    let n = |v: f64| rounded(v, steps);
    let p = |q: [f64; 2]| format!("{} {}", n(q[0] * PT_PER_MM), n((h - q[1]) * PT_PER_MM));
    let mut out = Vec::new();
    let mut line = |s: String| {
        out.extend(s.as_bytes());
        out.push(b'\n');
    };
    line("1 J 1 j".into());
    for (i, image) in page.images.iter().enumerate() {
        let [tl, tr, _, bl] = image.corners_mm;
        let delta = |a: [f64; 2], b: [f64; 2]| {
            format!(
                "{} {}",
                n((a[0] - b[0]) * PT_PER_MM),
                n((b[1] - a[1]) * PT_PER_MM)
            )
        };
        line(format!(
            "q {} {} {} cm /Ref{i} Do Q",
            delta(tr, tl),
            delta(tl, bl),
            p(bl)
        ));
    }
    let fill_path = |batch: &[Fill]| {
        let mut path = String::new();
        for fill in batch {
            let _ = write!(path, "{} m", p(fill.points[0]));
            for q in &fill.points[1..] {
                let _ = write!(path, " {} l", p(*q));
            }
            path.push_str(" h ");
        }
        path.push('f');
        paint_color(path, batch[0].color_rgb, "rg")
    };
    for batch in page.hatch_batches() {
        line(fill_path(batch));
    }
    for poly in page.paint_lines() {
        if poly.points.len() < 2 {
            continue;
        }
        let dash = if poly.dashed {
            format!("[{} {}] 0 d", n(3. * PT_PER_MM), n(1.5 * PT_PER_MM))
        } else {
            "[] 0 d".into()
        };
        let mut path = format!(
            "{} w {dash} {} m",
            n(poly.width_mm * PT_PER_MM),
            p(poly.points[0])
        );
        for q in &poly.points[1..] {
            let _ = write!(path, " {} l", p(*q));
        }
        path.push_str(if poly.closed { " s" } else { " S" });
        line(paint_color(path, poly.color_rgb, "RG"));
    }
    for arc in &page.arcs {
        let sweep = arc.end_rad - arc.start_rad;
        let steps = ((sweep.abs() / std::f64::consts::TAU) * ARC_SEGMENTS)
            .ceil()
            .max(4.) as usize;
        let at = |t: f64| {
            let a = arc.start_rad + sweep * t;
            [
                arc.center[0] + arc.radius_mm * a.portable_cos(),
                arc.center[1] + arc.radius_mm * a.portable_sin(),
            ]
        };
        let mut path = format!("{} w [] 0 d {} m", n(arc.width_mm * PT_PER_MM), p(at(0.)));
        for i in 1..=steps {
            let _ = write!(path, " {} l", p(at(i as f64 / steps as f64)));
        }
        path.push_str(" S");
        line(path);
    }
    for fill in page.foreground_fills() {
        line(fill_path(std::slice::from_ref(fill)));
    }
    for r in &page.logos {
        line(format!(
            "q {} 0 0 {} {} cm /Logo Do Q",
            n((r[2] - r[0]) * PT_PER_MM),
            n((r[3] - r[1]) * PT_PER_MM),
            p([r[0], r[3]])
        ));
    }
    for text in &page.texts {
        // Clockwise on paper is clockwise on the page: negate for y up.
        let (s, c) = (-text.angle_deg).to_radians().portable_sin_cos();
        let mut op = format!(
            "BT /F1 {} Tf {} {} {} {} {} Tm ",
            n(text.height_mm * PT_PER_MM),
            n(c),
            n(s),
            n(-s),
            n(c),
            p(text.at)
        )
        .into_bytes();
        op.extend(literal(&text.text));
        op.extend(b" Tj ET");
        out.extend(op);
        out.push(b'\n');
    }
    out
}

/// The bundled logo as an RGB image XObject. The PNG's zlib data is reused
/// unchanged with PNG predictors, so no pixels are resampled or recompressed.
fn logo_image() -> Vec<u8> {
    let [w, h] = super::logo_size();
    let data = super::logo_idat();
    let mut object = format!(
        "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 /BitsPerComponent 8 /Columns {w} >> /Length {} >>\nstream\n",
        data.len()
    )
    .into_bytes();
    object.extend(data);
    object.extend(b"\nendstream");
    object
}

/// A PDF document from page renders, in the given order.
pub fn render_pdf(pages: &[PageRender], title: &str) -> Vec<u8> {
    write_pdf(pages, title, DRAWING_STEPS)
}

/// A PDF document of 1:1 shop templates: as [`render_pdf`], with page
/// coordinates written to 1e-5 pt so that printed lengths keep the
/// template's 1e-5 mm accuracy in the file.
pub fn render_template_pdf(pages: &[PageRender], title: &str) -> Vec<u8> {
    write_pdf(pages, title, TEMPLATE_STEPS)
}

fn image_objects(image: &super::render::PaperImage, mask: usize) -> [Vec<u8>; 2] {
    let [w, h] = image.size;
    let mut alpha = Vec::with_capacity(image.rgba.len() / 4);
    let mut rgb = Vec::with_capacity(alpha.capacity() * 3);
    for [r, g, b, a] in image.rgba.as_chunks::<4>().0 {
        rgb.extend([*r, *g, *b]);
        alpha.push((f32::from(*a) * image.opacity).round() as u8);
    }
    let stream = |space: &str, data: &[u8], extra: &str| {
        let bytes = miniz_oxide::deflate::compress_to_vec_zlib(data, 4);
        let mut object=format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /{space} /BitsPerComponent 8 /Filter /FlateDecode {extra}/Length {} >>\nstream\n",bytes.len()).into_bytes();
        object.extend(bytes);
        object.extend(b"\nendstream");
        object
    };
    [
        stream("DeviceGray", &alpha, ""),
        stream("DeviceRGB", &rgb, &format!("/SMask {mask} 0 R ")),
    ]
}

fn write_pdf(pages: &[PageRender], title: &str, steps: f64) -> Vec<u8> {
    let mut objects: Vec<Vec<u8>> = vec![];
    // 1 catalog, 2 page tree, 3 font, 4 info, then a page and content per page.
    let kids: Vec<String> = (0..pages.len())
        .map(|i| format!("{} 0 R", 5 + 2 * i))
        .collect();
    objects.push(b"<< /Type /Catalog /Pages 2 0 R >>".to_vec());
    objects.push(
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            kids.join(" "),
            pages.len()
        )
        .into_bytes(),
    );
    objects.push(
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Courier /Encoding /WinAnsiEncoding >>".to_vec(),
    );
    let mut info = b"<< /Producer (MultiCAD) /Title ".to_vec();
    info.extend(literal(title));
    info.extend(b" >>");
    objects.push(info);
    // One shared logo image after the pages, when any page shows it.
    let logo = 5 + 2 * pages.len();
    let has_logo = pages.iter().any(|p| !p.logos.is_empty());
    let mut resources = Vec::new();
    let mut shared = std::collections::BTreeMap::new();
    for (i, page) in pages.iter().enumerate() {
        let [w, h] = page.size_mm.map(|v| v * PT_PER_MM);
        let mut names = String::new();
        if !page.logos.is_empty() {
            let _ = write!(names, " /Logo {logo} 0 R");
        }
        for (index, image) in page.images.iter().enumerate() {
            let object = shared
                .entry((image.hash, image.opacity.to_bits()))
                .or_insert_with(|| {
                    let mask = logo + usize::from(has_logo) + resources.len();
                    resources.extend(image_objects(image, mask));
                    mask + 1
                });
            let _ = write!(names, " /Ref{index} {object} 0 R");
        }
        let xobject = if names.is_empty() {
            String::new()
        } else {
            format!(" /XObject <<{names} >>")
        };
        objects.push(
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Resources << /Font << /F1 3 0 R >>{xobject} >> /Contents {} 0 R >>",
                n(w),
                n(h),
                6 + 2 * i
            )
            .into_bytes(),
        );
        let stream = content(page, steps);
        let mut object = format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes();
        object.extend(stream);
        object.extend(b"endstream");
        objects.push(object);
    }
    if has_logo {
        objects.push(logo_image());
    }
    objects.extend(resources);
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = vec![];
    for (i, object) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend(object);
        out.extend(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for offset in offsets {
        out.extend(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 4 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// Render the given pages of one drawing book to PDF. Every page must have
/// a current, checked evaluation.
pub fn book_pdf(
    document: &Document,
    revision: u64,
    pages: &[(EntityId, EntityId)],
    evaluation: &DrawingEvaluation,
) -> Result<Vec<u8>, String> {
    let renders = pages
        .iter()
        .map(|(book, page)| render_page(document, revision, *book, *page, evaluation))
        .collect::<Result<Vec<_>, _>>()?;
    if renders.is_empty() {
        return Err("Choose at least one drawing page".into());
    }
    Ok(render_pdf(&renders, document.name()))
}

//! Scalable vector page output in paper millimeters, from the shared page
//! render. Stale views and detached dimensions are refused, never drawn with
//! old values.
use super::DrawingEvaluation;
use super::render::{PageRender, render_page};
use crate::document::{Document, EntityId};
use multicad_precision::PortableMath as _;
use std::fmt::Write;

fn color(rgb: Option<[u8; 3]>) -> String {
    rgb.map_or_else(
        || "black".into(),
        |[r, g, b]| format!("#{r:02X}{g:02X}{b:02X}"),
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let v = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(v >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Write one page as SVG in millimeters. `evaluation` must be current for
/// `document` at `revision`.
pub fn page_svg(
    document: &Document,
    revision: u64,
    book: EntityId,
    page: EntityId,
    evaluation: &DrawingEvaluation,
) -> Result<String, String> {
    Ok(render_svg(&render_page(
        document, revision, book, page, evaluation,
    )?))
}

/// Reuse one embedded image when several views show the same raster. The
/// unit square maps onto the same top-left, top-right and bottom-left corners
/// used by PDF, including rotated or foreshortened reference planes.
fn write_images(out: &mut String, page: &PageRender) {
    use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
    use std::collections::{BTreeMap, btree_map::Entry};

    let mut ids = BTreeMap::new();
    for (index, image) in page.images.iter().enumerate() {
        let id = match ids.entry(image.hash) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => {
                let [w, h] = image.size;
                let mut png = Vec::new();
                PngEncoder::new(&mut png)
                    .write_image(&image.rgba, w, h, ExtendedColorType::Rgba8)
                    .expect("validated page image fits a PNG in memory");
                let _ = writeln!(
                    out,
                    r#"<defs><image id="raster{index}" width="1" height="1" preserveAspectRatio="none" href="data:image/png;base64,{}"/></defs>"#,
                    base64(&png)
                );
                *entry.insert(index)
            }
        };
        let [[x, y], [u, v], _, [s, t]] = image.corners_mm;
        let _ = writeln!(
            out,
            r##"<use href="#raster{id}" opacity="{}" transform="matrix({} {} {} {} {x} {y})"/>"##,
            image.opacity,
            u - x,
            v - y,
            s - x,
            t - y
        );
    }
}

pub fn render_svg(page: &PageRender) -> String {
    let [w, h] = page.size_mm;
    let mut out = String::new();
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">"#
    );
    write_images(&mut out, page);
    for batch in page.hatch_batches() {
        let _ = write!(
            out,
            r#"<path class="hatch" fill="{}" d=""#,
            color(batch[0].color_rgb)
        );
        for fill in batch {
            out.push('M');
            for [x, y] in &fill.points {
                let _ = write!(out, " {x:.4},{y:.4}");
            }
            out.push('Z');
        }
        let _ = writeln!(out, r#""/>"#);
    }
    for line in page.paint_lines() {
        let points: Vec<String> = line
            .points
            .iter()
            .map(|p| format!("{:.4},{:.4}", p[0], p[1]))
            .collect();
        let tag = if line.closed { "polygon" } else { "polyline" };
        let dash = if line.dashed {
            r#" stroke-dasharray="3 1.5""#
        } else {
            ""
        };
        let cap = if line.layer == super::render::Layer::Hatch {
            r#" stroke-linecap="round""#
        } else {
            ""
        };
        let _ = writeln!(
            out,
            r#"<{tag} class="{}" fill="none" stroke="{}" stroke-width="{}"{dash}{cap} points="{}"/>"#,
            line.layer.name(),
            color(line.color_rgb),
            line.width_mm,
            points.join(" ")
        );
    }
    for arc in &page.arcs {
        let sweep = arc.end_rad - arc.start_rad;
        let r = arc.radius_mm;
        if sweep.abs() >= std::f64::consts::TAU - 1e-9 {
            let _ = writeln!(
                out,
                r#"<circle class="{}" cx="{:.4}" cy="{:.4}" r="{r:.4}" fill="none" stroke="black" stroke-width="{}"/>"#,
                arc.layer.name(),
                arc.center[0],
                arc.center[1],
                arc.width_mm
            );
        } else {
            let p = |a: f64| {
                [
                    arc.center[0] + r * a.portable_cos(),
                    arc.center[1] + r * a.portable_sin(),
                ]
            };
            let (s, e) = (p(arc.start_rad), p(arc.end_rad));
            let large = u8::from(sweep.abs() > std::f64::consts::PI);
            let positive = u8::from(sweep > 0.);
            let _ = writeln!(
                out,
                r#"<path class="{}" fill="none" stroke="black" stroke-width="{}" d="M {:.4} {:.4} A {r:.4} {r:.4} 0 {large} {positive} {:.4} {:.4}"/>"#,
                arc.layer.name(),
                arc.width_mm,
                s[0],
                s[1],
                e[0],
                e[1]
            );
        }
    }
    for fill in page.foreground_fills() {
        let points: Vec<String> = fill
            .points
            .iter()
            .map(|p| format!("{:.4},{:.4}", p[0], p[1]))
            .collect();
        let _ = writeln!(
            out,
            r#"<polygon class="{}" fill="{}" points="{}"/>"#,
            fill.layer.name(),
            color(fill.color_rgb),
            points.join(" ")
        );
    }
    if !page.logos.is_empty() {
        let data = base64(super::LOGO_PNG);
        for r in &page.logos {
            let _ = writeln!(
                out,
                r#"<image class="title" x="{:.4}" y="{:.4}" width="{:.4}" height="{:.4}" preserveAspectRatio="none" href="data:image/png;base64,{data}"/>"#,
                r[0],
                r[1],
                r[2] - r[0],
                r[3] - r[1]
            );
        }
    }
    for text in &page.texts {
        let rotate = if text.angle_deg.abs() > 1e-9 {
            format!(
                r#" transform="rotate({:.4} {:.4} {:.4})""#,
                text.angle_deg, text.at[0], text.at[1]
            )
        } else {
            String::new()
        };
        let _ = writeln!(
            out,
            r#"<text class="{}" x="{:.4}" y="{:.4}" font-family="monospace" font-size="{:.3}"{rotate}>{}</text>"#,
            text.layer.name(),
            text.at[0],
            text.at[1],
            text.height_mm,
            escape(&text.text)
        );
    }
    let _ = writeln!(out, "</svg>");
    out
}

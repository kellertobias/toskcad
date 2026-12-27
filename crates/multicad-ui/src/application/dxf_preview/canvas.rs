//! Read-only model-space display. Sampling happens on the file worker and
//! produces only screen paths. Neither the artwork nor a sketch is edited.
use crate::egui::{self, Color32, Pos2, Rect, Shape, Stroke, Vec2};
use multicad_core::{
    constraint_sketch::SplineBasis,
    sketch_import::{
        dxf::{Label, Preview},
        geometry::{Bounds, P, Segment, polar},
    },
};
use multicad_precision::PortableMath as _;
use std::{collections::BTreeSet, f64::consts::TAU, ops::Range};

const MAX_POINTS: usize = 2_000_000;

pub(super) struct Canvas {
    pub(super) bounds: Bounds,
    points: Vec<P>,
    paths: Vec<(Bounds, Range<usize>)>,
    label_extents: Vec<Bounds>,
    pan: Vec2,
    zoom: f32,
}

impl Canvas {
    pub(super) fn new(preview: &Preview) -> Result<Self, String> {
        let mut bounds = Bounds::default();
        for marker in &preview.points {
            bounds.add(marker.at);
        }
        for fill in &preview.fills {
            for &point in &fill.points {
                bounds.add(point);
            }
        }
        let mut label_extents = Vec::with_capacity(preview.labels.len());
        let mut text_bytes = 0;
        for label in &preview.labels {
            text_bytes += label.text.len();
            if text_bytes > 512 * 1024 {
                return Err("DXF preview exceeds the text limit".into());
            }
            let extent = label_bounds(label);
            bounds.add(extent.min);
            bounds.add(extent.max);
            label_extents.push(extent);
        }
        let mut envelope = bounds;
        for path in &preview.artwork.paths {
            for segment in &path.segments {
                segment.extend_bounds(&mut envelope);
            }
        }
        if envelope.is_empty() {
            return Err("No visible geometry in this DXF".into());
        }

        // Budget chord error relative to the drawing instead of absolute
        // millimeters so unitless and metric drawings get the same detail.
        let span = (envelope.max[0] - envelope.min[0]).max(envelope.max[1] - envelope.min[1]);
        let tolerance = (span * 1e-6).max(f64::MIN_POSITIVE);
        let mut points = Vec::new();
        let mut paths = Vec::with_capacity(preview.artwork.paths.len());
        for path in &preview.artwork.paths {
            let from = points.len();
            let mut extent = Bounds::default();
            for segment in &path.segments {
                let start_index = points.len();
                if points.len() == from
                    && let Some(start) = segment.start()
                {
                    points.push(start);
                }
                append_segment(&mut points, segment, tolerance)?;
                // Spline poles can sit far outside the visible curve.
                if matches!(segment, Segment::Spline { .. }) {
                    for &p in &points[start_index..] {
                        extent.add(p);
                    }
                } else {
                    segment.extend_bounds(&mut extent);
                }
            }
            bounds.add(extent.min);
            bounds.add(extent.max);
            paths.push((extent, from..points.len()));
        }
        Ok(Self {
            bounds,
            points,
            paths,
            label_extents,
            pan: Vec2::ZERO,
            zoom: 1.,
        })
    }

    pub(super) fn scale(&self) -> f32 {
        self.zoom
    }

    pub(super) fn fit(&mut self) {
        self.pan = Vec2::ZERO;
        self.zoom = 1.;
    }

    pub(super) fn zoom(&mut self, factor: f32) {
        self.zoom_at(factor, Vec2::ZERO);
    }

    fn zoom_at(&mut self, factor: f32, anchor: Vec2) {
        let next = (self.zoom * factor).clamp(0.05, 512.);
        self.pan = anchor + (self.pan - anchor) * (next / self.zoom);
        self.zoom = next;
    }

    fn projection(&self, rect: Rect) -> (f64, impl Fn(P) -> Pos2 + use<>) {
        let Bounds { min, max } = self.bounds;
        let size = rect.size() * 0.9;
        let scale = (f64::from(size.x) / (max[0] - min[0]).max(1e-12))
            .min(f64::from(size.y) / (max[1] - min[1]).max(1e-12))
            * f64::from(self.zoom);
        let center = [(min[0] + max[0]) * 0.5, (min[1] + max[1]) * 0.5];
        let origin = rect.center() + self.pan;
        // Keep the subtraction in double precision for georeferenced drawings.
        (scale, move |p: P| {
            origin
                + egui::vec2(
                    ((p[0] - center[0]) * scale) as f32,
                    ((center[1] - p[1]) * scale) as f32,
                )
        })
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, preview: &Preview, hidden: &BTreeSet<String>) {
        let (response, painter) =
            ui.allocate_painter(ui.available_size(), egui::Sense::click_and_drag());
        let rect = response.rect;
        if !rect.is_positive() {
            return;
        }
        if response.double_clicked() {
            self.fit();
        } else if response.dragged() {
            self.pan += response.drag_delta();
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if let Some(pointer) = response.hover_pos() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            let factor =
                ui.input(|i| i.zoom_delta() * (i.smooth_scroll_delta.y * 0.006).portable_exp());
            if factor != 1. {
                self.zoom_at(factor, pointer - rect.center());
            }
        }

        let (scale, to) = self.projection(rect);
        let dark = ui.visuals().dark_mode;
        painter.rect_filled(rect, 0., ui.visuals().extreme_bg_color);
        let visible = |b: Bounds| {
            rect.expand(2.)
                .intersects(Rect::from_two_pos(to(b.min), to(b.max)))
        };
        for fill in &preview.fills {
            if !hidden.contains(&fill.layer) {
                painter.add(Shape::convex_polygon(
                    fill.points.iter().copied().map(&to).collect(),
                    layer_color(&fill.layer, dark),
                    Stroke::NONE,
                ));
            }
        }
        for (path, (bounds, range)) in preview.artwork.paths.iter().zip(&self.paths) {
            if !visible(*bounds) || hidden.contains(&path.layer) {
                continue;
            }
            let stroke = Stroke::new(1.3, layer_color(&path.layer, dark));
            let points = &self.points[range.clone()];
            if let [a, b] = points {
                painter.line_segment([to(*a), to(*b)], stroke);
            } else {
                painter.add(Shape::line(
                    points.iter().copied().map(&to).collect(),
                    stroke,
                ));
            }
        }
        // Keep point markers legible at any zoom without implying a hole size.
        for marker in &preview.points {
            let p = to(marker.at);
            if rect.contains(p) && !hidden.contains(&marker.layer) {
                let stroke = Stroke::new(1.2, layer_color(&marker.layer, dark));
                painter.hline(p.x - 3.5..=p.x + 3.5, p.y, stroke);
                painter.vline(p.x, p.y - 3.5..=p.y + 3.5, stroke);
            }
        }
        for (label, &extent) in preview.labels.iter().zip(&self.label_extents) {
            let height = (label.height * scale) as f32;
            if height < 1. || !visible(extent) || hidden.contains(&label.layer) {
                continue;
            }
            let color = layer_color(&label.layer, dark);
            let galley = painter.layout_no_wrap(
                label.text.clone(),
                egui::FontId::monospace(height.min(256.)),
                color,
            );
            let Some(row) = galley.rows.first() else {
                continue;
            };
            let baseline = if galley.rows.len() > 1 {
                galley.size().y
            } else {
                row.pos.y + row.glyphs.first().map_or(0., |g| g.pos.y)
            };
            let offset = egui::vec2(
                galley.size().x * label.align[0] as f32,
                baseline * (1. - label.align[1] as f32),
            );
            let angle = -label.angle as f32;
            let corner = to(label.at) - egui::emath::Rot2::from_angle(angle) * offset;
            painter.add(egui::epaint::TextShape::new(corner, galley, color).with_angle(angle));
        }
    }
}

fn label_bounds(label: &Label) -> Bounds {
    let mut bounds = Bounds::default();
    // The font is resolved on the UI thread. Allow for a monospace advance
    // and descenders when fitting an annotation-only file on the worker.
    let width = label
        .text
        .lines()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f64
        * 0.65
        * label.height;
    let height = (label.text.lines().count() as f64 * 1.2 - 0.2).max(1.) * label.height;
    let (sin, cos) = label.angle.portable_sin_cos();
    for x in [0., 1.] {
        for y in [-0.25, 1.] {
            let dx = width * (x - label.align[0]);
            let dy = height * (y - label.align[1]);
            bounds.add([
                label.at[0] + cos * dx - sin * dy,
                label.at[1] + sin * dx + cos * dy,
            ]);
        }
    }
    bounds
}

fn append_segment(points: &mut Vec<P>, segment: &Segment, tolerance: f64) -> Result<(), String> {
    let append = |points: &mut Vec<P>, point| {
        if points.len() >= MAX_POINTS {
            return Err("DXF preview exceeds the display point limit".to_owned());
        }
        points.push(point);
        Ok(())
    };
    match segment {
        Segment::Line { b, .. } => append(points, *b)?,
        Segment::Arc { center, radius, .. } | Segment::Circle { center, radius } => {
            let (start, sweep) = if let Segment::Arc { start, sweep, .. } = segment {
                (*start, *sweep)
            } else {
                append(points, [center[0] + radius, center[1]])?;
                (0., TAU)
            };
            // Sagitta <= radius * angle² / 8.
            let count = (sweep.abs() * (radius / (8. * tolerance)).sqrt())
                .ceil()
                .clamp(4., 4096.) as usize;
            for step in 1..=count {
                append(
                    points,
                    polar(*center, *radius, start + sweep * step as f64 / count as f64),
                )?;
            }
        }
        Segment::Spline {
            degree,
            poles,
            knots,
            multiplicities,
            weights,
        } => {
            let basis = SplineBasis {
                degree: *degree,
                knots: knots.clone(),
                multiplicities: multiplicities.clone(),
                weights: weights.clone(),
            };
            let count = if *degree == 1 {
                1
            } else {
                512usize.div_ceil(knots.len() - 1).max(16)
            };
            for span in knots.windows(2) {
                for step in 1..=count {
                    let t = if step == count {
                        span[1]
                    } else {
                        span[0] + (span[1] - span[0]) * step as f64 / count as f64
                    };
                    append(
                        points,
                        basis.evaluate(poles, t).map_err(|e| e.to_string())?.point,
                    )?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn layer_color(layer: &str, dark_mode: bool) -> Color32 {
    let (light, dark) = match layer {
        "DIMENSIONS" | "CUT_INNER" => ([112, 220, 179], [0, 100, 79]),
        "VIEW_SECTION" | "CUT" => ([255, 142, 128], [172, 44, 37]),
        "BEND" | "BEND_UP" | "NOTES" | "LEADERS" | "DRILL" => ([255, 204, 104], [144, 84, 0]),
        "BEND_DOWN" | "SHEET_DRAFTING" => ([204, 161, 255], [101, 57, 162]),
        "VIEW_HATCH" | "VIEW_GRAIN" | "VIEW_HIDDEN" => ([118, 144, 164], [89, 107, 130]),
        "VIEW_VISIBLE" | "SHEET_BORDER" | "SHEET_TITLE" | "0" => ([229, 237, 247], [26, 34, 45]),
        _ => ([117, 204, 255], [14, 88, 147]),
    };
    let [r, g, b] = if dark_mode { light } else { dark };
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::sketch_import::dxf;

    fn drawing(entities: &str) -> Preview {
        let data = format!("0\nSECTION\n2\nENTITIES\n{entities}0\nENDSEC\n0\nEOF\n");
        dxf::preview(data.as_bytes()).unwrap()
    }

    #[test]
    fn fit_keeps_georeferenced_geometry_visible_and_zoom_keeps_cursor_anchor() {
        let drawing =
            drawing("0\nLINE\n10\n500000000\n20\n500000000\n11\n500000008\n21\n500000004\n");
        let mut canvas = Canvas::new(&drawing).unwrap();
        let rect = Rect::from_min_size(egui::pos2(45., 80.), egui::vec2(800., 500.));
        let (_, to) = canvas.projection(rect);
        let point = canvas.points[0];
        let anchor = to(point);
        assert!(rect.contains(anchor));
        assert!(rect.contains(to(canvas.points[1])));
        assert!(anchor.y > to(canvas.points[1]).y);
        assert_eq!(to(canvas.points[1]).x - anchor.x, 720.);
        canvas.zoom_at(2., anchor - rect.center());
        assert_eq!(canvas.projection(rect).1(point), anchor);
        canvas.pan += egui::vec2(20., 25.);
        canvas.zoom(2.);
        assert_eq!(canvas.scale(), 4.);
        canvas.fit();
        assert_eq!(canvas.projection(rect).1(point), anchor);
    }

    #[test]
    fn spline_extents_ignore_invisible_control_points() {
        let drawing = drawing(concat!(
            "0\nSPLINE\n71\n2\n40\n0\n40\n0\n40\n0\n40\n1\n40\n1\n40\n1\n",
            "10\n0\n20\n0\n10\n10\n20\n20\n10\n20\n20\n0\n",
        ));
        let canvas = Canvas::new(&drawing).unwrap();
        assert_eq!(canvas.bounds.min, [0., 0.]);
        assert_eq!(canvas.bounds.max, [20., 10.]);
    }

    #[test]
    fn ellipse_uses_the_rational_curve_and_rotated_text_obeys_layer_visibility() {
        let drawing = drawing(concat!(
            "0\nELLIPSE\n8\nCUT\n10\n0\n20\n0\n11\n20\n21\n0\n40\n0.5\n",
            "0\nTEXT\n8\nNOTES\n10\n0\n20\n0\n40\n2\n50\n90\n1\nBolt\n",
        ));
        let mut canvas = Canvas::new(&drawing).unwrap();
        assert!(canvas.points.len() > 100);
        for &[x, y] in &canvas.points {
            assert!((x * x / 400. + y * y / 100. - 1.).abs() < 1e-8);
        }
        let ctx = egui::Context::default();
        for visible in [true, false] {
            let hidden = if visible {
                BTreeSet::new()
            } else {
                BTreeSet::from(["NOTES".into()])
            };
            let output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800., 500.))),
                    ..Default::default()
                },
                |ui| canvas.show(ui, &drawing, &hidden),
            );
            let label = output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
                if t.galley.text() == "Bolt" && (t.angle + std::f32::consts::FRAC_PI_2).abs() < 0.001));
            assert_eq!(label, visible);
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|s| matches!(s.shape, Shape::Path(_)))
            );
            output.drop_without_applying_deltas();
        }
    }
}

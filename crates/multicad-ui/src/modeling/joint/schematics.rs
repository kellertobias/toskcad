//! Wood Joint button art. The same cross-section and projection show which
//! member owns the corner. The two face-to-edge examples show their hidden
//! connectors through the stock.
use super::{super::panel_face, Kind};
use crate::egui::{self, Align2, Color32, FontId, Pos2, Rect, Shape, Stroke, vec2};

const LEFT: f32 = 8.;
const INNER: f32 = 55.;
const OUTER: f32 = 70.;
const TOP: f32 = 10.;
const SEAM: f32 = 21.;
const BOTTOM: f32 = 41.;
const DEPTH: f32 = 18.;
const ALL_DEPTH: [f32; 2] = [0., DEPTH];

pub(super) fn paint(painter: &egui::Painter, rect: Rect, kind: Kind, style: &egui::Style) {
    let visuals = &style.visuals;
    let scale = (rect.width() / 94.).min(rect.height() / 45.);
    let sketch = Sketch {
        painter,
        origin: rect.center() - scale * vec2(47., 22.5),
        scale,
        ink: visuals.text_color(),
        backdrop: visuals.extreme_bg_color,
    };
    let a = sketch.backdrop.lerp_to_gamma(panel_face::TARGET, 0.43);
    let b = sketch.backdrop.lerp_to_gamma(panel_face::ROLE_B, 0.43);
    let top = |x, z, fill: Color32| {
        let [x0, x1] = x;
        let [z0, z1] = z;
        sketch.face(
            [[x0, TOP, z0], [x0, TOP, z1], [x1, TOP, z1], [x1, TOP, z0]],
            fill,
        );
    };
    let side = |y, z, fill: Color32| {
        let [y0, y1] = y;
        let [z0, z1] = z;
        sketch.face(
            [
                [OUTER, y0, z0],
                [OUTER, y0, z1],
                [OUTER, y1, z1],
                [OUTER, y1, z0],
            ],
            fill.lerp_to_gamma(sketch.backdrop, 0.18),
        );
    };
    let end = |xy: [[f32; 2]; 4], fill| sketch.face(xy.map(|[x, y]| [x, y, 0.]), fill);
    let through_a = || {
        end([[LEFT, TOP], [OUTER, TOP], [OUTER, SEAM], [LEFT, SEAM]], a);
        end(
            [
                [INNER, SEAM],
                [OUTER, SEAM],
                [OUTER, BOTTOM],
                [INNER, BOTTOM],
            ],
            b,
        );
    };
    match kind {
        Kind::ButtA | Kind::LooseTenon | Kind::Dowels => {
            top([LEFT, OUTER], ALL_DEPTH, a);
            side([TOP, SEAM], ALL_DEPTH, a);
            side([SEAM, BOTTOM], ALL_DEPTH, b);
            through_a();
        }
        Kind::ButtB => {
            top([LEFT, INNER], ALL_DEPTH, a);
            top([INNER, OUTER], ALL_DEPTH, b);
            side([TOP, BOTTOM], ALL_DEPTH, b);
            end([[LEFT, TOP], [INNER, TOP], [INNER, SEAM], [LEFT, SEAM]], a);
            end(
                [[INNER, TOP], [OUTER, TOP], [OUTER, BOTTOM], [INNER, BOTTOM]],
                b,
            );
        }
        Kind::Miter => {
            top([LEFT, OUTER], ALL_DEPTH, a);
            side([TOP, BOTTOM], ALL_DEPTH, b);
            end([[LEFT, TOP], [OUTER, TOP], [INNER, SEAM], [LEFT, SEAM]], a);
            end(
                [
                    [OUTER, TOP],
                    [OUTER, BOTTOM],
                    [INNER, BOTTOM],
                    [INNER, SEAM],
                ],
                b,
            );
        }
        Kind::Finger => {
            top([LEFT, OUTER], ALL_DEPTH, a);
            side([TOP, BOTTOM], ALL_DEPTH, b);
            // The alternating corner blocks extend along the joint edge.
            for finger in 0..4 {
                let step = DEPTH / 4.;
                let start = finger as f32 * step;
                let range = [start, start + step];
                if finger % 2 == 0 {
                    side([TOP, SEAM], range, a);
                } else {
                    top([INNER, OUTER], range, b);
                }
            }
            through_a();
        }
    }
    let middle = (INNER + OUTER) / 2.;
    match kind {
        Kind::LooseTenon => {
            sketch.connector([middle, SEAM, 3.], [middle, SEAM, 15.], 7.);
        }
        Kind::Dowels => {
            for depth in [3., 15.] {
                sketch.connector([middle, 15., depth], [middle, 28., depth], 4.);
            }
        }
        _ => {}
    }
    for (x, y, label) in [(31., 15.5, "A"), (61.8, 35., "B")] {
        painter.text(
            sketch.point([x, y, 0.]),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional((scale * 12.).clamp(10., 14.)),
            sketch.ink,
        );
    }
}

struct Sketch<'a> {
    painter: &'a egui::Painter,
    origin: Pos2,
    scale: f32,
    ink: Color32,
    backdrop: Color32,
}

impl Sketch<'_> {
    fn point(&self, [x, y, depth]: [f32; 3]) -> Pos2 {
        self.origin + self.scale * vec2(x + 0.9 * depth, y - 0.46 * depth)
    }

    fn face(&self, points: [[f32; 3]; 4], fill: Color32) {
        self.painter.add(Shape::convex_polygon(
            points.map(|point| self.point(point)).into(),
            fill,
            Stroke::new(1.05, self.ink.gamma_multiply(0.82)),
        ));
    }

    fn connector(&self, from: [f32; 3], to: [f32; 3], width: f32) {
        let ends = [self.point(from), self.point(to)];
        let width = width * self.scale;
        for (color, width) in [(self.backdrop, width + 1.8), (self.ink, width)] {
            self.painter.line_segment(ends, Stroke::new(width, color));
            for end in ends {
                self.painter.circle_filled(end, width / 2., color);
            }
        }
    }
}

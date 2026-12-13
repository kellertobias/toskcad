//! Source-window and camera geometry shared by exact paths and surface edges.
use super::{DrawingView, ViewKind};
use multicad_precision::PortableMath as _;

#[derive(Clone, Copy, Debug)]
pub struct DetailCrop {
    origin: [f64; 3],
    axes: [[f64; 3]; 2],
    half: [f64; 2],
    rectangular: bool,
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
impl DrawingView {
    /// The source window expressed in the output camera's coordinates.
    pub fn detail_crop(&self) -> Option<DetailCrop> {
        let ViewKind::Detail {
            center_mm,
            window: Some(w),
            ..
        } = self.kind
        else {
            return None;
        };
        let camera = [self.frame.u, self.frame.v, self.frame.normal()];
        let anchor = w.anchor(center_mm);
        let delta = std::array::from_fn(|i| anchor[i] - self.frame.origin_mm[i]);
        Some(DetailCrop {
            origin: camera.map(|a| dot(a, delta)),
            axes: [w.frame.u, w.frame.v].map(|a| camera.map(|b| dot(a, b))),
            half: self.detail_size()?,
            rectangular: w.half_height_mm.is_some(),
        })
    }
}
impl DetailCrop {
    pub fn rectangular(self) -> bool {
        self.rectangular
    }
    pub fn half_size(self) -> [f64; 2] {
        self.half
    }
    pub fn local(self, p: [f64; 3]) -> [f64; 2] {
        let d = std::array::from_fn(|i| p[i] - self.origin[i]);
        self.axes.map(|a| dot(a, d))
    }
    pub fn contains(self, point: [f64; 3], tolerance: f64) -> bool {
        let [x, y] = self.local(point);
        if self.rectangular {
            x.abs() <= self.half[0] + tolerance && y.abs() <= self.half[1] + tolerance
        } else {
            x.portable_hypot(y) <= self.half[0] + tolerance
        }
    }
    /// Intersect a parameter interval of p + t*d with the source prism or
    /// cylinder. This clips the material hiding an edge as well as the edge.
    pub fn interval(
        self,
        p: [f64; 3],
        d: [f64; 3],
        [mut lo, mut hi]: [f64; 2],
    ) -> Option<[f64; 2]> {
        let a = self.local(p);
        let b = self.axes.map(|axis| dot(axis, d));
        if self.rectangular {
            for i in 0..2 {
                if b[i].abs() < 1e-14 {
                    if a[i].abs() > self.half[i] {
                        return None;
                    }
                    continue;
                }
                let t0 = (-self.half[i] - a[i]) / b[i];
                let t1 = (self.half[i] - a[i]) / b[i];
                lo = lo.max(t0.min(t1));
                hi = hi.min(t0.max(t1));
            }
        } else {
            let speed = b[0].portable_hypot(b[1]);
            if speed < 1e-14 {
                if !self.contains(p, 0.) {
                    return None;
                }
            } else {
                let [u, v] = b.map(|x| x / speed);
                let along = -(a[0] * u + a[1] * v);
                let distance = (a[0] * v - a[1] * u).abs();
                let radius = self.half[0];
                if distance >= radius {
                    return None;
                }
                let span = ((radius - distance) * (radius + distance)).sqrt();
                lo = lo.max((along - span) / speed);
                hi = hi.min((along + span) / speed);
            }
        }
        (lo < hi).then_some([lo, hi])
    }
}

use super::{
    Page,
    render::{Layer, Polyline},
    scale_factor, view_coordinates,
};

/// Paper guides are regenerated during dragging and by every page exporter.
pub fn detail_guides(page: &Page) -> Vec<Polyline> {
    let mut out = Vec::new();
    let mut push = |points, closed| {
        out.push(Polyline {
            layer: Layer::Leader,
            points,
            closed,
            width_mm: 0.25,
            dashed: false,
            color_rgb: None,
        })
    };
    for view in &page.views {
        let ViewKind::Detail {
            window: Some(w),
            center_mm,
            ..
        } = view.kind
        else {
            continue;
        };
        let Some([rx, ry]) = view.detail_size() else {
            continue;
        };
        let rectangle = w.half_height_mm.is_some();
        let outline = |[x, y]: [f64; 2], s: f64| {
            let (a, b) = (rx * s, ry * s);
            if rectangle {
                vec![
                    [x - a, y - b],
                    [x + a, y - b],
                    [x + a, y + b],
                    [x - a, y + b],
                ]
            } else {
                (0..128)
                    .map(|i| {
                        let angle = std::f64::consts::TAU * f64::from(i) / 128.;
                        [x + a * angle.portable_cos(), y + b * angle.portable_sin()]
                    })
                    .collect()
            }
        };
        let end = view.position_mm;
        let dest = scale_factor(view.scale);
        push(outline(end, dest), true);
        let Some(base) = page.views.iter().find(|v| Some(v.id) == w.parent) else {
            continue;
        };
        let start = base.paper_point(view_coordinates(base, w.anchor(center_mm)));
        let src = scale_factor(base.scale);
        push(outline(start, src), true);
        if !w.connectors {
            continue;
        }
        let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
        let length = dx.portable_hypot(dy);
        if length <= 1e-8 {
            continue;
        }
        let (ux, uy) = (dx / length, dy / length);
        let reach = if rectangle {
            1. / (ux.abs() / rx).max(uy.abs() / ry)
        } else {
            rx
        };
        let gap = length - reach * (src + dest);
        if gap <= 0. {
            continue;
        }
        // Short strokes maintain an actual dot pattern in DXF, SVG and PDF.
        let count = (gap / 1.5).ceil().clamp(1., 2048.) as usize;
        let dash = gap.min(0.35);
        let at = |s: f64| [start[0] + ux * s, start[1] + uy * s];
        for i in 0..count {
            let from = src * reach + (gap - dash) * i as f64 / (count - 1).max(1) as f64;
            push(vec![at(from), at(from + dash)], false);
        }
    }
    out
}

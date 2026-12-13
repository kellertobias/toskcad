//! Surface bodies in drawing views: edges only.
//!
//! A sheet has no inside, so it is never sectioned, hatched or used to hide
//! a solid. Its boundary edges are projected as visible lines into the view
//! frame and clipped to the same kept region as solids: the side behind a
//! section plane, its depth and window, and a detail circle. Solids do not
//! hide surface edges either; a view showing both draws every surface edge.
use crate::{Model, ModelError, compiler::error};
use multicad_core::document::EntityId;
use multicad_core::drawings::{
    DrawingVector, DrawingView, SectionRange, VectorCurve, VectorRole, ViewKind,
};

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|x| x / n)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// Linear limits `a·p + b ≥ 0` on view-local points, and an optional disc.
struct Region {
    limits: Vec<([f64; 3], f64)>,
    disc: Option<([f64; 2], f64)>,
}

impl Region {
    fn of(view: &DrawingView) -> Option<Self> {
        let mut limits = vec![];
        let mut disc = None;
        match view.kind {
            ViewKind::Projection => {}
            ViewKind::Section {
                offset_mm,
                range,
                window,
            } => {
                if matches!(range, SectionRange::SectionOnly) {
                    // Only cut faces are shown, and a sheet has none.
                    return None;
                }
                // Material on the positive-normal side is removed.
                limits.push(([0., 0., -1.], offset_mm));
                if let SectionRange::Depth { depth_mm } = range {
                    limits.push(([0., 0., 1.], depth_mm - offset_mm));
                }
                for (axis, range) in [(0, window.u_mm), (1, window.v_mm)] {
                    if let Some([low, high]) = range {
                        let mut e = [0.; 3];
                        e[axis] = 1.;
                        limits.push((e, -low));
                        limits.push((e.map(|x| -x), high));
                    }
                }
            }
            ViewKind::Detail {
                radius_mm, window, ..
            } => {
                let [x, y] = view.detail_center();
                if let Some(h) = window.and_then(|w| w.half_height_mm) {
                    limits.extend([
                        ([1., 0., 0.], radius_mm - x),
                        ([-1., 0., 0.], radius_mm + x),
                        ([0., 1., 0.], h - y),
                        ([0., -1., 0.], h + y),
                    ]);
                } else {
                    disc = Some(([x, y], radius_mm));
                }
            }
        }
        Some(Self { limits, disc })
    }

    /// The part of the chord `a`–`b` inside the region, as parameters.
    fn clip(&self, a: [f64; 3], b: [f64; 3]) -> Option<[f64; 2]> {
        let (mut low, mut high) = (0f64, 1f64);
        let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        for &(normal, offset) in &self.limits {
            let start = dot(normal, a) + offset;
            let rate = dot(normal, d);
            if rate == 0. {
                if start < 0. {
                    return None;
                }
                continue;
            }
            let t = -start / rate;
            if rate > 0. {
                low = low.max(t);
            } else {
                high = high.min(t);
            }
        }
        if let Some((center, radius)) = self.disc {
            let (px, py) = (a[0] - center[0], a[1] - center[1]);
            let (qa, qb, qc) = (
                d[0] * d[0] + d[1] * d[1],
                2. * (px * d[0] + py * d[1]),
                px * px + py * py - radius * radius,
            );
            if qa == 0. {
                if qc > 0. {
                    return None;
                }
            } else {
                let discriminant = qb * qb - 4. * qa * qc;
                if discriminant < 0. {
                    return None;
                }
                let root = discriminant.sqrt();
                low = low.max((-qb - root) / (2. * qa));
                high = high.min((-qb + root) / (2. * qa));
            }
        }
        (high > low).then_some([low, high])
    }
}

/// Visible edge vectors of `surfaces` in `view`, sampled within `chord_mm`
/// of their exact curves.
pub(super) fn vectors(
    model: &Model,
    view: &DrawingView,
    surfaces: &[EntityId],
    chord_mm: f64,
) -> Result<Vec<DrawingVector>, ModelError> {
    let Some(region) = Region::of(view) else {
        return Ok(vec![]);
    };
    let crop = view.detail_crop();
    let u = unit(view.frame.u);
    let n = unit(cross(u, view.frame.v));
    let axes = [u, cross(n, u), n];
    let origin = view.frame.origin_mm;
    let local = |p: [f64; 3]| {
        let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
        axes.map(|axis| dot(axis, d))
    };
    let mut out = vec![];
    for &id in surfaces {
        let surface = model
            .surface(id)
            .ok_or_else(|| error(Some(id), "Surface body has no current evaluation"))?;
        let edges = surface
            .display_edges(chord_mm)
            .map_err(|e| error(Some(id), e))?;
        for edge in edges {
            for pair in edge.points_mm.windows(2) {
                let (a, b) = (local(pair[0]), local(pair[1]));
                let Some([s, t]) = region.clip(a, b) else {
                    continue;
                };
                let [s, t] = if let Some(crop) = crop {
                    let Some(interval) =
                        crop.interval(a, std::array::from_fn(|i| b[i] - a[i]), [s, t])
                    else {
                        continue;
                    };
                    interval
                } else {
                    [s, t]
                };
                let at = |k: f64| [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
                let (start, end) = (at(s), at(t));
                if start == end {
                    continue;
                }
                out.push(DrawingVector {
                    color_rgb: None,
                    source: id,
                    material_part: id,
                    role: VectorRole::Visible,
                    curve: VectorCurve::Line { a: start, b: end },
                    preview_mm: vec![start, end],
                    line_width_mm: 0.25,
                });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(limits: Vec<([f64; 3], f64)>, disc: Option<([f64; 2], f64)>) -> Region {
        Region { limits, disc }
    }

    #[test]
    fn chords_clip_to_half_spaces_windows_and_discs() {
        let keep_below = region(vec![([0., 0., -1.], 1.)], None);
        assert_eq!(keep_below.clip([0., 0., 0.], [0., 0., 2.]), Some([0., 0.5]));
        assert_eq!(keep_below.clip([0., 0., 2.], [0., 0., 3.]), None);
        assert_eq!(keep_below.clip([0., 0., 0.], [1., 0., 0.]), Some([0., 1.]));
        assert_eq!(keep_below.clip([0., 0., 2.], [1., 0., 2.]), None);
        let disc = region(vec![], Some(([0., 0.], 1.)));
        let [s, t] = disc.clip([-2., 0., 5.], [2., 0., 5.]).unwrap();
        assert!((s - 0.25).abs() < 1e-12 && (t - 0.75).abs() < 1e-12);
        assert_eq!(disc.clip([-2., 2., 0.], [2., 2., 0.]), None);
        assert_eq!(disc.clip([0.5, 0., 0.], [0.5, 0., 9.]), Some([0., 1.]));
        assert_eq!(disc.clip([5., 0., 0.], [5., 0., 9.]), None);
    }
}

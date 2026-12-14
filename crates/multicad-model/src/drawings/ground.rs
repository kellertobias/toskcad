//! Intersect the unbounded grade surface with the actual vertical section
//! plane. Neither the model bounds nor a viewport grid limit this profile.
use super::*;
use multicad_core::model::{self, GroundDefinition};

type Point = [f64; 2];

pub(super) fn append(
    document: &Document,
    view: &DrawingView,
    page: Option<&Page>,
    vectors: &mut Vec<DrawingVector>,
) -> Result<(), ModelError> {
    if matches!(view.source, ViewSource::Model { .. })
        && matches!(view.kind, ViewKind::Section { .. })
        && view.frame.normal()[2].abs() < 1e-9
        && let Some((id, ground)) = model::ground(document).map_err(|e| error(Some(view.id), e))?
    {
        profile(&ground, id, view, page, vectors);
    }
    Ok(())
}

// Each axis with no explicit section window uses the printable sheet.
// Standalone model previews have no sheet, so center a default one.
fn limits(view: &DrawingView, page: Option<&Page>, window: SectionWindow) -> [Point; 2] {
    let (a, b) = if let Some(page) = page {
        let [w, h] = page.settings.dimensions();
        let m = page.settings.margin_mm;
        (view.model_point([m, h - m]), view.model_point([w - m, m]))
    } else {
        let radius = PageSettings::default()
            .dimensions()
            .map(|size| size * 0.5 * view.scale.denominator as f64 / view.scale.numerator as f64);
        (radius.map(|x| -x), radius)
    };
    [
        window.u_mm.unwrap_or([a[0], b[0]]),
        window.v_mm.unwrap_or([a[1], b[1]]),
    ]
}

// Restrict a straight piece to both view axes. This also handles a rolled
// section where the grade is vertical on paper.
fn clipped(a: Point, b: Point, bounds: [Point; 2]) -> Option<[Point; 2]> {
    let (mut lo, mut hi) = (0_f64, 1_f64);
    for (i, [min, max]) in bounds.into_iter().enumerate() {
        let delta = b[i] - a[i];
        if delta == 0. {
            if a[i] < min || a[i] > max {
                return None;
            }
        } else {
            let (s, t) = ((min - a[i]) / delta, (max - a[i]) / delta);
            lo = lo.max(s.min(t));
            hi = hi.min(s.max(t));
        }
    }
    (hi > lo).then(|| [lo, hi].map(|t| std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))))
}

fn profile(
    ground: &GroundDefinition,
    id: EntityId,
    view: &DrawingView,
    page: Option<&Page>,
    vectors: &mut Vec<DrawingVector>,
) {
    let ViewKind::Section {
        offset_mm, window, ..
    } = view.kind
    else {
        return;
    };
    let bounds = limits(view, page, window);
    let frame = view.frame;
    let [nx, ny, _] = frame.normal();
    let origin = [
        frame.origin_mm[0] + nx * offset_mm,
        frame.origin_mm[1] + ny * offset_mm,
    ];
    let along = [-ny, nx];
    // The local axes of the section in (horizontal run, world height).
    let right = [frame.v[2], -frame.u[2]];
    let up = [frame.u[2], frame.v[2]];
    let [[a, b], [c, d]] = [0, 1].map(|i| bounds[i].map(|x| x * right[i]));
    let (start, end) = (a.min(b) + c.min(d), a.max(b) + c.max(d));
    let mut breaks = vec![start, end];
    for patch in &ground.patches {
        // In normalized patch coordinates, the break lines are two squares
        // and the portions of x = ±y joining their corresponding corners.
        let [x, y] = [0, 1].map(|i| (origin[i] - patch.center_mm[i]) / patch.half_size_mm[i]);
        let [dx, dy] = [0, 1].map(|i| along[i] / patch.half_size_mm[i]);
        let mut add = |t: f64, on_edge: bool| {
            if t > start && t < end && on_edge {
                breaks.push(t);
            }
        };
        for side in [-1_f64, 1.] {
            for radius in [0.5, 1.] {
                if dx != 0. {
                    let t = (side * radius - x) / dx;
                    add(t, (y + dy * t).abs() <= radius + 1e-10);
                }
                if dy != 0. {
                    let t = (side * radius - y) / dy;
                    add(t, (x + dx * t).abs() <= radius + 1e-10);
                }
            }
            let rate = dx - side * dy;
            if rate != 0. {
                let t = (side * y - x) / rate;
                add(t, (0.5..=1.).contains(&(x + dx * t).abs()));
            }
        }
    }
    breaks.sort_by(f64::total_cmp);
    breaks.dedup_by(|a, b| (*a - *b).abs() < 1e-8);
    let at = |t: f64| {
        let xy = std::array::from_fn(|i| origin[i] + t * along[i]);
        let z = ground.height_at(xy) - frame.origin_mm[2];
        std::array::from_fn(|i| t * right[i] + z * up[i])
    };
    let mut previous = at(start);
    for &t in &breaks[1..] {
        let next = at(t);
        if let Some([a, b]) = clipped(previous, next, bounds) {
            vectors.push(DrawingVector {
                source: id,
                material_part: id,
                role: VectorRole::Section,
                curve: VectorCurve::Line { a, b },
                preview_mm: vec![a, b],
                color_rgb: None,
                line_width_mm: 0.5,
            });
        }
        previous = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{model::GradePatch, references::ReferenceFrame};

    fn cut(offset_mm: f64, window: SectionWindow) -> DrawingView {
        DrawingView {
            id: EntityId::new(),
            name: "Site section".into(),
            source: ViewSource::Model {
                entities: vec![EntityId::new()],
            },
            frame: ReferenceFrame {
                origin_mm: [500_000., 800_000., 100.],
                u: [1., 0., 0.],
                v: [0., 0., 1.],
            },
            kind: ViewKind::Section {
                offset_mm,
                range: SectionRange::SectionOnly,
                window,
            },
            position_mm: [100., 80.],
            scale: Scale {
                numerator: 1,
                denominator: 50,
            },
            hidden_lines: false,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        }
    }

    fn lines(rise: f64, view: &DrawingView, page: Option<&Page>) -> Vec<[Point; 2]> {
        let ground = GroundDefinition {
            elevation_mm: 110.,
            patches: vec![GradePatch {
                center_mm: [500_000., 800_000.],
                half_size_mm: [200., 100.],
                rise_mm: rise,
            }],
        };
        let id = EntityId::new();
        let mut vectors = vec![];
        profile(&ground, id, view, page, &mut vectors);
        vectors
            .into_iter()
            .map(|v| {
                assert_eq!(v.source, id);
                assert_eq!(v.role, VectorRole::Section);
                let VectorCurve::Line { a, b } = v.curve else {
                    panic!("Expected an exact line")
                };
                assert_eq!(v.preview_mm, [a, b]);
                [a, b]
            })
            .collect()
    }

    #[test]
    fn inner_outer_and_diagonal_edges_define_the_exact_grade() {
        let window = SectionWindow {
            u_mm: Some([-300., 300.]),
            v_mm: None,
        };
        for (offset, x, peak) in [(0., 100., 90.), (75., 150., 50.)] {
            let segments = lines(80., &cut(offset, window), None);
            let corners = [
                [-300., 10.],
                [-200., 10.],
                [-x, peak],
                [x, peak],
                [200., 10.],
                [300., 10.],
            ];
            assert_eq!(
                segments,
                corners.windows(2).map(|p| [p[0], p[1]]).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn a_lowered_patch_is_clipped_to_both_vertical_limits() {
        let window = SectionWindow {
            u_mm: Some([-300., 300.]),
            v_mm: Some([-50., -10.]),
        };
        assert_eq!(
            lines(-80., &cut(0., window), None),
            [[[-175., -10.], [-125., -50.]], [[125., -50.], [175., -10.]],]
        );
    }

    #[test]
    fn a_remote_cut_uses_the_printable_width_at_the_views_scale() {
        let page = Page::new("Site");
        let view = cut(250_000., SectionWindow::default());
        let segments = lines(80., &view, Some(&page));
        let margin = page.settings.margin_mm;
        let width = page.settings.dimensions()[0];
        assert_eq!(segments.len(), 1);
        let [a, b] = segments[0].map(|p| view.paper_point(p));
        assert!((a[0] - margin).abs() < 1e-8);
        assert!((b[0] - (width - margin)).abs() < 1e-8);
        assert_eq!(a[1], b[1]);
    }
}

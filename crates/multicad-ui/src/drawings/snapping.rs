//! Align a moving drawing view to other views and to the sheet in paper space.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct ViewSnap {
    pub adjustment_mm: [f64; 2],
    /// X is a vertical line and Y is a horizontal line.
    pub guides_mm: [Option<f64>; 2],
}

/// Each rectangle is `[min_x, min_y, max_x, max_y]` in paper millimeters.
/// The caller supplies the printable border, the paper center, and a threshold
/// converted from the viewport's screen units to paper millimeters.
pub(super) fn snap_view(
    moving: [f64; 4],
    axes: [bool; 2],
    references: &[[f64; 4]],
    printable: [f64; 4],
    paper_center: [f64; 2],
    threshold_mm: f64,
) -> ViewSnap {
    let mut snap = ViewSnap::default();
    if !threshold_mm.is_finite() || threshold_mm < 0. {
        return snap;
    }
    for (axis, enabled) in axes.into_iter().enumerate() {
        let Some(moving_anchors) = anchors(moving, axis).filter(|_| enabled) else {
            continue;
        };
        let margins = anchors(printable, axis)
            .into_iter()
            .flat_map(|[min, _, max]| [min, max]);
        let view_anchors = references
            .iter()
            .filter_map(|rect| anchors(*rect, axis))
            .flatten();
        let nearest = std::iter::once(paper_center[axis])
            .chain(margins)
            .chain(view_anchors)
            .flat_map(|guide| moving_anchors.map(|anchor| (guide - anchor, guide)))
            .filter(|(adjustment, _)| adjustment.abs() <= threshold_mm)
            .min_by(|(a, a_guide), (b, b_guide)| {
                a.abs()
                    .total_cmp(&b.abs())
                    .then_with(|| a_guide.total_cmp(b_guide))
                    .then_with(|| a.total_cmp(b))
            });
        if let Some((adjustment, guide)) = nearest {
            snap.adjustment_mm[axis] = adjustment;
            snap.guides_mm[axis] = Some(guide);
        }
    }
    snap
}

fn anchors(rect: [f64; 4], axis: usize) -> Option<[f64; 3]> {
    let (min, max) = (rect[axis], rect[axis + 2]);
    (min.is_finite() && max.is_finite() && min <= max).then(|| [min, min.midpoint(max), max])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRINTABLE: [f64; 4] = [10., 10., 190., 110.];
    const PAPER_CENTER: [f64; 2] = [100., 60.];

    #[test]
    fn aligns_an_edge_and_a_cross_anchor_on_independent_axes() {
        let snap = snap_view(
            [30.4, 33., 52., 49.4],
            [true; 2],
            &[[30., 40., 70., 60.]],
            PRINTABLE,
            PAPER_CENTER,
            1.,
        );
        assert_eq!(snap.guides_mm, [Some(30.), Some(50.)]);
        assert!((snap.adjustment_mm[0] + 0.4).abs() < 1e-12);
        assert!((snap.adjustment_mm[1] - 0.6).abs() < 1e-12);
    }

    #[test]
    fn aligns_to_every_sheet_margin_and_to_both_paper_centerlines() {
        for (moving, guide, adjustment) in [
            ([11., 11., 31., 31.], [10., 10.], -1.),
            ([169., 89., 189., 109.], [190., 110.], 1.),
            ([89., 49., 109., 69.], [100., 60.], 1.),
        ] {
            let snap = snap_view(moving, [true; 2], &[], PRINTABLE, PAPER_CENTER, 1.);
            assert_eq!(snap.guides_mm, guide.map(Some));
            assert_eq!(snap.adjustment_mm, [adjustment; 2]);
        }
    }

    #[test]
    fn chooses_the_nearest_compatible_guide_regardless_of_reference_order() {
        let get_snap = |references: &[[f64; 4]]| {
            snap_view(
                [30., 33., 50., 47.],
                [true, false],
                references,
                PRINTABLE,
                PAPER_CENTER,
                2.,
            )
        };
        let left = [29., 33., 60., 55.];
        let right = [31., 33., 59., 60.];
        let farther = [55., 33., 62., 57.];
        let expected = ViewSnap {
            adjustment_mm: [-1., 0.],
            guides_mm: [Some(29.), None],
        };
        assert_eq!(get_snap(&[left, right, farther]), expected);
        assert_eq!(get_snap(&[farther, right, left]), expected);
        assert_eq!(get_snap(&[farther]), ViewSnap::default());
    }

    #[test]
    fn invalid_threshold_cannot_move_a_view() {
        for threshold in [-1., f64::NAN, f64::INFINITY] {
            assert_eq!(
                snap_view(
                    [11., 11., 31., 31.],
                    [true; 2],
                    &[],
                    PRINTABLE,
                    PAPER_CENTER,
                    threshold,
                ),
                ViewSnap::default()
            );
        }
    }
}

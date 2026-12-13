//! Display-only overlay. The sampled ticks never participate in fit, picking or export.
use super::*;
use multicad_core::constraint_sketch::Curve;
use std::collections::BTreeSet;

pub(super) struct Comb {
    pub(super) enabled: bool,
    scale: f64,
}
impl Default for Comb {
    fn default() -> Self {
        Self {
            enabled: false,
            scale: 1.,
        }
    }
}
impl Comb {
    pub(super) fn inspector(&mut self, ui: &mut egui::Ui) {
        use crate::localization::text;
        ui.checkbox(&mut self.enabled, text("Curvature comb"));
        if self.enabled {
            ui.label(text("Comb scale"));
            ui.add(
                egui::Slider::new(&mut self.scale, 0.01..=100.)
                    .logarithmic(true)
                    .suffix("×"),
            );
            ui.small(text("Longer ticks mark tighter bends. Display only."));
        }
    }

    pub(super) fn segments(&self, g: &Geometry, frame: Frame) -> Vec<[[f64; 3]; 2]> {
        let Geometry::BSpline { poles, basis, .. } = g else {
            return vec![];
        };
        let Ok(samples) = basis.curvature_comb(poles) else {
            return vec![];
        };
        samples
            .into_iter()
            .filter_map(|[p, v]| {
                // A 10 mm radius yields a 5 mm tick at 1×. Draw toward the
                // outside so neighboring normals of a circle do not converge.
                if v == [0., 0.] {
                    return None;
                }
                let tip = std::array::from_fn(|j| p[j] - v[j] * 50. * self.scale);
                tip.iter()
                    .all(|c| c.is_finite() && c.abs() <= 1e9)
                    .then(|| [frame.point(p), frame.point(tip)])
            })
            .collect()
    }
}
impl SketchEditor {
    pub(super) fn comb_selected(&self, curve: &Curve, highlight: &BTreeSet<EntityId>) -> bool {
        matches!(&curve.kind,CurveKind::BSpline{poles,..} if
            self.element==Some(curve.id)||highlight.contains(&curve.id)||self.constraints.selected(curve.id)||poles.iter().any(|id|self.constraints.selected(*id)))
    }
}

#[test]
fn comb_follows_selected_spline_and_pole_and_only_scales_the_display() {
    use multicad_core::constraint_sketch::SplineBasis;
    let mut editor = SketchEditor::default();
    let poles: [EntityId; 3] = std::array::from_fn(|_| EntityId::new());
    let basis = SplineBasis::open_uniform(2, 3).unwrap();
    let curve = Curve {
        id: EntityId::new(),
        construction: false,
        kind: CurveKind::BSpline {
            poles: poles.to_vec(),
            basis: basis.clone(),
        },
    };
    let geometry = Geometry::BSpline {
        id: curve.id,
        basis,
        poles: vec![[0., 0.], [5., 10.], [10., 0.]],
    };
    let highlight = BTreeSet::new();
    assert!(!editor.comb_selected(&curve, &highlight));
    editor.element = Some(curve.id);
    assert!(editor.comb_selected(&curve, &highlight));
    editor.element = None;
    assert!(editor.comb_selected(&curve, &BTreeSet::from([curve.id])));
    editor.constraints.select_geometry(poles[1], None, false);
    assert!(editor.comb_selected(&curve, &highlight));
    let frame = Datum::Yz.frame();
    let mut comb = Comb::default();
    let first = comb.segments(&geometry, frame);
    comb.scale = 2.;
    let second = comb.segments(&geometry, frame);
    assert_eq!(first.len(), 48);
    for ([base, a], [same, b]) in first.into_iter().zip(second) {
        assert_eq!(base, same);
        assert_eq!(a[0], 0.);
        for i in 0..3 {
            assert!((2. * (a[i] - base[i]) - (b[i] - base[i])).abs() < 1e-10);
        }
    }
}

//! Reduced-order screening results. Colors always refer to the unmodified model.
use super::*;
use multicad_core::simulation::deformation::{self, Part};

#[derive(Default)]
pub(super) struct Preview {
    values: BTreeMap<OccurrencePath, Result<f64, String>>,
    max: f64,
    fallback: usize,
    error: Option<String>,
}

const UNAVAILABLE: [u8; 4] = [116, 125, 137, 255];

fn ramp(t: f64) -> [u8; 4] {
    const STOPS: [[u8; 4]; 5] = [
        [47, 116, 232, 255],
        [43, 199, 217, 255],
        [110, 213, 147, 255],
        [251, 203, 74, 255],
        [242, 83, 60, 255],
    ];
    let i = t.clamp(0., 1.) * 4.;
    let n = (i as usize).min(3);
    std::array::from_fn(|j| {
        let start = STOPS[n][j] as f64;
        (start + (STOPS[n + 1][j] as f64 - start) * (i - n as f64)).round() as u8
    })
}

impl Preview {
    pub(super) fn evaluate(
        session: &Session,
        scene: &Scene,
        study: &ForceStudy,
        result: &ForceResult,
    ) -> Self {
        let mut preview = Self::default();
        let Some(info) = scene.assembly_evaluation() else {
            return preview;
        };
        let leaves: BTreeMap<_, _> = info.leaves.iter().map(|leaf| (&leaf.path, leaf)).collect();
        let loads = &result.body.loads;
        let mut ids = BTreeMap::new();
        let parts: Vec<_> = loads
            .iter()
            .enumerate()
            .map(|(i, row)| {
                ids.insert(&row.path, i);
                let fixed = result.fixed.contains(&row.path);
                let modulus = row
                    .material
                    .and_then(|id| simulation::elastic_modulus_mpa(session, id));
                if modulus.is_none() && !fixed {
                    preview.fallback += 1;
                }
                Part {
                    bounds_mm: scene
                        .native_leaf_bounds(leaves[&row.path])
                        .unwrap_or([[0.; 3]; 2]),
                    elastic_modulus_mpa: modulus.unwrap_or(study.fallback_modulus_mpa),
                    force_n: row.load.as_ref().ok().map(|load| load.force_n),
                    fixed,
                }
            })
            .collect();
        // ForceStudy::solve has validated the paths against this same receipt.
        let links: Vec<_> = study
            .rigid_links
            .iter()
            .map(|[a, b]| (ids[a], ids[b]))
            .collect();
        let groups: Vec<_> = result
            .groups
            .iter()
            .map(|paths| paths.iter().map(|path| ids[path]).collect())
            .collect();
        match deformation::solve(&parts, &links, &groups) {
            Ok(values) => {
                for (row, value) in loads.iter().zip(values) {
                    if let Ok(mm) = value {
                        preview.max = preview.max.max(mm);
                    }
                    preview.values.insert(row.path.clone(), value);
                }
            }
            Err(error) => preview.error = Some(error),
        }
        preview
    }
    pub(super) fn color(&self, path: &OccurrencePath) -> [u8; 4] {
        self.values
            .get(path)
            .and_then(|v| v.as_ref().ok())
            .map_or(UNAVAILABLE, |v| {
                ramp(if self.max > 0. { *v / self.max } else { 0. })
            })
    }
    pub(super) fn legend(&self, ui: &mut egui::Ui, selected: Option<&OccurrencePath>) {
        controls::form_section(ui, text("Estimated displacement"), None);
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, text(error));
            return;
        }
        let (bar, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.), egui::Sense::hover());
        for i in 0..64 {
            let frac = i as f32 / 64.;
            let color = ramp(if self.max > 0. { i as f64 / 63. } else { 0. });
            ui.painter().rect_filled(
                egui::Rect::from_min_size(
                    bar.min + egui::vec2(frac * bar.width(), 0.),
                    egui::vec2(bar.width() / 64. + 0.5, bar.height()),
                ),
                0.,
                egui::Color32::from_rgb(color[0], color[1], color[2]),
            );
        }
        ui.horizontal(|ui| {
            ui.label("0 mm");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{} mm", number(self.max)));
            });
        });
        if let Some(value) = selected.and_then(|path| self.values.get(path)) {
            match value {
                Ok(mm) => ui.strong(format!("{}  {} mm", text("Selected"), number(*mm))),
                Err(e) => ui.colored_label(ui.visuals().warn_fg_color, text(e)),
            };
        }
        let missing = self.values.values().filter(|v| v.is_err()).count();
        if missing > 0 {
            ui.label(format!("{missing} {}", text("in gray · no estimate")));
        }
        if self.fallback > 0 {
            ui.label(format!(
                "{} {}",
                self.fallback,
                text("parts use the reference modulus.")
            ));
        }
        ui.weak(text(
            "Part centers · rectangular beam estimate. No contact, stress or failure analysis.",
        ));
    }
}

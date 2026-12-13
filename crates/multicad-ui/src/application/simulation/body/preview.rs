//! Reduced-order screening results. Colors always refer to the unmodified model.
use super::*;
use multicad_core::simulation::deformation::{self, Part};
use simulation::DisplacementScale;

#[derive(Default)]
pub(super) struct Preview {
    pub(super) connections: Vec<Result<simulation::ConnectionDemand, String>>,
    pub(super) balance: Option<Result<simulation::Balance, &'static str>>,
    pub(super) contours: BTreeMap<OccurrencePath, crate::viewport::ForceContour>,
    pub(super) values: BTreeMap<OccurrencePath, Result<deformation::Profile, String>>,
    pub(super) payloads: BTreeMap<OccurrencePath, f64>,
    scale: DisplacementScale,
    pub(super) max: f64,
    fallback: usize,
    error: Option<String>,
}

pub(super) const PAYLOAD: [u8; 4] = [190, 188, 177, 255];
const UNAVAILABLE: [u8; 4] = [116, 125, 137, 255];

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
        let mut fallback = Vec::new();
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
                    fallback.push(&row.path);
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
        preview.connections = study
            .connections
            .iter()
            .map(|check| {
                result.connection_demand(study, check, |path| Some(parts[ids[path]].bounds_mm))
            })
            .collect();
        preview.balance = Some(result.balance(|path| Some(parts[ids[path]].bounds_mm)));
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
        match deformation::solve_profiles(&parts, &links, &groups) {
            Ok(values) => {
                for (row, value) in loads.iter().zip(values) {
                    if let Ok(span) = &value {
                        // Rigid loads affect their support but have no bending field.
                        if span.payload
                            && let Ok(load) = &row.load
                        {
                            preview.payloads.insert(row.path.clone(), load.mass_kg);
                            continue;
                        }
                        preview.max = span.samples_mm.iter().copied().fold(preview.max, f64::max);
                    }
                    preview.values.insert(row.path.clone(), value);
                }
                preview.fallback = fallback
                    .into_iter()
                    .filter(|path| !preview.payloads.contains_key(*path))
                    .count();
                preview.recolor(study.displacement_scale);
            }
            Err(error) => preview.error = Some(error),
        }
        preview
    }
    pub(super) fn color(&self, path: &OccurrencePath) -> [u8; 4] {
        if self.payloads.contains_key(path) {
            return PAYLOAD;
        }
        self.values
            .get(path)
            .and_then(|v| v.as_ref().ok())
            .map_or(UNAVAILABLE, |v| {
                self.tint(v.samples_mm[v.samples_mm.len() / 2])
            })
    }

    fn range(&self) -> [f64; 2] {
        self.scale.range_mm.unwrap_or([0., self.max])
    }
    fn relative(&self, mm: f64) -> f64 {
        let [lo, hi] = self.range();
        if hi > lo { (mm - lo) / (hi - lo) } else { 0. }
    }
    fn tint(&self, mm: f64) -> [u8; 4] {
        scale::ramp(self.scale.palette, self.relative(mm))
    }
    pub(super) fn recolor(&mut self, scale: DisplacementScale) {
        self.scale = scale;
        for (path, value) in &self.values {
            if let Ok(span) = value
                && span.samples_mm.len() > 1
            {
                let values = span
                    .samples_mm
                    .iter()
                    .map(|&mm| self.relative(mm).clamp(-1e30, 1e30) as f32)
                    .collect();
                self.contours.insert(
                    path.clone(),
                    crate::viewport::ForceContour {
                        axis: span.axis,
                        start: span.min_mm,
                        end: span.max_mm,
                        values,
                        stops: scale::stops(scale.palette),
                    },
                );
            }
        }
    }

    pub(super) fn probe(&self, path: &OccurrencePath, point: [f64; 3]) -> Option<f64> {
        let span = self.values.get(path)?.as_ref().ok()?;
        let n = span.samples_mm.len() - 1;
        if n == 0 {
            return Some(span.samples_mm[0]);
        }
        let at = ((point[span.axis] - span.min_mm) / (span.max_mm - span.min_mm)).clamp(0., 1.)
            * n as f64;
        let a = span.samples_mm[at.floor() as usize];
        let b = span.samples_mm[at.ceil() as usize];
        Some(a + (b - a) * at.fract())
    }

    fn plot(&self, ui: &mut egui::Ui, span: &deformation::Profile) {
        let peak = span.samples_mm.iter().copied().fold(0., f64::max);
        ui.strong(format!(
            "{}  {} mm",
            text("Peak on selection"),
            number(peak)
        ));
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 64.), egui::Sense::hover());
        let points = span
            .samples_mm
            .iter()
            .enumerate()
            .map(|(i, &mm)| {
                let x = i as f32 / (span.samples_mm.len() - 1) as f32;
                let y = if peak > 0. { (mm / peak) as f32 } else { 0. };
                egui::pos2(
                    rect.left() + rect.width() * x,
                    rect.top() + 4. + (rect.height() - 8.) * y,
                )
            })
            .collect::<Vec<_>>();
        let painter = ui.painter_at(rect);
        painter.line_segment(
            [points[0], *points.last().unwrap()],
            egui::Stroke::new(1., ui.visuals().weak_text_color()),
        );
        for (pair, mm) in points.windows(2).zip(&span.samples_mm) {
            let [r, g, b, _] = self.tint(*mm);
            painter.line_segment(
                [pair[0], pair[1]],
                egui::Stroke::new(2., egui::Color32::from_rgb(r, g, b)),
            );
        }
        let axis = ["X", "Y", "Z"][span.axis];
        ui.small(format!(
            "{axis}  {} … {} mm",
            number(span.min_mm),
            number(span.max_mm)
        ));
    }
    pub(super) fn legend(
        &self,
        ui: &mut egui::Ui,
        selected: Option<&OccurrencePath>,
        hide_loads: &mut bool,
    ) {
        controls::form_section(ui, text("Estimated displacement"), None);
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().error_fg_color, text(error));
            return;
        }
        let (bar, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.), egui::Sense::hover());
        let [lo, hi] = self.range();
        for i in 0..64 {
            let frac = i as f32 / 64.;
            let color = scale::ramp(
                self.scale.palette,
                if hi > lo { i as f64 / 63. } else { 0. },
            );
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
            ui.label(format!("{} mm", number(lo)));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(format!("{} mm", number(hi)));
            });
        });
        if self.scale.range_mm.is_some() {
            ui.small(format!(
                "{} · {} mm",
                text("Calculated peak"),
                number(self.max)
            ));
        }
        if !self.payloads.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let (patch, _) = ui.allocate_exact_size(egui::vec2(12., 12.), egui::Sense::hover());
                let [r, g, b, _] = PAYLOAD;
                ui.painter()
                    .rect_filled(patch, 2., egui::Color32::from_rgb(r, g, b));
                ui.label(format!(
                    "{} · {} kg",
                    text("Rigid loads"),
                    number(self.payloads.values().sum())
                ));
            });
            ui.checkbox(hide_loads, text("Hide loads, keep their weight"));
        }
        if selected.is_some_and(|p| self.payloads.contains_key(p)) {
            ui.label(text(
                "This part loads the support. Its bending is not modeled.",
            ));
        } else if let Some(value) = selected.and_then(|path| self.values.get(path)) {
            match value {
                Ok(span) if span.samples_mm.len() > 1 => self.plot(ui, span),
                Ok(span) => {
                    ui.strong(format!(
                        "{}  {} mm",
                        text("Selected"),
                        number(span.samples_mm[0])
                    ));
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().warn_fg_color, text(e));
                }
            };
        } else if !self.contours.is_empty() {
            ui.label(text(
                "Hover to read a value. Select a span to see its curve.",
            ));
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
            "Beam estimates along supported spans. Other parts use one value. No stress or failure analysis.",
        ));
    }
}

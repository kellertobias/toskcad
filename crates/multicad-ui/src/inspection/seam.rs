use super::*;
use crate::localization::text;
use continuity::{CURVATURE_PER_MM, Continuity, GAP_MM, SeamSample, TANGENT_DEG};
use egui::Color32;

fn color(grade: Continuity) -> Color32 {
    match grade {
        Continuity::Gap => Color32::LIGHT_RED,
        Continuity::Position => Color32::from_rgb(255, 172, 78),
        Continuity::Tangent => Color32::LIGHT_BLUE,
        Continuity::Curvature => Color32::LIGHT_GREEN,
    }
}
fn label(grade: Continuity) -> &'static str {
    text(match grade {
        Continuity::Gap => "Gap exceeds tolerance",
        Continuity::Position => "G0 · Position only",
        Continuity::Tangent => "G1 · Tangent",
        Continuity::Curvature => "G2 · Curvature",
    })
}
impl MeasurementInspector {
    pub(super) fn seam_result(&self, s: &Session) -> Option<&Result<Vec<SeamSample>, String>> {
        if !self.active
            || !self.seam_mode
            || self.feed.pending()
            || self.error.is_some()
            || self.feed.error.is_some()
        {
            return None;
        }
        let batch = self.feed.batch.as_ref()?;
        if batch.stamp.document != s.document().id() || batch.stamp.revision != s.revision() {
            return None;
        }
        let seam = batch.seam.as_ref()?;
        (self.refs[0].as_ref() == Some(&seam.edge)).then_some(&seam.result)
    }
    pub(super) fn show_seam(&mut self, ui: &mut egui::Ui, s: &Session) {
        ui.label(text(
            "Select an edge shared by two faces. Click another edge to compare.",
        ));
        if ui.button(text("Close Measure")).clicked() {
            self.close();
            return;
        }
        if let Some(error) = self.error.as_ref().or(self.feed.error.as_ref()) {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
            if ui.button(text("Retry measurement")).clicked() {
                self.error = None;
                self.feed.retry();
            }
            return;
        }
        if self.feed.pending() {
            ui.label(text("Measuring current B-rep…"));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        let samples = match self.seam_result(s) {
            Some(Ok(samples)) => samples,
            Some(Err(message)) => {
                ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(message));
                return;
            }
            None => return,
        };
        let Some(grade) = samples.iter().map(|s| s.grade()).min() else {
            return;
        };
        ui.separator();
        ui.colored_label(color(grade), label(grade));
        ui.small(text("Worst sampled result · value / tolerance"));
        let max = |metric: fn(&SeamSample) -> f64| samples.iter().map(metric).fold(0., f64::max);
        ui.label(text("Position gap"));
        ui.monospace(format!("{:.6} / {GAP_MM} mm", max(|s| s.gap_mm)));
        ui.label(text("Tangent mismatch"));
        ui.monospace(format!("{:.4} / {TANGENT_DEG}°", max(|s| s.angle_deg)));
        ui.label(text("Cross-seam curvature difference"));
        ui.monospace(format!(
            "{:.6} / {CURVATURE_PER_MM} mm⁻¹",
            max(|s| s.curvature_per_mm)
        ));
        ui.separator();
        ui.small(text("Stations along the edge · hover for values"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, sample) in samples.iter().enumerate() {
                let grade = sample.grade();
                ui.colored_label(color(grade), format!("{}", i + 1))
                    .on_hover_text(format!(
                        "{}\n{:.6} mm\n{:.4}°\n{:.6} mm⁻¹",
                        label(grade),
                        sample.gap_mm,
                        sample.angle_deg,
                        sample.curvature_per_mm
                    ));
            }
        });
        ui.small(text(
            "Samples exclude the endpoints. Small defects between samples can be missed.",
        ));
    }

    pub(super) fn paint_seam(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: Camera,
        s: &Session,
        section: Option<SectionPlane>,
    ) {
        let Some(Ok(samples)) = self.seam_result(s) else {
            return;
        };
        for (i, sample) in samples.iter().enumerate() {
            if section.is_some_and(|p| !p.contains(sample.point_mm)) {
                continue;
            }
            let [x, y, z] = camera.project(sample.point_mm.map(|v| v as f32), rect);
            let pos = egui::pos2(x, y);
            if z <= 0.1 || !rect.contains(pos) {
                continue;
            }
            let tint = color(sample.grade());
            painter.circle(pos, 4., tint, egui::Stroke::new(1., Color32::BLACK));
            if i == 0 || i + 1 == samples.len() {
                painter.text(
                    pos + egui::vec2(0., -7.),
                    egui::Align2::CENTER_BOTTOM,
                    i + 1,
                    egui::FontId::proportional(12.),
                    tint,
                );
            }
        }
    }
}

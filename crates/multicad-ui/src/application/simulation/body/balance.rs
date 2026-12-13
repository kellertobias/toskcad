//! World-space balance results shared between the inspector and the 3D view.
use super::{controls, egui, number, text, vector};
use crate::camera::Camera;
use egui::{Color32, Stroke};
use multicad_core::simulation::{Balance, SupportEdge};

fn label(edge: SupportEdge) -> &'static str {
    match edge {
        SupportEdge::MinX => "−X",
        SupportEdge::MaxX => "+X",
        SupportEdge::MinY => "−Y",
        SupportEdge::MaxY => "+Y",
    }
}

pub(super) fn inspector(
    ui: &mut egui::Ui,
    report: &Result<Balance, &'static str>,
    selected: &mut Option<SupportEdge>,
) {
    controls::form_section(ui, text("Center of mass"), None);
    let balance = match report {
        Ok(value) => value,
        Err(message) => {
            ui.colored_label(ui.visuals().warn_fg_color, text(message));
            return;
        }
    };
    ui.label(text("World X, Y, Z · mm"));
    ui.strong(vector(balance.center_mm));
    ui.weak(text(
        "Estimated from part bounds and mass, including hidden parts.",
    ));
    let Some(footprint) = &balance.footprint else {
        ui.label(text("Fix a base part to calculate the tipping moment."));
        return;
    };
    controls::form_section(ui, text("Support edge"), None);
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(selected, None, text("Auto"));
        for edge in SupportEdge::ALL {
            ui.selectable_value(selected, Some(edge), label(edge));
        }
    });
    let critical = footprint.critical_edge();
    let edge = selected.unwrap_or(critical);
    let moment = footprint.moment_nm(edge);
    ui.label(format!("{} · {}", text("Tipping moment"), label(edge)));
    let (state, color) = if moment > 0. {
        ("Outward", ui.visuals().error_fg_color)
    } else if moment < 0. {
        ("Restoring", ui.visuals().strong_text_color())
    } else {
        ("At balance", ui.visuals().warn_fg_color)
    };
    ui.colored_label(color, format!("{} N·m · {}", number(moment), text(state)));
    if !footprint.downward {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            text("No downward load. Floor contact is not assured."),
        );
    } else if moment <= 0. && footprint.moment_nm(critical) > 0. {
        ui.colored_label(
            ui.visuals().error_fg_color,
            text("Another edge has an outward moment."),
        );
    }
    ui.weak(text("All parts act as one body. Loads act at part centers. The rectangle covers the lowest fixed parts. No anchors or sliding are modeled."));
}

pub(super) struct Overlay<'a> {
    pub report: &'a Balance,
    pub edge: Option<SupportEdge>,
    pub detailed: bool,
}

impl Overlay<'_> {
    /// Paint only, so selecting even a very small part under the ring works.
    pub(super) fn paint(&self, painter: &egui::Painter, camera: Camera, rect: egui::Rect) {
        let dark = Color32::from_black_alpha(205);
        let yellow = Color32::from_rgb(255, 229, 76);
        let cyan = Color32::from_rgb(95, 231, 248);
        let line = |points, width: f32, color| {
            painter.line_segment(points, Stroke::new(width + 2., dark));
            painter.line_segment(points, Stroke::new(width, color));
        };
        if self.detailed
            && let Some(base) = &self.report.footprint
        {
            let selected = self.edge.unwrap_or_else(|| base.critical_edge());
            for edge in SupportEdge::ALL {
                let [a, b] = base.segment_mm(edge);
                if let Some(points) = camera.segment(a, b, rect) {
                    if edge == selected {
                        line(points, 3., yellow);
                    } else {
                        line(points, 1., cyan);
                    }
                }
            }
        }
        let center = self.report.center_mm;
        let floor = [center[0], center[1], self.report.floor_z_mm];
        if let Some(points) = camera.segment(center, floor, rect) {
            line(points, 1., cyan);
        }
        // Test the endpoints separately so a clipped line never creates
        // a spurious center marker on the camera's near plane.
        let point = |p| {
            camera
                .segment(p, p, rect)
                .map(|[pos, _]| pos)
                .filter(|pos| rect.contains(*pos))
        };
        if let Some(pos) = point(floor) {
            painter.circle_stroke(pos, 4., Stroke::new(4., dark));
            painter.circle_stroke(pos, 4., Stroke::new(2., cyan));
        }
        if let Some(pos) = point(center) {
            painter.circle_stroke(pos, 8., Stroke::new(4., dark));
            painter.circle_stroke(pos, 8., Stroke::new(2., yellow));
            painter.circle_filled(pos, 2., yellow);
            if self.detailed {
                let galley = painter.layout_no_wrap(
                    text("Center of mass").into(),
                    egui::FontId::proportional(12.),
                    yellow,
                );
                let mut origin = pos + egui::vec2(14., -galley.size().y / 2.);
                if origin.x + galley.size().x > rect.right() {
                    origin.x = pos.x - 14. - galley.size().x;
                }
                painter.rect_filled(
                    egui::Rect::from_min_size(origin, galley.size()).expand(3.),
                    3.,
                    dark,
                );
                painter.galley(origin, galley, yellow);
            }
        }
    }
}

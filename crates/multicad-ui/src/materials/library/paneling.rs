use super::number;
use crate::{controls, localization::text};
use eframe::egui::{self, Pos2, Stroke, Vec2};
use multicad_core::materials::{PanelEdgeProfile, PanelStockLayout, panel_cover_problem};
use std::collections::BTreeMap;

const COVER_LENGTH: &str = "Installed cover length";
const COVER_WIDTH: &str = "Installed cover width";

pub(super) fn show(
    ui: &mut egui::Ui,
    paneling: &mut Option<PanelStockLayout>,
    previous_dimensions: [f64; 2],
    [length_mm, width_mm]: [f64; 2],
    malformed: &mut BTreeMap<&'static str, String>,
) {
    if let Some(layout) = paneling {
        // A cover that equaled the previous physical size had no allowance.
        // An explicitly reduced cover stays as entered when stock size changes.
        if layout.cover_length_mm == previous_dimensions[0] {
            layout.cover_length_mm = length_mm;
        }
        if layout.cover_width_mm == previous_dimensions[1] {
            layout.cover_width_mm = width_mm;
        }
    }
    egui::CollapsingHeader::new(text("Paneling stock details"))
        .id_salt("paneling-stock-details")
        .default_open(paneling.is_some())
        .show(ui, |ui| {
            let mut specified = paneling.is_some();
            if ui
                .checkbox(&mut specified, text("Specify cover and edges"))
                .changed()
            {
                *paneling = specified.then_some(PanelStockLayout {
                    cover_length_mm: length_mm,
                    cover_width_mm: width_mm,
                    edges: [PanelEdgeProfile::Square; 4],
                });
                malformed.remove(COVER_LENGTH);
                malformed.remove(COVER_WIDTH);
            }
            let Some(layout) = paneling else {
                ui.small(text("Plain panels use their full physical size as cover."));
                return;
            };
            ui.small(text("Top view. Length runs left to right."));
            edge_diagram(ui, layout.edges);
            for (edge, label) in layout.edges.iter_mut().zip([
                "Left factory edge",
                "Right factory edge",
                "Bottom factory edge",
                "Top factory edge",
            ]) {
                let heading = ui.label(text(label));
                controls::inspector_combo(ui, label)
                    .selected_text(profile_label(*edge))
                    .show_ui(ui, |ui| {
                        for profile in [
                            PanelEdgeProfile::Square,
                            PanelEdgeProfile::Tongue,
                            PanelEdgeProfile::Groove,
                        ] {
                            ui.selectable_value(edge, profile, profile_label(profile));
                        }
                    })
                    .response
                    .labelled_by(heading.id);
            }
            ui.small(text(
                "Enter the installed cover from the supplier. It is the size visible when panels are joined.",
            ));
            let [left, right, bottom, top] = layout.edges;
            number(
                ui,
                COVER_LENGTH,
                &mut layout.cover_length_mm,
                "mm",
                |cover| panel_cover_problem(length_mm, cover, [left, right]),
                malformed,
            );
            number(
                ui,
                COVER_WIDTH,
                &mut layout.cover_width_mm,
                "mm",
                |cover| panel_cover_problem(width_mm, cover, [bottom, top]),
                malformed,
            );
        });
}

fn profile_label(profile: PanelEdgeProfile) -> &'static str {
    text(match profile {
        PanelEdgeProfile::Square => "Square edge",
        PanelEdgeProfile::Tongue => "Tongue",
        PanelEdgeProfile::Groove => "Groove",
    })
}

fn edge_diagram(ui: &mut egui::Ui, profiles: [PanelEdgeProfile; 4]) {
    let width = controls::inspector_width(ui).min(240.);
    if width < 40. {
        return;
    }
    let (frame, painter) = ui.allocate_painter(Vec2::new(width, 88.), egui::Sense::hover());
    let outline = frame.rect.shrink(14.);
    let edges: [(Pos2, Pos2, Vec2); 4] = [
        (outline.left_top(), outline.left_bottom(), -Vec2::X),
        (outline.right_top(), outline.right_bottom(), Vec2::X),
        (outline.left_bottom(), outline.right_bottom(), Vec2::Y),
        (outline.left_top(), outline.right_top(), -Vec2::Y),
    ];
    let stroke = Stroke::new(1.5, ui.visuals().strong_text_color());
    for (profile, (start, end, outward)) in profiles.into_iter().zip(edges) {
        let depth = match profile {
            PanelEdgeProfile::Square => 0.,
            PanelEdgeProfile::Tongue => 8.,
            PanelEdgeProfile::Groove => -8.,
        };
        if depth == 0. {
            painter.line_segment([start, end], stroke);
        } else {
            let a = start.lerp(end, 0.37);
            let b = start.lerp(end, 0.63);
            let offset = outward * depth;
            painter.line(vec![start, a, a + offset, b + offset, b, end], stroke);
        }
    }
}

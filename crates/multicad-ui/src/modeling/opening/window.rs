use crate::{controls, egui, localization};
use multicad_core::{
    constraint_sketch::Dimension,
    document::EntityId,
    model::{
        self, Hinge, OpeningKind, OpeningTypeDefinition, WindowPanel, WindowPanelMotion, length,
    },
};
use multicad_precision::PortableMath as _;

use super::{Diagram, Line, diagram};

struct DraftPanel {
    id: EntityId,
    panel: WindowPanel,
    malformed_width: Option<String>,
}

impl DraftPanel {
    fn new(width_mm: f64, motion: WindowPanelMotion) -> Self {
        Self {
            id: EntityId::new(),
            panel: WindowPanel { width_mm, motion },
            malformed_width: None,
        }
    }
}

pub(super) struct WindowTypeDraft {
    name: String,
    panels: Vec<DraftPanel>,
}

impl WindowTypeDraft {
    pub(super) fn new() -> Self {
        Self {
            name: localization::text("Window").to_owned(),
            panels: vec![
                DraftPanel::new(
                    600.,
                    WindowPanelMotion::Hinged {
                        hinge: Hinge::Start,
                    },
                ),
                DraftPanel::new(600., WindowPanelMotion::Hinged { hinge: Hinge::End }),
            ],
        }
    }

    pub(super) fn panels(&self) -> impl Iterator<Item = WindowPanel> + '_ {
        self.panels.iter().map(|row| row.panel.clone())
    }

    pub(super) fn definition(
        &self,
        height: Dimension,
        sill: Dimension,
    ) -> Result<(String, OpeningTypeDefinition), String> {
        let name = self.name.trim();
        if name.is_empty() || name.len() > 256 {
            return Err("Enter a window type name of 1–256 bytes".into());
        }
        let panels = self.checked_panels()?;
        Ok((
            name.into(),
            OpeningTypeDefinition {
                width: length(WindowPanel::total_width_mm(&panels).map_err(|e| e.to_string())?),
                kind: OpeningKind::PanelWindow { panels },
                height,
                sill,
            },
        ))
    }

    fn checked_panels(&self) -> Result<Vec<WindowPanel>, String> {
        if self.panels.iter().any(|row| row.malformed_width.is_some()) {
            return Err("Enter a numeric width for each window panel".into());
        }
        Ok(self.panels().collect())
    }

    pub(super) fn width_mm(&self) -> Option<f64> {
        WindowPanel::total_width_mm(&self.checked_panels().ok()?).ok()
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let name = ui.label(localization::text("Type name"));
        let mut changed = ui
            .add(
                controls::inspector_text_edit(&mut self.name)
                    .desired_width(controls::inspector_width(ui)),
            )
            .labelled_by(name.id)
            .changed();
        let removable = self.panels.len() > 1;
        let mut remove = None;
        for (index, row) in self.panels.iter_mut().enumerate() {
            ui.push_id(row.id, |ui| {
                let width_label = crate::localization::localized_format!(
                    "Panel {} width",
                    "Flügelbreite {}",
                    index + 1
                );
                changed |= crate::numeric_field::NumericField::new(&width_label, "mm")
                    .id(ui.make_persistent_id("width"))
                    .draft_value(ui, &mut row.panel.width_mm, &mut row.malformed_width)
                    .input
                    .changed();
                ui.horizontal(|ui| {
                    let motion_width = if removable { 75. } else { 0. };
                    let motion_control = controls::inspector_combo(ui, "motion")
                        .width((controls::inspector_width(ui) - motion_width).max(85.))
                        .selected_text(motion_text(row.panel.motion))
                        .show_ui(ui, |ui| {
                            for motion in MOTIONS {
                                changed |= ui
                                    .selectable_value(
                                        &mut row.panel.motion,
                                        motion,
                                        motion_text(motion),
                                    )
                                    .changed();
                            }
                        })
                        .response;
                    motion_control.widget_info(|| {
                        let label = crate::localization::localized_format!(
                            "Panel {} motion",
                            "Öffnungsart des Flügels {}",
                            index + 1
                        );
                        let mut info = egui::WidgetInfo::labeled(
                            egui::WidgetType::ComboBox,
                            ui.is_enabled(),
                            label,
                        );
                        info.current_text_value = Some(motion_text(row.panel.motion).to_owned());
                        info
                    });
                    if removable && ui.small_button(localization::text("Remove")).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            self.panels.remove(index);
            changed = true;
        }
        if self.panels.len() < WindowPanel::MAX_COUNT
            && ui.button(localization::text("Add panel")).clicked()
        {
            self.panels.push(DraftPanel::new(
                600.,
                WindowPanelMotion::Sliding {
                    direction: Hinge::End,
                },
            ));
            changed = true;
        }
        let panels: Vec<_> = self.panels().collect();
        show_layout(ui, &panels);
        changed
    }
}

const MOTIONS: [WindowPanelMotion; 4] = [
    WindowPanelMotion::Sliding {
        direction: Hinge::Start,
    },
    WindowPanelMotion::Sliding {
        direction: Hinge::End,
    },
    WindowPanelMotion::Hinged {
        hinge: Hinge::Start,
    },
    WindowPanelMotion::Hinged { hinge: Hinge::End },
];

fn motion_text(motion: WindowPanelMotion) -> &'static str {
    localization::text(match motion {
        WindowPanelMotion::Sliding {
            direction: Hinge::Start,
        } => "Sliding left",
        WindowPanelMotion::Sliding {
            direction: Hinge::End,
        } => "Sliding right",
        WindowPanelMotion::Hinged {
            hinge: Hinge::Start,
        } => "Hinged left",
        WindowPanelMotion::Hinged { hinge: Hinge::End } => "Hinged right",
    })
}

pub(super) fn arc_points(
    (center, radius, start, end): ([f64; 2], f64, f64, f64),
) -> impl Iterator<Item = [f64; 2]> {
    (0..=20).map(move |step| {
        let angle = start + (end - start) * f64::from(step) / 20.;
        let (sin, cos) = angle.portable_sin_cos();
        [center[0] + radius * cos, center[1] + radius * sin]
    })
}

pub(super) fn show_layout(ui: &mut egui::Ui, panels: &[WindowPanel]) {
    let Ok(total) = WindowPanel::total_width_mm(panels) else {
        return;
    };
    ui.label(crate::localization::localized_format!(
        "Total width {} mm",
        "Gesamtbreite {} mm",
        total
    ));
    let symbols = model::window_panel_plan_symbols(panels, 0.14 * total);
    let point = |p: [f64; 2]| p.map(|x| (x / total) as f32);
    let mut art = Diagram::new();
    for pair in symbols.lines {
        let [a, b] = pair.map(point);
        art = art.line(a, b, Line::Outline);
    }
    for arc in symbols.arcs {
        let points: Vec<_> = arc_points(arc).map(point).collect();
        art = art.path(&points, false, Line::Outline);
    }
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(controls::inspector_width(ui), 84.),
        egui::Sense::hover(),
    );
    diagram::thumbnail(ui, rect, &art);
}

pub(super) fn show_saved_layout(ui: &mut egui::Ui, panels: &[WindowPanel]) {
    show_layout(ui, panels);
    for (index, panel) in panels.iter().enumerate() {
        ui.small(crate::localization::localized_format!(
            "Panel {} · {} mm · {}",
            "Flügel {} · {} mm · {}",
            index + 1,
            panel.width_mm,
            motion_text(panel.motion)
        ));
    }
}

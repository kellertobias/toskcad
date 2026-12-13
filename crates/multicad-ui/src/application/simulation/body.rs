//! Static body loads use the complete model, independent of viewport visibility.
use super::{NumericField, Session, controls, egui, text};
use crate::viewport::{Scene, SceneFeed, SceneStamp};
use multicad_core::{
    document::Document,
    model::AssemblyLeafReceipt,
    simulation::{BodyResult, BodyStudy, GRAVITY_M_S2},
};

#[derive(Default)]
pub(super) struct Workspace {
    study: BodyStudy,
    custom: bool,
    malformed: [Option<String>; 3],
    filter: String,
    stamp: Option<SceneStamp>,
    rows: Vec<(usize, String)>,
    result: Option<Result<BodyResult, String>>,
}

fn current<'a>(session: &Session, feed: &'a SceneFeed) -> Option<&'a Scene> {
    feed.visible()
        .filter(|_| feed.is_current(session.document().id(), session.revision()))
        .map(AsRef::as_ref)
}

fn name(document: &Document, leaf: &AssemblyLeafReceipt) -> String {
    let path = &leaf.path;
    std::iter::once(path.root)
        .chain(path.members.iter().copied())
        .chain(
            (path.members.last().copied().unwrap_or(path.root) != leaf.component)
                .then_some(leaf.component),
        )
        .filter_map(|id| document.get(id).map(|e| e.name.as_str()))
        .collect::<Vec<_>>()
        .join(" › ")
}

// Small fasteners can weigh a fraction of a gram. Avoid displaying zero
// or losing a component of a large acceleration vector to rounding.
fn number(value: f64) -> String {
    if value == 0. {
        "0".into()
    } else if (0.001..1e6).contains(&value.abs()) {
        format!("{value:.3}")
    } else {
        format!("{value:.3e}")
    }
}

fn vector(values: [f64; 3]) -> String {
    values.map(number).join("   ")
}

impl Workspace {
    pub(super) fn controls(&mut self, ui: &mut egui::Ui, session: &Session, feed: &SceneFeed) {
        controls::form_section(ui, "Acceleration", None);
        let before = self.study.acceleration_m_s2;
        ui.radio_value(&mut self.custom, false, text("Earth gravity"));
        ui.radio_value(&mut self.custom, true, text("Custom acceleration"));
        if self.custom {
            ui.label(text("Enter signed components along the world axes."));
            for ((axis, value), malformed) in ["Acceleration X", "Acceleration Y", "Acceleration Z"]
                .into_iter()
                .zip(&mut self.study.acceleration_m_s2)
                .zip(&mut self.malformed)
            {
                NumericField::new(text(axis), "m/s²").draft_value(ui, value, malformed);
            }
        } else {
            self.study.acceleration_m_s2 = [0., 0., -GRAVITY_M_S2];
            self.malformed = Default::default();
            ui.label(format!("−{GRAVITY_M_S2} m/s² · Z"));
        }

        controls::form_section(
            ui,
            &format!("{}  ({})", text("Fixed parts"), self.study.fixed.len()),
            None,
        );
        ui.label(text(
            "Check a part in the table to hold it fixed, for example a floor.",
        ));

        if !self.study.fixed.is_empty()
            && controls::inspector_action(ui, text("Clear fixed parts"), true).clicked()
        {
            self.study.fixed.clear();
            self.result = None;
        }
        let scene = current(session, feed);
        let changed = self.stamp != scene.map(Scene::stamp);
        if changed {
            self.stamp = scene.map(Scene::stamp);
            self.rows.clear();
            if let Some(info) = scene.and_then(Scene::assembly_evaluation) {
                self.rows = info
                    .leaves
                    .iter()
                    .enumerate()
                    .map(|(index, leaf)| (index, name(session.document(), leaf)))
                    .collect();
                self.rows.sort_by(|a, b| a.1.cmp(&b.1));
                // Repeated placements can share both the definition and its
                // display name. Number equal paths in canonical receipt order.
                for group in self
                    .rows
                    .chunk_by_mut(|a, b| a.1 == b.1)
                    .filter(|g| g.len() > 1)
                {
                    for (n, (_, label)) in group.iter_mut().enumerate() {
                        label.push_str(&format!(" · {}", n + 1));
                    }
                }
            }
        }
        let valid = self.malformed.iter().all(Option::is_none);
        if changed || !valid || before != self.study.acceleration_m_s2 {
            self.result = None;
        }
        ui.add_space(8.);
        let enabled = valid && !self.rows.is_empty();
        let run = controls::inspector_action(ui, text("Run study"), enabled).clicked();
        if enabled
            && (run || changed)
            && let Some(scene) = scene
            && let Some(assembly) = scene.assembly_evaluation()
        {
            self.result = Some(self.study.solve(session.document(), assembly, |producer| {
                scene.native_volume_mm3(producer)
            }));
        }
        ui.label(text("Loads use each solid’s volume and material density. Fixed parts keep their own weight."));
    }

    pub(super) fn view(&mut self, ui: &mut egui::Ui, session: &Session, feed: &SceneFeed) {
        ui.heading(text("Forces"));
        if let Some(error) = feed.error() {
            ui.colored_label(ui.visuals().error_fg_color, text(error));
            return;
        }
        let Some(scene) = current(session, feed) else {
            ui.label(text("Waiting for the current model geometry…"));
            return;
        };
        let Some(info) = scene.assembly_evaluation() else {
            ui.label(text("Rebuild the model before calculating loads."));
            return;
        };
        if info.leaves.is_empty() {
            ui.label(text("Add a solid part to calculate loads."));
            return;
        }
        match &self.result {
            Some(Ok(report)) => {
                if let (Some(mass), Some(force)) = (report.total_mass_kg, report.total_force_n) {
                    ui.strong(format!(
                        "{}  {} kg     ·     {}  {} N",
                        text("Total mass"),
                        number(mass),
                        text("Total force (X, Y, Z)"),
                        vector(force)
                    ));
                    if let Some(reaction) = report.support_force_n {
                        ui.label(format!(
                            "{}  {} N",
                            text("Required support force on free parts (X, Y, Z)"),
                            vector(reaction)
                        ));
                        ui.weak(text("Combined balance only. Contact, stress and individual reactions are not calculated."));
                    }
                } else {
                    let count = report.loads.iter().filter(|row| row.load.is_err()).count();
                    ui.colored_label(
                        ui.visuals().warn_fg_color,
                        format!(
                            "{}  {count}",
                            text("Totals unavailable. Parts requiring attention")
                        ),
                    );
                }
            }
            Some(Err(message)) => {
                ui.colored_label(ui.visuals().error_fg_color, text(message));
            }
            None => {
                ui.label(text("Run the study to update the loads."));
            }
        }
        ui.add_space(8.);
        ui.add(
            controls::inspector_text_edit(&mut self.filter)
                .hint_text(text("Find a part"))
                .desired_width(ui.available_width().min(360.)),
        );
        ui.separator();
        let filter = self.filter.trim().to_lowercase();
        let rows: Vec<_> = self
            .rows
            .iter()
            .filter(|(_, name)| filter.is_empty() || name.to_lowercase().contains(&filter))
            .collect();
        let mut edited = false;
        let width = (ui.available_width() - 516.).max(216.);
        let height = ui.spacing().interact_size.y.max(24.);
        let cell = |ui: &mut egui::Ui, w: f32, value: &str| {
            ui.allocate_ui_with_layout(
                egui::vec2(w, height),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_width(w);
                    ui.add(egui::Label::new(value).truncate())
                        .on_hover_text(value)
                },
            );
        };
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .show_rows(ui, height, rows.len() + 1, |ui, range| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                for row in range {
                    ui.horizontal(|ui| {
                        if row == 0 {
                            for (w, label) in [
                                (width, "Fixed · Part"),
                                (130., "Material"),
                                (86., "kg/m³"),
                                (90., "Mass (kg)"),
                                (166., "Force (X, Y, Z) in N"),
                            ] {
                                cell(ui, w, text(label));
                            }
                            return;
                        }
                        let (i, label) = rows[row - 1];
                        let leaf = &info.leaves[*i];
                        let mut fixed = self.study.fixed.contains(&leaf.path);
                        let response = ui
                            .allocate_ui_with_layout(
                                egui::vec2(width, height),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    ui.set_width(width);
                                    ui.checkbox(&mut fixed, label.as_str())
                                },
                            )
                            .inner
                            .on_hover_text(format!(
                                "{label}\nX Y Z    {} mm",
                                vector(leaf.pose.translation_mm)
                            ));
                        if response.changed() {
                            if fixed {
                                self.study.fixed.insert(leaf.path.clone());
                            } else {
                                self.study.fixed.remove(&leaf.path);
                            }
                            edited = true;
                        }
                        let Some(Ok(report)) = &self.result else {
                            return;
                        };
                        let entry = &report.loads[*i];
                        let material = entry.material.and_then(|id| session.document().get(id));
                        cell(ui, 130., material.map_or("—", |e| e.name.as_str()));
                        match &entry.load {
                            Ok(load) => {
                                cell(ui, 86., &load.density_kg_m3.to_string());
                                cell(ui, 90., &number(load.mass_kg));
                                cell(ui, 166., &vector(load.force_n));
                            }
                            Err(error) => {
                                ui.colored_label(ui.visuals().warn_fg_color, text(error));
                            }
                        }
                    });
                }
            });
        if edited {
            self.result = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::egui;
    use crate::application::{frame_tests::wood_joint_panels, ui_harness::Harness};
    use multicad_core::{
        model::PanelPlane,
        simulation::{MaterialProperties, save_project_material},
    };

    #[test]
    fn forces_open_native_body_loads_and_allow_a_fixed_floor_and_side_acceleration() {
        let (mut session, [floor, _]) = wood_joint_panels(
            20.,
            [
                ("Floor", PanelPlane::Xy, [0.; 3], 500., 200.),
                ("Side", PanelPlane::Yz, [0., 0., 20.], 200., 250.),
            ],
        );
        save_project_material(
            &mut session,
            floor,
            MaterialProperties {
                density_kg_m3: 500.,
                elastic_modulus_mpa: 7000.,
                bending_strength_mpa: 30.,
                shear_strength_mpa: 2.,
            },
        )
        .unwrap();
        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1440., 1000.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.until("native gravity loads", |app| {
            app.current().simulation.body.result.is_some()
        });
        let body = &h.app.current().simulation.body;
        let gravity = body.result.as_ref().unwrap().as_ref().unwrap();
        assert!((gravity.total_mass_kg.unwrap() - 1.5).abs() < 1e-8);
        let output = h.render(vec![]);
        let x = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos.x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing gravity table cell {label}"))
        };
        assert!((x("Floor") - x("Side")).abs() < 1.);
        assert!((x("kg/m³") - x("500")).abs() < 1.);
        assert!((x("Mass (kg)") - x("1.000")).abs() < 1.);
        output.drop_without_applying_deltas();
        h.click_nth_checkbox("Floor", 0);
        h.click_label("Custom acceleration");
        h.type_into_field("Acceleration X", "-4");
        h.type_into_field("Acceleration Z", "0");
        assert!(h.app.current().simulation.body.result.is_none());
        h.click_label("Run study");
        let body = &h.app.current().simulation.body;
        let result = body.result.as_ref().unwrap().as_ref().unwrap();
        assert_eq!(body.study.fixed.first().unwrap().root, floor);
        assert!((result.support_force_n.unwrap()[0] - 2.).abs() < 1e-8);
        assert!((result.total_force_n.unwrap()[0] + 6.).abs() < 1e-8);
        assert_eq!(result.total_force_n.unwrap()[2], 0.);
        h.type_into_field("Acceleration X", "-");
        assert!(h.app.current().simulation.body.result.is_none());
        h.click_label("Earth gravity");
        h.click_label("Clear fixed parts");
        h.click_label("Run study");
        let body = &h.app.current().simulation.body;
        assert!(
            body.result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .support_force_n
                .is_none()
        );
        assert_eq!(h.revision(), 0);
    }
}

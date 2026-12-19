//! Static body loads use the complete model, independent of viewport visibility.
use super::{NumericField, Session, controls, egui, text};
use crate::viewport::{Scene, SceneFeed, SceneStamp};
use multicad_core::{document::Document, model::AssemblyLeafReceipt, simulation::GRAVITY_M_S2};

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

mod balance;
mod canvas;
mod connections;
mod inspector;
mod preview;
mod scale;
mod tools;
use multicad_core::{
    document::EntityId,
    model::OccurrencePath,
    simulation::{self, ForceResult, ForceScope, ForceStudy},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Copy, Clone, PartialEq, Eq)]
enum View {
    #[default]
    Adjust,
    Balance,
    Connections,
    Deformation,
    Table,
}

#[derive(Default)]
pub(super) struct Workspace {
    study: ForceStudy,
    initialized: bool,
    hide_loads: bool,
    scale_editor: scale::Editor,
    connection: connections::Editor,
    saved: Option<(EntityId, ForceStudy)>,
    title: String,
    notice: Option<String>,
    scopes: Vec<ForceScope>,
    view: View,
    canvas: canvas::Canvas,
    preview: preview::Preview,
    selected: BTreeSet<OccurrencePath>,
    connecting: bool,
    custom: bool,
    malformed: [Option<String>; 3],
    filter: String,
    stamp: Option<SceneStamp>,
    rows: Vec<(usize, String)>,
    names: BTreeMap<OccurrencePath, String>,
    hidden: BTreeSet<OccurrencePath>,
    reveal: bool,
    last: Option<ForceStudy>,
    result: Option<Result<ForceResult, String>>,
}

impl Workspace {
    fn single(&self) -> Option<&OccurrencePath> {
        if self.selected.len() == 1 {
            self.selected.first()
        } else {
            None
        }
    }

    fn paths(&self) -> Option<BTreeSet<OccurrencePath>> {
        Some(
            self.scopes
                .iter()
                .find(|s| s.id == self.study.scope)?
                .paths
                .iter()
                .cloned()
                .collect(),
        )
    }

    fn reset_selection(&mut self) {
        self.scale_editor = Default::default();
        self.connection = Default::default();
        self.select(None, false);
        self.canvas = Default::default();
        self.filter.clear();
        self.malformed = Default::default();
        self.last = None;
    }

    pub(super) fn prepare(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        feed: &SceneFeed,
        tree: &mut crate::model_tree::ModelTree,
        can_edit: bool,
    ) {
        let scene = current(session, feed);
        if scene.is_some() && !self.initialized {
            self.initialized = true;
            let mut saved = session
                .document()
                .entities()
                .filter_map(|e| simulation::force_study(e).map(|study| (e, study)));
            // A single saved setup has an unambiguous entry point. Leave
            // multi-study projects on the chooser and respect New study.
            if let Some((entity, study)) = saved.next()
                && saved.next().is_none()
            {
                self.open_study(Some((entity, study)));
                if !self.study.connections.is_empty() {
                    self.view = View::Connections;
                } else if !self.study.fixed.is_empty() && !self.study.rigid_links.is_empty() {
                    self.view = View::Deformation;
                }
            }
        }
        if self.stamp != scene.map(Scene::stamp) {
            self.last = None;
            self.result = None;
            self.preview = Default::default();
            self.stamp = scene.map(Scene::stamp);
            self.rows.clear();
            self.names.clear();
            self.scopes.clear();
            if let Some((id, original)) = &self.saved {
                let restored = session
                    .document()
                    .get(*id)
                    .and_then(simulation::force_study);
                if restored.as_ref() != Some(original) {
                    if self.study == *original {
                        self.study = restored.clone().unwrap_or_default();
                        self.custom =
                            self.study.acceleration_m_s2 != ForceStudy::default().acceleration_m_s2;
                        self.title = session
                            .document()
                            .get(*id)
                            .map_or(String::new(), |e| e.name.clone());
                        self.saved = restored.map(|s| (*id, s));
                    } else {
                        self.saved = None;
                        self.notice = Some(
                            text("The saved study changed. Your inputs are now a new study.")
                                .into(),
                        );
                    }
                    self.reset_selection();
                }
            }
            if let Some(info) = scene.and_then(Scene::assembly_evaluation) {
                match simulation::force_scopes(session.document(), info) {
                    Ok(scopes) => self.scopes = scopes,
                    Err(e) => self.notice = Some(e),
                }
            }
        }
        if let Some(scene) = scene {
            self.update(session, scene);
        }
        if self.view != View::Table {
            self.tree(ui, session, scene, tree, can_edit);
        }
    }

    fn update(&mut self, session: &Session, scene: &Scene) {
        let Some(info) = scene.assembly_evaluation() else {
            return;
        };
        if self.malformed.iter().any(Option::is_some) {
            self.result = None;
            self.last = None;
            self.preview = Default::default();
            return;
        }
        if self.notice.as_deref() == Some(text("Study saved"))
            && self
                .saved
                .as_ref()
                .is_some_and(|(_, original)| original != &self.study)
        {
            self.notice = None;
        }
        if self.last.as_ref() == Some(&self.study) {
            return;
        }
        if self
            .last
            .as_ref()
            .is_none_or(|s| s.scope != self.study.scope)
        {
            let paths = self.paths().unwrap_or_default();
            self.selected.retain(|p| paths.contains(p));
            self.rows = info
                .leaves
                .iter()
                .enumerate()
                .filter(|(_, l)| paths.contains(&l.path))
                .map(|(i, l)| (i, name(session.document(), l)))
                .collect();
            self.rows.sort_by(|a, b| a.1.cmp(&b.1));
            for group in self
                .rows
                .chunk_by_mut(|a, b| a.1 == b.1)
                .filter(|g| g.len() > 1)
            {
                for (n, (_, label)) in group.iter_mut().enumerate() {
                    label.push_str(&format!(" · {}", n + 1));
                }
            }
            self.hidden.clear();
            if let Ok(index) = multicad_core::hierarchy::Index::new(session.document()) {
                for (i, _) in &self.rows {
                    let leaf = &info.leaves[*i];
                    let hidden = std::iter::once(leaf.path.root)
                        .chain(leaf.path.members.iter().copied())
                        .chain([leaf.component])
                        .any(|id| matches!(index.effective_visibility(id), Ok(false)));
                    if hidden {
                        self.hidden.insert(leaf.path.clone());
                    }
                }
            }
            self.names = self
                .rows
                .iter()
                .map(|(i, s)| (info.leaves[*i].path.clone(), s.clone()))
                .collect();
        }
        let result = self
            .study
            .solve(session.document(), info, |id| scene.native_volume_mm3(id));
        self.preview = result
            .as_ref()
            .map(|r| preview::Preview::evaluate(session, scene, &self.study, r))
            .unwrap_or_default();
        self.result = Some(result);
        self.last = Some(self.study.clone());
    }

    fn colors(&self) -> BTreeMap<OccurrencePath, [u8; 4]> {
        let report = self.result.as_ref().and_then(|r| r.as_ref().ok());
        let hardware = self.hardware_colors();
        self.names
            .keys()
            .filter(|path| !self.hidden.contains(*path))
            .filter(|path| {
                self.view != View::Deformation
                    || !self.hide_loads
                    || !self.preview.payloads.contains_key(*path)
            })
            .map(|path| {
                let color = if self.view == View::Deformation {
                    self.preview.color(path)
                } else if let Some(&tint) = hardware.get(path) {
                    tint
                } else if self.selected.contains(path) {
                    [255, 175, 53, 255]
                } else if report.is_some_and(|r| r.fixed.contains(path)) {
                    [70, 152, 239, 255]
                } else if self.study.inputs.contains_key(path) {
                    if self.view == View::Connections {
                        [241, 153, 51, 255]
                    } else {
                        [83, 208, 156, 255]
                    }
                } else if self.view == View::Connections {
                    if self
                        .connection
                        .link
                        .as_ref()
                        .is_some_and(|pair| pair.contains(path))
                    {
                        [75, 156, 182, 255]
                    } else {
                        [157, 167, 182, 255]
                    }
                } else if self
                    .study
                    .rigid_links
                    .iter()
                    .any(|pair| pair.contains(path))
                {
                    [161, 139, 220, 255]
                } else {
                    [171, 186, 202, 255]
                };
                (path.clone(), color)
            })
            .collect()
    }
    pub(super) fn view(&mut self, ui: &mut egui::Ui, session: &Session, feed: &SceneFeed) {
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
        if self.view != View::Table {
            let colors = self.colors();
            if colors.is_empty() {
                ui.label(text("Show a part in the Model tree to see it here."));
                return;
            }
            let overlay = self
                .preview
                .balance
                .as_ref()
                .and_then(|b| b.as_ref().ok())
                .filter(|_| matches!(self.view, View::Balance | View::Adjust))
                .map(|report| balance::Overlay {
                    report,
                    edge: self.study.support_edge,
                    detailed: self.view == View::Balance,
                });
            match self.canvas.show(
                ui,
                scene,
                &colors,
                overlay,
                (self.view == View::Deformation).then_some(&self.preview),
                if self.view == View::Connections && self.result.as_ref().is_some_and(Result::is_ok)
                {
                    &self.study.connections
                } else {
                    &[]
                },
            ) {
                Ok(Some(choice)) => {
                    self.select(choice, tools::multiple(ui));
                    self.reveal = true;
                    ui.ctx().request_repaint();
                }
                Err(e) => {
                    ui.colored_label(ui.visuals().error_fg_color, text(&e));
                }
                _ => {}
            }
            return;
        }
        let loads: BTreeMap<_, _> = self
            .result
            .as_ref()
            .and_then(|r| r.as_ref().ok())
            .into_iter()
            .flat_map(|r| r.body.loads.iter())
            .map(|r| (&r.path, r))
            .collect();
        match &self.result {
            Some(Ok(r)) => {
                let report = &r.body;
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
                ui.label(text("Enter valid acceleration values."));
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
                        let Some(entry) = loads.get(&leaf.path) else {
                            return;
                        };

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
            self.last = None;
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
    fn loaded_bookcase_opens_with_distinct_shelf_displacements_and_balance() {
        use multicad_core::project_file;
        let mut bytes = &include_bytes!("../../../../../examples/heavy-books.tcd")[..];
        let loaded = project_file::read(
            &mut bytes,
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        let mut h = Harness::with_size(loaded.project.document, egui::vec2(1440., 1000.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.until("saved gravity study", |app| {
            app.current().simulation.body.result.is_some()
        });
        let body = &h.app.current().simulation.body;
        assert_eq!(body.title, "Heavy books");
        assert!(body.view == super::View::Deformation);
        let result = body.result.as_ref().unwrap().as_ref().unwrap();
        assert!(result.unsupported.is_empty());
        assert_eq!(result.groups.len(), 3);
        let colors = body.colors();
        assert_eq!(colors.len(), 40);
        let mut mass = 0.;
        let mut books = 0;
        for row in &result.body.loads {
            if body.names[&row.path].starts_with("Volume ") {
                assert_eq!(colors[&row.path], super::preview::PAYLOAD);
                assert!(body.preview.probe(&row.path, [0.; 3]).is_none());
                mass += row.load.as_ref().unwrap().mass_kg;
                books += 1;
            }
        }
        assert_eq!(books, 33);
        assert!(mass > 140. && mass < 150., "book mass {mass}");
        let shelf_colors = ["Shelf 1", "Shelf 2", "Shelf 3"].map(|shelf| {
            let path = body
                .names
                .iter()
                .find(|(_, name)| name.as_str() == shelf)
                .unwrap()
                .0;
            let span = &body.preview.contours[path];
            assert_eq!(span.axis, 0);
            let at = |x| body.preview.probe(path, [x, 0., 0.]).unwrap();
            assert!(at(500.) > at(24.) && at(500.) > at(976.));
            assert!(span.values[0] < span.values[16]);
            colors[path]
        });
        assert_eq!(
            shelf_colors
                .into_iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            3
        );
        let before = body.preview.contours.clone();
        h.click_label("Hide loads, keep their weight");
        let body = &h.app.current().simulation.body;
        assert_eq!(body.colors().len(), 7);
        assert_eq!(body.preview.contours, before);
        assert_eq!(
            body.result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .body
                .loads
                .len(),
            40
        );
        let (shelf, _) = before.first_key_value().unwrap();
        let displacement = body.preview.probe(shelf, [500., 0., 0.]);
        h.click_label("Blue to red");
        h.click_label("Viridis");
        h.click_label("Automatic range");
        h.type_into_field("Minimum", "0.2");
        h.type_into_field("Maximum", "0.7");
        let body = &h.app.current().simulation.body;
        assert_eq!(body.study.displacement_scale.range_mm, Some([0.2, 0.7]));
        assert_eq!(
            body.study.displacement_scale.palette,
            multicad_core::simulation::DisplacementPalette::Viridis
        );
        assert_ne!(before, body.preview.contours);
        assert_eq!(displacement, body.preview.probe(shelf, [500., 0., 0.]));
        h.type_into_field("Minimum", "0.9");
        let body = &h.app.current().simulation.body;
        assert!(!body.scale_editor.valid());
        assert_eq!(body.study.displacement_scale.range_mm, Some([0.2, 0.7]));
        h.click_label("Automatic range");
        let body = &h.app.current().simulation.body;
        assert!(body.scale_editor.valid());
        assert_eq!(body.study.displacement_scale.range_mm, None);
        h.click_label("Balance");
        assert_eq!(h.app.current().simulation.body.colors().len(), 40);
        let body = &h.app.current().simulation.body;
        assert!(body.view == super::View::Balance);
        let balance = body.preview.balance.as_ref().unwrap().as_ref().unwrap();
        assert!(balance.footprint.is_some());
        assert!((balance.center_mm[1] - 160.).abs() < 1e-6);
        assert!(balance.center_mm[2] > 300. && balance.center_mm[2] < 550.);
    }

    #[test]
    fn library_screw_checks_reuse_placed_hardware_and_clear_unconfirmed_results() {
        use multicad_core::project_file;
        let loaded = project_file::read(
            &mut &include_bytes!("../../../../../examples/wall-plug.tcd")[..],
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        let mut h = Harness::with_size(loaded.project.document, egui::vec2(1440., 1100.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.until("saved anchor", |app| {
            app.current().simulation.body.result.is_some()
        });
        let shown = h.texts();
        for label in [
            "fischer DuoPower 8 × 40 · 1100 N",
            "Of recommended plug load · 51.4%",
            "Fixture thickness · 14.00 mm",
        ] {
            assert!(shown.iter().any(|s| s == label), "{shown:?}");
        }
        let confirm = "Confirm product, substrate and installation";
        h.click_label(confirm);
        assert!(h.app.current().simulation.body.connection.invalid);
        assert!(
            h.app
                .current()
                .simulation
                .body
                .hardware_colors()
                .values()
                .all(|c| *c == super::connections::color(None))
        );
        h.click_label(confirm);
        h.click_label("Adjust forces");
        h.type_into_field("Force Z", "-800");
        h.click_label("Connections");
        assert!(
            h.texts()
                .iter()
                .any(|s| s == "Plug recommendation exceeded · 102.9%")
        );
        h.click_label("Concrete ≥ C20/25");
        h.click_label("Solid brick ≥ Mz 12");
        let labels = h.texts();
        assert!(
            labels
                .iter()
                .any(|s| s == "fischer DuoPower 8 × 40 · 620 N"),
            "{labels:?}"
        );
        assert!(h.app.current().simulation.body.connection.invalid);
        assert!(!labels.iter().any(|s| s.contains("102.9%")));
    }

    #[test]
    fn canopy_screw_badges_select_the_correct_saved_interface() {
        use multicad_core::project_file;
        let house = project_file::read(
            &mut &include_bytes!("../../../../../examples/house.tcd")[..],
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        let mut h = Harness::with_size(house.project.document, egui::vec2(1440., 1100.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.until("canopy connections", |app| {
            app.current().simulation.body.result.is_some()
        });
        for i in [3, 0, 1, 2] {
            h.click_label(&format!("#{}", i + 1));
            let body = &h.app.current().simulation.body;
            let check = &body.study.connections[i];
            assert_eq!(body.connection.link.as_ref(), Some(&check.link));
            assert_eq!(body.single(), check.markers.first());
        }
        h.click_label("Adjust forces");
        assert!(!h.texts().iter().any(|label| label == "#4"));
    }

    #[test]
    fn hardware_colors_distinguish_unknown_limit_and_overload() {
        use super::connections::color;
        assert_ne!(color(None), color(Some(0.)));
        assert_ne!(color(Some(0.)), color(Some(0.8)));
        assert_ne!(color(Some(0.8)), color(Some(1.)));
        assert_ne!(color(Some(1.)), color(Some(1.001)));
        assert_eq!(color(Some(1.001)), [255, 54, 65, 255]);
    }

    #[test]
    fn screw_and_weld_checks_follow_load_changes_and_disconnects() {
        use multicad_core::project_file;
        for (mut bytes, input, rating, shear) in [
            (
                &include_bytes!("../../../../../examples/screw-shear.tcd")[..],
                "-2400",
                "Shear limit per screw",
                "600.000 N",
            ),
            (
                &include_bytes!("../../../../../examples/weld-load.tcd")[..],
                "-9600",
                "Weld shear limit",
                "16.000 MPa",
            ),
        ] {
            let loaded = project_file::read(
                &mut bytes,
                Default::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap();
            let mut h = Harness::with_size(loaded.project.document, egui::vec2(1440., 1000.));
            // Exercise the fields only once the geometry panel is fully open.
            h.ctx.all_styles_mut(|style| style.animation_time = 0.);
            h.click_label("Simulation");
            h.click_label("Forces");
            h.until("connection loads", |app| {
                app.current().simulation.body.result.is_some()
            });
            assert!(h.app.current().simulation.body.view == super::View::Connections);
            let check_color = |body: &super::Workspace, ratio| {
                let markers = &body.study.connections[0].markers;
                assert_eq!(markers.len(), if input == "-2400" { 2 } else { 1 });
                let colors = body.colors();
                for marker in markers {
                    assert_eq!(colors[marker], super::connections::color(ratio));
                }
                assert!(
                    body.study.connections[0]
                        .link
                        .iter()
                        .all(|p| colors[p] != super::connections::color(ratio))
                );
            };
            let screws = input == "-2400";
            check_color(
                &h.app.current().simulation.body,
                Some(if screws { 1.4 } else { 0.8 }),
            );
            let labels = h.texts();
            assert!(labels.iter().any(|label| label == shear), "{labels:?}");
            assert!(labels.iter().any(|label| label
                == if screws {
                    "Combined limit exceeded · 140.0%"
                } else {
                    "Of entered shear limit · 80.0%"
                }));
            if screws {
                for label in ["400.000 N", "1.200 N·m", "80.0%", "40.0%", "20.0%"] {
                    assert!(labels.iter().any(|s| s == label), "{labels:?}");
                }
                h.click_label("Combined loads");
                check_color(&h.app.current().simulation.body, Some(0.8));
                h.click_label("Combined loads");
                h.type_into_field("Pullout", "0");
                check_color(&h.app.current().simulation.body, None);
                h.type_into_field("Pullout", "1000");
                check_color(&h.app.current().simulation.body, Some(1.4));
                h.click_label("Geometry and limits per screw");
                h.click_label("Adjust forces");
                h.type_into_field("Force Z", "-600");
                h.click_label("Connections");
                assert!(
                    h.texts()
                        .iter()
                        .any(|s| s == "Within entered limits · 70.0%")
                );
                check_color(&h.app.current().simulation.body, Some(0.7));
            }
            h.click_label("Adjust forces");
            h.type_into_field("Force Z", input);
            check_color(&h.app.current().simulation.body, Some(1.6));
            h.click_label("Connections");
            check_color(&h.app.current().simulation.body, Some(1.6));
            assert!(h.texts().iter().any(|label| label
                == if screws {
                    "Combined limit exceeded · 280.0%"
                } else {
                    "Shear limit exceeded · 160.0%"
                }));
            h.type_into_field(rating, "0");
            assert!(h.app.current().simulation.body.connection.invalid);
            check_color(&h.app.current().simulation.body, None);
            assert!(
                !h.texts()
                    .iter()
                    .any(|label| label.contains("limit exceeded"))
            );
            h.type_into_field(rating, "100");
            let body = &mut h.app.current_mut().simulation.body;
            assert!(!body.connection.invalid);
            let link = body.study.connections[0].link.clone();
            let index = body
                .study
                .rigid_links
                .iter()
                .position(|p| p == &link)
                .unwrap();
            body.disconnect(index);
            assert!(body.hardware_colors().is_empty());
            assert!(body.study.connections.is_empty());
            assert!(body.connection.link.is_none());
        }
    }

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
        let gravity = &body.result.as_ref().unwrap().as_ref().unwrap().body;
        assert!((gravity.total_mass_kg.unwrap() - 1.5).abs() < 1e-8);
        h.click_label("Floor");
        h.click_label("Connect rigidly");
        assert!(h.app.current().simulation.active("force-link"));
        h.click_label("Cancel link");
        assert!(!h.app.current().simulation.active("force-link"));
        h.click_label("Connect rigidly");
        h.click_label("Side");
        h.click_label("Disconnect");
        assert!(h.app.current().simulation.body.study.rigid_links.is_empty());
        h.click_label("Connect rigidly");
        assert_eq!(h.app.current().simulation.body.study.rigid_links.len(), 1);
        h.click_label("Load table");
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

        let body = &h.app.current().simulation.body;
        let result = &body.result.as_ref().unwrap().as_ref().unwrap().body;
        assert_eq!(body.study.fixed.first().unwrap().root, floor);
        assert!((result.support_force_n.unwrap()[0] - 2.).abs() < 1e-8);
        assert!((result.total_force_n.unwrap()[0] + 6.).abs() < 1e-8);
        assert_eq!(result.total_force_n.unwrap()[2], 0.);
        h.type_into_field("Acceleration X", "-");
        assert!(h.app.current().simulation.body.result.is_none());
        h.click_label("Earth gravity");
        h.click_label("Clear fixed parts");
        h.frame(vec![]);
        let body = &h.app.current().simulation.body;
        assert!(
            body.result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .body
                .support_force_n
                .is_none()
        );
        assert_eq!(h.revision(), 0);

        h.click_label("Adjust forces");
        h.click_label("Floor");
        h.click_label("Fix part");
        assert!(h.app.current().simulation.active("force-fix"));
        h.click_label("Unfix part");
        assert!(!h.app.current().simulation.active("force-fix"));
        h.click_label("Fix part");
        h.click_label("Side");
        h.click_label("Mark adjustable");
        h.click_label("Density");
        h.type_into_field("Density", "750");
        let body = &h.app.current().simulation.body;
        assert_eq!(
            body.study.inputs.values().next().unwrap().density_kg_m3,
            Some(750.)
        );
        h.click_label("Mass");
        h.type_into_field("Mass", "12.5");
        h.type_into_field("Force Z", "-150");
        h.click_label("Balance");
        h.click_label("+X");
        let body = &h.app.current().simulation.body;
        assert_eq!(
            body.study.support_edge,
            Some(multicad_core::simulation::SupportEdge::MaxX)
        );
        let balance = body.preview.balance.as_ref().unwrap().as_ref().unwrap();
        assert!(balance.footprint.is_some());
        // The extra vertical force contributes to the moment, not the center.
        assert!((balance.center_mm[2] - (10. + 12.5 * 145.) / 13.5).abs() < 1e-5);
        let output = h.render(vec![]);
        for caption in ["Center of mass", "Tipping moment · +X"] {
            assert!(
                output.shapes.iter().any(
                    |s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == caption)
                )
            );
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Circle(c)
            if c.radius == 8. && c.stroke.color == egui::Color32::from_rgb(255,229,76)))
        );
        output.drop_without_applying_deltas();
        h.click_label("Deformation");
        let body = &h.app.current().simulation.body;
        let side = body.single().unwrap();
        let adjusted = body.study.inputs[side];
        assert_eq!(adjusted.mass_kg, Some(12.5));
        assert_eq!(adjusted.density_kg_m3, None);
        assert_eq!(adjusted.force_n, [0., 0., -150.]);
        let colors = body.colors();
        assert_eq!(colors[side], [242, 83, 60, 255]);
        assert_eq!(
            colors[body.study.fixed.first().unwrap()],
            [47, 116, 232, 255]
        );
        let saved = body.study.clone();
        h.click_label("Save study");
        h.until("saved study rebuilt", |app| {
            app.current().simulation.body.result.is_some()
        });
        assert_eq!(h.revision(), 1);
        assert_eq!(
            h.app
                .current()
                .session
                .document()
                .entities()
                .find_map(multicad_core::simulation::force_study),
            Some(saved)
        );
    }

    #[test]
    fn forces_share_model_tree_visibility_without_removing_mass() {
        let (session, [floor, _]) = wood_joint_panels(
            20.,
            [
                ("Floor", PanelPlane::Xy, [0.; 3], 500., 200.),
                ("Side", PanelPlane::Yz, [0., 0., 20.], 200., 250.),
            ],
        );
        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1440., 1000.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.until("current model tree", |app| {
            app.current().simulation.body.result.is_some()
        });
        h.click_label("Show sources");
        let out = h.render(vec![]);
        let row = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, n)| (n.label() == Some("Floor")).then(|| n.bounds()).flatten());
        out.drop_without_applying_deltas();
        let row = row.expect("Floor in regular tree");
        h.click_at(egui::pos2(
            row.x1 as f32 + 12.,
            ((row.y0 + row.y1) * 0.5) as f32,
        ));
        assert!(
            h.app
                .current()
                .session
                .document()
                .hierarchy()
                .hidden
                .contains(&floor)
        );
        h.until("hidden geometry rebuilt", |app| {
            app.current().simulation.body.colors().len() == 1
        });
        let body = &h.app.current().simulation.body;
        assert_eq!(
            body.result
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .body
                .loads
                .len(),
            2
        );
        h.click_label("Model");
        assert!(h.app.current_mut().sketch.model_tree_mut().show_sources());
    }
}

//! Native assembly loads and optional panel and floor studies.
mod body;
use crate::{controls, localization::text, numeric_field::NumericField, theme};
use eframe::egui::{self, Align2, Color32, Rect, Stroke, Vec2};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{EntityData, EntityId},
    model,
    parameters::Unit,
    simulation::{
        self, Direction, FastenerCapacity, FloorForce, FloorResult, GRAVITY_M_S2,
        MaterialProperties, PanelResult, PanelStudy,
    },
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Analysis {
    #[default]
    Body,
    Panel,
    Stability,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Marker {
    #[default]
    Load,
    Left,
    Right,
}

struct SavedStudy {
    id: EntityId,
    revision: u64,
    // Keep the identity across an undone creation for Redo, but only a
    // study present in the current document can be an update target.
    original: Option<PanelStudy>,
}

#[derive(Default)]
pub(super) struct Workspace {
    analysis: Analysis,
    body: body::Workspace,
    marker: Marker,
    capacity_view: bool,
    panel: Option<PanelStudy>,
    saved: Option<SavedStudy>,
    notice: Option<(String, bool)>,
    floor: FloorStudy,
}

impl Workspace {
    fn save_target(&self) -> Option<EntityId> {
        self.saved
            .as_ref()
            .and_then(|saved| saved.original.as_ref().map(|_| saved.id))
    }

    pub(super) fn sync_study(&mut self, session: &Session) {
        let Some(saved) = &mut self.saved else { return };
        if saved.revision == session.revision() {
            return;
        }
        saved.revision = session.revision();
        let restored = session
            .document()
            .get(saved.id)
            .and_then(simulation::panel_study);
        if restored == saved.original {
            return;
        }
        if restored.is_none() {
            saved.original = None;
        } else if self.panel == saved.original || self.panel == restored {
            self.panel.clone_from(&restored);
            saved.original = restored;
            self.notice = None;
            return;
        } else {
            // The project and the draft both changed. Saving the draft
            // must not silently overwrite the restored project values.
            self.saved = None;
        }
        self.notice = Some((
            text("The saved study changed. Your inputs are now a new study.").into(),
            false,
        ));
    }

    pub(super) fn show(
        &mut self,
        ui: &mut egui::Ui,
        session: &mut Session,
        scene: &crate::viewport::SceneFeed,
        tree: &mut crate::model_tree::ModelTree,
        can_edit: bool,
    ) {
        if self.analysis == Analysis::Body {
            self.body.prepare(ui, session, scene, tree, can_edit);
        }
        egui::Panel::right("force-study-inspector")
            .default_size(320.)
            .size_range(255. ..=420.)
            .show(ui, |ui| {
                theme::sidebar_buttons(ui);
                controls::inspector_layout(ui);
                controls::sidebar_heading(ui, text("Force study"), |_| {});
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    let previous = self.analysis;
                    let title = |analysis| text(match analysis {
                        Analysis::Body => "Body loads",
                        Analysis::Panel => "Panel bending",
                        Analysis::Stability => "Tipping",
                    });
                    controls::inspector_combo(ui, "force-analysis")
                        .selected_text(title(self.analysis))
                        .show_ui(ui, |ui| {
                            for choice in [Analysis::Body, Analysis::Panel, Analysis::Stability] {
                                ui.selectable_value(&mut self.analysis, choice, title(choice));
                            }
                        });
                    if self.analysis != previous {
                        self.notice = None;
                    }
                    if self.analysis == Analysis::Stability && let Some(example) = cabinet_example(session) {
                        if controls::inspector_action(ui, text("Open cabinet tipping example"), can_edit)
                            .on_disabled_hover_text(text("Finish the current project edits first.")).clicked()
                        {
                            self.floor = example.floor();
                            let applied = model::prepare_apply_pose(
                                session, session.revision(), Actor::local(Channel::Ui), example.pose,
                            )
                            .map_err(|error| error.to_string())
                            .and_then(|prepared| session.commit(prepared.prepared).map_err(|error| error.to_string()));
                            self.notice = Some(match applied {
                                Ok(_) => (text("Doors and drawers open. The drawer load is part of the study.").into(), false),
                                Err(error) => (error, true),
                            });
                        }
                        ui.separator();
                    }
                    match self.analysis {
                        Analysis::Body => self.body.controls(ui, session, scene, can_edit),
                        Analysis::Panel => self.panel_controls(ui, session, can_edit),
                        Analysis::Stability => self.floor.controls(ui),
                    }
                    if let Some((notice, error)) = &self.notice {
                        ui.label(egui::RichText::new(notice).color(if *error {
                            ui.visuals().error_fg_color
                        } else {
                            ui.visuals().text_color()
                        }));
                    }
                });
            });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.analysis == Analysis::Body {
                self.body.view(ui, session, scene);
                return;
            }
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.);
                    if self.analysis == Analysis::Panel {
                        self.panel_view(ui, session);
                    } else if !self.floor.cabinet_example {
                        self.floor.view(ui);
                    } else if ui.available_width() >= 710. {
                        ui.columns(2, |columns| {
                            self.floor.view(&mut columns[0]);
                            cabinet_preview(&mut columns[1], session, scene);
                        });
                    } else {
                        self.floor.view(ui);
                        cabinet_preview(ui, session, scene);
                    }
                });
        });
    }

    fn panel_controls(&mut self, ui: &mut egui::Ui, session: &mut Session, can_edit: bool) {
        self.sync_study(session);
        controls::form_section(ui, "Panel", None);
        let doc = session.document();
        let mut selected = self.panel.as_ref().map(|study| study.part);
        controls::inspector_combo(ui, "force-panel")
            .selected_text(
                selected
                    .and_then(|id| doc.get(id))
                    .map_or(text("Choose a horizontal panel"), |entity| &entity.name),
            )
            .show_ui(ui, |ui| {
                for entity in doc.entities().filter(|entity| {
                    matches!(entity.data, EntityData::Part { .. })
                        && simulation::resolve_study_panel(session, entity.id).is_ok()
                }) {
                    ui.selectable_value(&mut selected, Some(entity.id), &entity.name);
                }
            });
        if selected != self.panel.as_ref().map(|study| study.part) {
            self.panel = selected.map(|part| new_panel_study(session, part));
            self.saved = None;
            self.notice = None;
        }
        let mut saved = self.save_target();
        controls::inspector_combo(ui, "force-saved-studies")
            .selected_text(
                saved
                    .and_then(|id| doc.get(id))
                    .map_or(text("Saved studies"), |entity| &entity.name),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut saved, None, text("New study"));
                for entity in doc
                    .entities()
                    .filter(|entity| simulation::panel_study(entity).is_some())
                {
                    ui.selectable_value(&mut saved, Some(entity.id), &entity.name);
                }
            });
        if saved != self.save_target() {
            self.notice = None;
            self.panel = saved
                .and_then(|id| doc.get(id))
                .and_then(simulation::panel_study)
                .or_else(|| selected.map(|part| new_panel_study(session, part)));
            self.saved = saved.map(|id| SavedStudy {
                id,
                revision: session.revision(),
                original: self.panel.clone(),
            });
        }
        let Some(study) = &mut self.panel else { return };
        controls::form_section(ui, "Supports and load", None);
        ui.label(text(
            "Choose what to place, then click along the panel diagram.",
        ));
        ui.horizontal_wrapped(|ui| {
            for (marker, label) in [
                (Marker::Left, "Support A"),
                (Marker::Right, "Support B"),
                (Marker::Load, "Force"),
            ] {
                ui.selectable_value(&mut self.marker, marker, text(label));
            }
        });
        for (index, label) in ["Support A position", "Support B position"]
            .into_iter()
            .enumerate()
        {
            percentage(ui, label, &mut study.supports[index]);
        }
        percentage(ui, "Force position", &mut study.load_position);
        ui.horizontal_wrapped(|ui| {
            ui.radio_value(&mut study.direction, Direction::Down, text("Downward"));
            ui.radio_value(&mut study.direction, Direction::Side, text("Sideways"));
        });
        field(ui, "Point load", "N", &mut study.load_n, 1_000_000.);

        controls::form_section(ui, "Material properties", None);
        let project_material = simulation::project_material(session, study.part)
            .map(|(material, properties)| (material.name.clone(), properties));
        if let Some((name, properties)) = &project_material {
            ui.label(name);
            if study.material != *properties
                && ui.button(text("Use project material properties")).clicked()
            {
                study.material = *properties;
            }
        }
        let MaterialProperties {
            density_kg_m3,
            elastic_modulus_mpa,
            bending_strength_mpa,
            shear_strength_mpa,
        } = &mut study.material;
        field(ui, "Density", "kg/m³", density_kg_m3, 100_000.);
        field(
            ui,
            "Elastic modulus",
            "MPa",
            elastic_modulus_mpa,
            1_000_000.,
        );
        field(
            ui,
            "Bending strength",
            "MPa",
            bending_strength_mpa,
            100_000.,
        );
        field(ui, "Shear strength", "MPa", shear_strength_mpa, 100_000.);
        if cabinet_example(session).is_some()
            && ui
                .button(text("Use illustrative plywood properties"))
                .clicked()
        {
            study.material = MaterialProperties {
                density_kg_m3: 650.,
                elastic_modulus_mpa: 7_000.,
                bending_strength_mpa: 30.,
                shear_strength_mpa: 2.,
            };
        }
        if let Some((name, properties)) = project_material
            && study.material != properties
            && ui
                .add_enabled(
                    can_edit && study.material.is_complete(),
                    egui::Button::new(text("Save properties to project material")),
                )
                .on_hover_text(format!("{} {name}", text("Update shared material")))
                .clicked()
        {
            self.notice = Some(
                match simulation::save_project_material(session, study.part, study.material) {
                    Ok(()) => (text("Shared material properties saved.").into(), false),
                    Err(error) => (error, true),
                },
            );
        }

        controls::form_section(ui, "Support connections", None);
        for (label, capacity) in ["Support A fasteners", "Support B fasteners"]
            .into_iter()
            .zip(&mut study.connections)
        {
            let mut active = capacity.is_some();
            if ui.checkbox(&mut active, text(label)).changed() {
                *capacity = active.then_some(FastenerCapacity {
                    count: 1,
                    capacity_each_n: 0.,
                });
            }
            if let Some(capacity) = capacity {
                ui.push_id(label, |ui| {
                    NumericField::new(text("Fastener count"), "").value(
                        ui,
                        &mut capacity.count,
                        1..=1000,
                    );
                    field(
                        ui,
                        "Capacity per fastener",
                        "N",
                        &mut capacity.capacity_each_n,
                        1_000_000.,
                    );
                });
            }
        }
        let can_save = can_edit
            && simulation::resolve_study_panel(session, study.part)
                .and_then(|(panel, _)| study.solve(panel))
                .is_ok();
        ui.add_space(6.);
        let save = egui::Button::new(text("Save force study"))
            .min_size(egui::vec2(controls::inspector_width(ui), 30.))
            .fill(ui.visuals().selection.bg_fill);
        if ui.add_enabled(can_save, save).clicked() {
            self.notice = Some(match simulation::save_panel_study(session, study, saved) {
                Ok(id) => {
                    self.saved = Some(SavedStudy {
                        id,
                        revision: session.revision(),
                        original: Some(study.clone()),
                    });
                    (text("Force study saved in the project.").into(), false)
                }
                Err(error) => (error, true),
            });
        }
    }

    fn panel_view(&mut self, ui: &mut egui::Ui, session: &Session) {
        ui.heading(text("Panel bending"));
        ui.label(text(
            "Prototype · rectangular beam estimate with two simple supports",
        ));
        let Some(study) = &mut self.panel else {
            ui.add_space(12.);
            ui.label(text(
                "Choose a horizontal panel in the Inspector to place supports and a load.",
            ));
            return;
        };
        let panel = match simulation::resolve_study_panel(session, study.part) {
            Ok((panel, _)) => panel,
            Err(error) => {
                ui.colored_label(ui.visuals().warn_fg_color, error);
                return;
            }
        };
        let name = &session
            .document()
            .get(study.part)
            .expect("resolved panel")
            .name;
        ui.label(format!(
            "{name} · {:.0} × {:.0} × {:.1} mm",
            panel.length_mm, panel.width_mm, panel.thickness_mm
        ));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.capacity_view, false, text("Deflection"));
            ui.selectable_value(&mut self.capacity_view, true, text("Material demand"));
        });
        let result = study.solve(panel);
        draw_panel(
            ui,
            study,
            self.marker,
            self.capacity_view,
            result.as_ref().ok(),
        );
        match result {
            Ok(result) => panel_results(ui, study, &result),
            Err(error) => {
                ui.colored_label(ui.visuals().warn_fg_color, error);
            }
        }
        ui.small(text("Results assume a solid rectangular section. Local joints, holes and progressive failure are outside this model."));
        if study.direction == Direction::Side {
            ui.small(text(
                "The side-load plot shows lateral response. Panel weight acts downward.",
            ));
        }
    }
}

fn new_panel_study(session: &Session, part: EntityId) -> PanelStudy {
    let mut study = PanelStudy::new(part, None);
    if let Some((_, properties)) = simulation::project_material(session, part) {
        study.material = properties;
    }
    study
}

fn cabinet_preview(ui: &mut egui::Ui, session: &Session, feed: &crate::viewport::SceneFeed) {
    ui.heading(text("Current cabinet pose"));
    let scene = feed
        .visible()
        .filter(|_| feed.is_current(session.document().id(), session.revision()));
    let Some((scene, [min, max])) =
        scene.and_then(|scene| scene.world_bounds().map(|bounds| (scene, bounds)))
    else {
        ui.label(text("Waiting for the current model geometry…"));
        return;
    };
    let (area, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 310.), egui::Sense::hover());
    let points: [[f32; 3]; 8] = std::array::from_fn(|corner| {
        std::array::from_fn(|axis| {
            if corner & (1 << axis) == 0 {
                min[axis] as f32
            } else {
                max[axis] as f32
            }
        })
    });
    let mut camera = crate::camera::Camera::model_home();
    camera.fit(&points, area.shrink(16.));
    crate::viewport::paint_scene(
        &ui.painter_at(area),
        area,
        scene.clone(),
        camera,
        None,
        crate::navigation::DisplayStyle::VisibleEdges,
    );
}

fn field(ui: &mut egui::Ui, label: &str, unit: &str, value: &mut f64, maximum: f64) {
    NumericField::new(text(label), unit).value(ui, value, 0. ..=maximum);
}

fn percentage(ui: &mut egui::Ui, label: &str, fraction: &mut f64) {
    let mut percent = *fraction * 100.;
    let before = percent;
    field(ui, label, "%", &mut percent, 100.);
    // A display-only round trip must not make an untouched draft dirty.
    if percent != before {
        *fraction = percent / 100.;
    }
}

fn panel_results(ui: &mut egui::Ui, study: &PanelStudy, result: &PanelResult) {
    ui.label(format!(
        "{} {:.3} mm · {} {:.2} kg",
        text("Sampled peak deflection"),
        result.max_deflection_mm,
        text("Panel mass"),
        result.mass_kg
    ));
    ui.label(format!(
        "{} {:.2} MPa · {} {:.2} MPa",
        text("Bending"),
        result.max_bending_mpa,
        text("Shear"),
        result.max_shear_mpa
    ));
    ui.label(format!(
        "{} A {:.1} N · B {:.1} N",
        text("Support reactions"),
        result.reactions_n[0],
        result.reactions_n[1]
    ));
    let utilization = (result.max_bending_mpa / study.material.bending_strength_mpa)
        .max(result.max_shear_mpa / study.material.shear_strength_mpa);
    if utilization >= 1. {
        ui.colored_label(
            ui.visuals().error_fg_color,
            text("Estimated material demand reaches or exceeds the entered strength."),
        );
    }
    for (label, demand) in ["A", "B"].into_iter().zip(result.connections) {
        if let Some(demand) = demand {
            let value = format!(
                "{} {label} · {:.0}%",
                text("Fastener capacity used"),
                demand * 100.
            );
            if demand >= 1. {
                ui.colored_label(ui.visuals().error_fg_color, value);
            } else {
                ui.label(value);
            }
        }
    }
    if result.connections.iter().any(Option::is_none) {
        ui.small(text(
            "Enter both support capacities to check both connections.",
        ));
    }
}

fn heat(value: f64) -> Color32 {
    const COLORS: [[u8; 3]; 4] = [
        [49, 103, 207],
        [42, 189, 180],
        [244, 208, 75],
        [222, 68, 53],
    ];
    let value = value.clamp(0., 1.) * 3.;
    let index = (value as usize).min(COLORS.len() - 2);
    let fraction = value - index as f64;
    let [red, green, blue] = std::array::from_fn(|channel| {
        let a = COLORS[index][channel] as f64;
        let b = COLORS[index + 1][channel] as f64;
        (a + (b - a) * fraction).round() as u8
    });
    Color32::from_rgb(red, green, blue)
}

fn draw_panel(
    ui: &mut egui::Ui,
    study: &mut PanelStudy,
    marker: Marker,
    capacity: bool,
    result: Option<&PanelResult>,
) {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 220.), egui::Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect.shrink(2.), 5., theme::SURFACE);
    if rect.width() < 76. {
        return;
    }
    let x_range = rect.shrink2(egui::vec2(33., 0.)).x_range();
    let x = |fraction: f64| egui::lerp(x_range, fraction as f32);
    let mid_y = rect.top() + 85.;
    let ink = ui.visuals().text_color();
    painter.hline(x_range, mid_y, Stroke::new(1., theme::BORDER));
    let max_value = result.map_or(0., |r| if capacity { 1. } else { r.max_deflection_mm });
    if let Some(result) = result {
        let point = |sample: simulation::PanelSample| {
            let dy = sample.deflection_mm / result.max_deflection_mm.max(1e-12);
            egui::pos2(x(sample.position), mid_y + 34. * dy as f32)
        };
        let severity = |sample: simulation::PanelSample| {
            if capacity {
                (sample.bending_mpa / study.material.bending_strength_mpa)
                    .max(sample.shear_mpa / study.material.shear_strength_mpa)
            } else {
                sample.deflection_mm.abs() / result.max_deflection_mm.max(1e-12)
            }
        };
        for pair in result.samples.windows(2) {
            painter.line_segment(
                [point(pair[0]), point(pair[1])],
                Stroke::new(10., heat((severity(pair[0]) + severity(pair[1])) / 2.)),
            );
        }
    } else {
        painter.hline(x_range, mid_y, Stroke::new(9., theme::BORDER));
    }
    for (index, label) in ["A", "B"].into_iter().enumerate() {
        let support = x(study.supports[index]);
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(support, mid_y + 6.),
                egui::pos2(support - 9., mid_y + 22.),
                egui::pos2(support + 9., mid_y + 22.),
            ],
            Color32::from_rgb(125, 172, 218),
            Stroke::NONE,
        ));
        painter.text(
            egui::pos2(support, mid_y + 26.),
            Align2::CENTER_TOP,
            label,
            egui::FontId::proportional(12.),
            ink,
        );
    }
    let force = x(study.load_position);
    painter.arrow(
        egui::pos2(force, mid_y - 40.),
        egui::vec2(0., 32.),
        Stroke::new(2., Color32::LIGHT_YELLOW),
    );
    painter.text(
        egui::pos2(force, mid_y - 45.),
        Align2::CENTER_BOTTOM,
        format!("{:.0} N", study.load_n),
        egui::FontId::proportional(13.),
        ink,
    );
    painter.text(
        egui::pos2(x_range.min, rect.top() + 10.),
        Align2::LEFT_TOP,
        if study.direction == Direction::Down {
            text("Side view")
        } else {
            text("Plan view")
        },
        egui::FontId::proportional(12.),
        ink,
    );
    if result.is_some() {
        let legend = Rect::from_min_size(
            egui::pos2(x_range.min, rect.bottom() - 35.),
            Vec2::new(x_range.span().min(220.), 7.),
        );
        for index in 0..40 {
            let a = index as f32 / 40.;
            let b = (index + 1) as f32 / 40.;
            painter.rect_filled(
                Rect::from_min_max(
                    egui::pos2(egui::lerp(legend.x_range(), a), legend.top()),
                    egui::pos2(egui::lerp(legend.x_range(), b), legend.bottom()),
                ),
                0.,
                heat(a as f64),
            );
        }
        let unit = if capacity { "%" } else { "mm" };
        let high = if capacity {
            max_value * 100.
        } else {
            max_value
        };
        for (align, x, label) in [
            (Align2::LEFT_TOP, legend.left(), format!("0 {unit}")),
            (
                Align2::RIGHT_TOP,
                legend.right(),
                format!("{high:.2} {unit}"),
            ),
        ] {
            painter.text(
                egui::pos2(x, legend.bottom() + 4.),
                align,
                label,
                egui::FontId::proportional(12.),
                ink,
            );
        }
    }
    if response.clicked()
        && let Some(point) = response.interact_pointer_pos()
        && (rect.top() + 32. ..rect.top() + 145.).contains(&point.y)
    {
        let fraction = ((point.x - x_range.min) / x_range.span()).clamp(0., 1.) as f64;
        match marker {
            Marker::Load if study.supports[0] <= study.supports[1] => {
                study.load_position = fraction.clamp(study.supports[0], study.supports[1]);
            }
            Marker::Load => study.load_position = fraction,
            Marker::Left => {
                study.supports[0] = fraction
                    .min(study.supports[1] - 0.001)
                    .min(study.load_position)
                    .max(0.)
            }
            Marker::Right => {
                study.supports[1] = fraction
                    .max(study.supports[0] + 0.001)
                    .max(study.load_position)
                    .min(1.)
            }
        }
        ui.ctx().request_repaint();
    }
}

#[derive(Default)]
struct FloorStudy {
    half_width_mm: f64,
    half_depth_mm: f64,
    body_mass_kg: f64,
    body_forward_mm: f64,
    payload_kg: f64,
    payload_x_mm: f64,
    payload_forward_mm: f64,
    side_load_n: f64,
    side_load_height_mm: f64,
    anchored: bool,
    cabinet_example: bool,
}

impl FloorStudy {
    fn controls(&mut self, ui: &mut egui::Ui) {
        controls::form_section(ui, "Floor footprint", None);
        field(
            ui,
            "Half width from center",
            "mm",
            &mut self.half_width_mm,
            100_000.,
        );
        field(
            ui,
            "Half depth from center",
            "mm",
            &mut self.half_depth_mm,
            100_000.,
        );
        ui.checkbox(&mut self.anchored, text("Anchored to the floor or wall"));
        controls::form_section(ui, "Empty body", None);
        field(ui, "Body mass", "kg", &mut self.body_mass_kg, 100_000.);
        NumericField::new(text("Center of mass, forward from center"), "mm").value(
            ui,
            &mut self.body_forward_mm,
            -100_000. ..=100_000.,
        );
        controls::form_section(ui, "Applied loads", None);
        field(ui, "Payload mass", "kg", &mut self.payload_kg, 100_000.);
        NumericField::new(text("Payload side position"), "mm").value(
            ui,
            &mut self.payload_x_mm,
            -100_000. ..=100_000.,
        );
        NumericField::new(text("Payload forward position"), "mm").value(
            ui,
            &mut self.payload_forward_mm,
            -100_000. ..=100_000.,
        );
        NumericField::new(text("Side load"), "N").value(
            ui,
            &mut self.side_load_n,
            -1_000_000. ..=1_000_000.,
        );
        field(
            ui,
            "Side load height",
            "mm",
            &mut self.side_load_height_mm,
            100_000.,
        );
    }

    fn solve(&self) -> Result<FloorResult, String> {
        if self.body_mass_kg <= 0. {
            return Err("Enter the empty body mass and the floor footprint.".into());
        }
        simulation::floor_result(
            [2. * self.half_width_mm, 2. * self.half_depth_mm],
            &[
                FloorForce {
                    position_mm: [0., self.body_forward_mm, 0.],
                    force_n: [0., 0., -GRAVITY_M_S2 * self.body_mass_kg],
                },
                FloorForce {
                    position_mm: [self.payload_x_mm, self.payload_forward_mm, 0.],
                    force_n: [0., 0., -GRAVITY_M_S2 * self.payload_kg],
                },
                FloorForce {
                    position_mm: [0., 0., self.side_load_height_mm],
                    force_n: [self.side_load_n, 0., 0.],
                },
            ],
        )
    }

    fn view(&mut self, ui: &mut egui::Ui) {
        ui.heading(text("Tipping"));
        if self.cabinet_example {
            ui.label(text(
                "Cabinet example · doors and drawers open, empty cabinet with a heavy drawer load",
            ));
            ui.small(text("Footprint and drawer travel come from the example. Mass and center of mass are illustrative inputs."));
        } else {
            ui.label(text("Prototype · rigid-body estimate on a level floor"));
        }
        let result = match self.solve() {
            Ok(result) => result,
            Err(error) => {
                ui.colored_label(ui.visuals().warn_fg_color, error);
                return;
            }
        };
        let color = if result.edge_margin_mm <= 0. {
            ui.visuals().error_fg_color
        } else {
            Color32::from_rgb(92, 192, 154)
        };
        if result.edge_margin_mm <= 0. {
            let warning = if self.anchored {
                text("The load requires restraint. Anchor capacity has not been evaluated.")
            } else {
                text("Tipping warning · the resultant is on or beyond the floor support edge.")
            };
            ui.colored_label(color, warning);
        }
        ui.label(format!(
            "{} {:.1} mm",
            text("Signed distance to the nearest support edge"),
            result.edge_margin_mm
        ));
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 310.), egui::Sense::click());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect.shrink(2.), 5., theme::SURFACE);
        let [cx, cy] = result.resultant_mm;
        let x_limit = self
            .half_width_mm
            .max(cx.abs())
            .max(self.payload_x_mm.abs());
        let y_limit = self
            .half_depth_mm
            .max(cy.abs())
            .max(self.payload_forward_mm.abs());
        let pixels = ((rect.width() as f64 - 78.) / (2. * x_limit))
            .min((rect.height() as f64 - 74.) / (2. * y_limit))
            .max(0.);
        if pixels <= 0. {
            return;
        }
        let pos =
            |x: f64, y: f64| rect.center() + egui::vec2((x * pixels) as f32, (y * pixels) as f32);
        let footprint = Rect::from_two_pos(
            pos(-self.half_width_mm, -self.half_depth_mm),
            pos(self.half_width_mm, self.half_depth_mm),
        );
        painter.rect(
            footprint,
            3.,
            Color32::from_rgb(36, 67, 87),
            Stroke::new(1., Color32::from_rgb(120, 173, 211)),
            egui::StrokeKind::Inside,
        );
        painter.text(
            footprint.min + egui::vec2(6., 6.),
            Align2::LEFT_TOP,
            text("Floor support"),
            egui::FontId::proportional(13.),
            ui.visuals().text_color(),
        );
        painter.text(
            egui::pos2(footprint.center().x, footprint.bottom() + 3.),
            Align2::CENTER_TOP,
            text("Front"),
            egui::FontId::proportional(12.),
            ui.visuals().text_color(),
        );
        painter.circle_filled(pos(cx, cy), 7., color);
        painter.circle_stroke(
            pos(self.payload_x_mm, self.payload_forward_mm),
            7.,
            Stroke::new(2., Color32::LIGHT_YELLOW),
        );
        if response.clicked()
            && let Some(point) = response.interact_pointer_pos()
        {
            let delta = point - rect.center();
            self.payload_x_mm = delta.x as f64 / pixels;
            self.payload_forward_mm = delta.y as f64 / pixels;
            ui.ctx().request_repaint();
        }
        ui.small(text("Yellow ring: payload · colored dot: floor resultant. Click the plan to move the payload."));
        ui.small(text(
            "The estimate covers tipping. It does not evaluate sliding or anchor capacity.",
        ));
    }
}

#[derive(Clone, Copy)]
struct CabinetExample {
    pose: EntityId,
    width: f64,
    depth: f64,
    travel: f64,
}

impl CabinetExample {
    fn floor(self) -> FloorStudy {
        FloorStudy {
            half_width_mm: self.width / 2.,
            half_depth_mm: self.depth / 2.,
            body_mass_kg: 45.,
            body_forward_mm: self.depth * 0.10,
            payload_kg: 70.,
            payload_forward_mm: self.depth / 2. + self.travel * 0.65,
            cabinet_example: true,
            ..Default::default()
        }
    }
}

fn cabinet_example(session: &Session) -> Option<CabinetExample> {
    let document = session.document();
    let pose = document
        .entities()
        .find(|entity| {
            entity.name == "Doors and drawers open"
                && model::read_named_pose(document, entity.id).is_ok()
        })?
        .id;
    let parameter = |name| {
        let id = document
            .entities()
            .find(|entity| {
                entity.name == name && matches!(entity.data, EntityData::Parameter { .. })
            })?
            .id;
        let value = session.parameters().value(id, Unit::Millimeter).ok()?;
        (value.is_finite() && value > 0.).then_some(value)
    };
    Some(CabinetExample {
        pose,
        width: parameter("cabinet_width")?,
        depth: parameter("cabinet_depth")?,
        travel: parameter("drawer_travel")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::ui_harness::Harness;
    use crate::registry::Command;
    use multicad_core::project_file;

    #[test]
    fn simulation_tabs_open_the_force_and_motion_workspaces() {
        let document = multicad_core::document::Document::new("Simulation navigation").unwrap();
        let mut harness = Harness::new(document);
        harness.click_label("Simulation");
        assert!(harness.texts().iter().any(|label| label == "Joint motion"));
        harness.click_label("Forces");
        assert!(harness.app.force_workspace_active());
        let fix = Command::Extension("force-fix");
        let table = Command::Extension("force-table");
        assert!(!harness.app.enabled(fix));
        assert!(harness.app.enabled(table));
        assert!(harness.app.tool_active(Command::Extension("force-adjust")));
        assert!(harness.texts().iter().any(|label| label == "Force study"));
        harness.click_label("Body loads");
        harness.click_label("Tipping");
        assert!(!harness.app.enabled(table));
        assert!(
            harness
                .app
                .invoke(table, &[], Channel::CommandLine)
                .is_err()
        );
        assert!(
            harness
                .texts()
                .iter()
                .any(|label| label == "Floor footprint")
        );
        harness.click_label("Motion");
        assert!(!harness.app.force_workspace_active());
    }

    fn cabinet() -> Session {
        let mut bytes = &include_bytes!("../../../../examples/cabinet.tcd")[..];
        let loaded = project_file::read(
            &mut bytes,
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        Session::new(loaded.project.document).unwrap()
    }

    #[test]
    fn force_inspector_tracks_history_without_overwriting_unsaved_inputs() {
        let session = cabinet();
        let (part, section) = session
            .document()
            .entities()
            .find_map(|entity| {
                simulation::resolve_study_panel(&session, entity.id)
                    .ok()
                    .map(|(section, _)| (entity.id, section))
            })
            .unwrap();
        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1440., 1500.));
        h.click_label("Simulation");
        h.click_label("Forces");
        h.click_label("Body loads");
        h.click_label("Panel bending");
        h.app.current_mut().simulation.panel = Some(new_panel_study(&session, part));
        h.click_label("Use illustrative plywood properties");
        h.click_label("Save force study");
        let first = h.app.current().simulation.save_target().unwrap();
        let original = h.app.current().simulation.panel.clone().unwrap();
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert!(h.app.current().session.document().get(first).is_none());
        assert_eq!(h.app.current().simulation.save_target(), None);
        assert_eq!(h.app.current().simulation.panel.as_ref(), Some(&original));
        h.click_label("Save force study");
        let id = h.app.current().simulation.save_target().unwrap();
        assert_ne!(id, first);
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
        assert_eq!(h.app.current().simulation.save_target(), Some(id));

        h.type_into_field("Point load", "450");
        h.type_into_field("Support A position", "20");
        h.click_label("Save force study");
        let mut edited = original.clone();
        edited.load_n = 450.;
        edited.supports[0] = 0.2;
        for (command, expected) in [(Command::Undo, &original), (Command::Redo, &edited)] {
            h.app.invoke(command, &[], Channel::Ui).unwrap();
            let result = expected.solve(section).unwrap();
            let label = format!(
                "Sampled peak deflection {:.3} mm · Panel mass {:.2} kg",
                result.max_deflection_mm, result.mass_kg
            );
            assert!(h.texts().contains(&label));
            let project = h.app.current();
            assert_eq!(project.simulation.save_target(), Some(id));
            assert_eq!(project.simulation.panel.as_ref(), Some(expected));
            assert_eq!(
                simulation::panel_study(project.session.document().get(id).unwrap()).as_ref(),
                Some(expected)
            );
        }

        h.type_into_field("Point load", "600");
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert_eq!(h.app.current().simulation.save_target(), None);
        h.click_label("Save force study");
        let project = h.app.current();
        let draft_id = project.simulation.save_target().unwrap();
        assert_ne!(draft_id, id);
        assert_eq!(
            simulation::panel_study(project.session.document().get(id).unwrap()),
            Some(original)
        );
        edited.load_n = 600.;
        assert_eq!(
            simulation::panel_study(project.session.document().get(draft_id).unwrap()),
            Some(edited)
        );
    }

    #[test]
    fn shipped_cabinet_has_an_open_pose_and_the_loaded_preset_tips() {
        let mut session = cabinet();
        let example = cabinet_example(&session).expect("shipped cabinet preset");
        let pose = model::read_named_pose(session.document(), example.pose).unwrap();
        assert_eq!(pose.values.len(), 4);
        let prepared = model::prepare_apply_pose(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            example.pose,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        let mut tipping = example.floor();
        assert!(tipping.solve().unwrap().edge_margin_mm < 0.);
        tipping.payload_kg = 0.;
        assert!(tipping.solve().unwrap().edge_margin_mm > 0.);
    }

    #[test]
    fn force_study_resolves_a_shipped_panel_and_round_trips_as_one_project_edit() {
        let mut session = cabinet();
        let (part, section, density) = session
            .document()
            .entities()
            .find_map(|entity| {
                simulation::resolve_study_panel(&session, entity.id)
                    .ok()
                    .map(|(section, density)| (entity.id, section, density))
            })
            .expect("rectangular horizontal cabinet panel");
        let mut study = PanelStudy::new(part, density);
        study.material = MaterialProperties {
            density_kg_m3: 650.,
            elastic_modulus_mpa: 7_000.,
            bending_strength_mpa: 30.,
            shear_strength_mpa: 2.,
        };
        assert!(study.solve(section).unwrap().max_deflection_mm > 0.);
        simulation::save_project_material(&mut session, part, study.material).unwrap();
        assert_eq!(new_panel_study(&session, part).material, study.material);
        let before = session.revision();
        let saved = simulation::save_panel_study(&mut session, &study, None).unwrap();
        assert_eq!(session.revision(), before + 1);
        assert_eq!(
            simulation::panel_study(session.document().get(saved).unwrap()),
            Some(study)
        );
        let project = project_file::ProjectFile::new(session.document().clone()).unwrap();
        let mut bytes = Vec::new();
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        let round_trip = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        assert!(simulation::panel_study(round_trip.project.document.get(saved).unwrap()).is_some());
    }
}

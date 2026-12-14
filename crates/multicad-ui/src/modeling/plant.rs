//! Landscape controls use the same canonical source transactions as MCP.
use super::TerminationViewport;
use crate::{controls, egui};
use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityId, Placement},
    model::{self, ModelPrepared},
    plants::{self, PlantKind, PlantTreeDimensions, SizeBasis},
    symbols,
};
use multicad_precision::PortableMath as _;
#[derive(Clone, Debug)]
pub enum PlantCommand {
    Place(Box<plants::PlantPlaceRequest>),
    Edit(Box<plants::PlantEditRequest>),
}
impl PlantCommand {
    pub fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let prepared = match self {
            Self::Place(r) => plants::prepare_place(session, session.revision(), actor, r),
            Self::Edit(r) => plants::prepare_edit_request(session, session.revision(), actor, r),
        }
        .map_err(|e| e.to_string())?;
        Ok(ModelPrepared {
            prepared,
            outputs: vec![],
        })
    }
}
pub(super) struct PlantPanel {
    kind: PlantKind,
    seed: Option<plants::PlantPlaceRequest>,
    existing: Option<EntityId>,
    name: String,
    height: f64,
    spread: f64,
    tree_dimensions: Option<PlantTreeDimensions>,
    position: [f64; 3],
    ground: Option<model::GroundDefinition>,
    rotation_deg: f64,
    size_basis: SizeBasis,
    label: String,
    plan_visible: bool,
    placing: bool,
    placed: bool,
}
impl PlantPanel {
    pub(super) fn existing(document: &Document, record: EntityId) -> Result<Self, String> {
        let mut panel = Self::draft(PlantKind::Tree);
        panel.existing = Some(record);
        panel.load(document)?;
        Ok(panel)
    }
    pub(super) fn for_preset(document: &Document, kind: PlantKind) -> Result<Self, String> {
        let mut panel = Self::draft(kind);
        panel.ground = model::ground(document)
            .map_err(|e| e.to_string())?
            .map(|(_, ground)| ground);
        if let Some(ground) = &panel.ground {
            panel.position[2] = ground.elevation_mm;
        }
        let session = Session::new(document.clone()).map_err(|error| error.to_string())?;
        let definition = plants::generic_definition(kind).map_err(|error| error.to_string())?;
        panel.seed = Some(
            plants::PlantPlaceRequest::new(
                &session,
                definition,
                panel.name.clone(),
                panel.height,
                panel.spread,
                Placement::default(),
            )
            .map_err(|error| error.to_string())?,
        );
        Ok(panel)
    }
    fn draft(kind: PlantKind) -> Self {
        let (name, height, spread, tree_dimensions) = match kind {
            PlantKind::Tree => ("Tree", 6000., 4000., Some(PlantTreeDimensions::default())),
            PlantKind::Shrub => ("Shrub", 800., 1000., None),
        };
        Self {
            kind,
            seed: None,
            existing: None,
            name: name.into(),
            height,
            spread,
            tree_dimensions,
            position: [0.; 3],
            ground: None,
            rotation_deg: 0.,
            size_basis: SizeBasis::PlannedMature,
            label: String::new(),
            plan_visible: true,
            placing: true,
            placed: false,
        }
    }
    pub(super) fn label(&self) -> &'static str {
        if self.existing.is_some() {
            "Edit planting"
        } else {
            "Place plant"
        }
    }
    pub(super) fn begin_move(&mut self) {
        self.placing = true;
    }
    pub(super) fn awaiting_placement(&self) -> bool {
        self.placing || !self.placed
    }
    fn load(&mut self, document: &Document) -> Result<(), String> {
        let Some(record) = self.existing else {
            return Ok(());
        };
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?;
        let plant = plants::resolve(document, &parameters, record)
            .map_err(|e| e.to_string())?
            .ok_or("Choose a plant")?;
        let pose = model::resolve_instance_pose(document, plant.instance, &parameters)
            .map_err(|e| e.to_string())?;
        if pose.rotation[2][2] < 1. - 1e-8 {
            return Err("This plant is tilted; use Move / Copy to edit its pose".into());
        }
        self.position = pose.translation_mm;
        self.rotation_deg = pose.rotation[1][0]
            .portable_atan2(pose.rotation[0][0])
            .to_degrees();
        self.kind = plant.template.kind;
        self.height = plant.height_mm;
        self.spread = plant.spread_mm;
        self.tree_dimensions = plant.tree_dimensions;
        self.name = document
            .get(plant.instance)
            .expect("resolved plant")
            .name
            .clone();
        self.label = plant.label.unwrap_or_default();
        self.size_basis = plant.size_basis;
        self.plan_visible = plant.plan_visible;
        self.placing = false;
        self.placed = true;
        Ok(())
    }
    pub fn request(&self, document: &Document) -> Result<PlantCommand, String> {
        if self.awaiting_placement() {
            return Err(if self.existing.is_some() {
                "Click in the garden view to move the plant"
            } else {
                "Click in the garden view to place the plant"
            }
            .into());
        }
        if [self.height, self.spread]
            .iter()
            .any(|v| !v.is_finite() || *v <= 0. || *v > 1e7)
            || self.name.trim().is_empty()
        {
            return Err("Enter a name and positive height/spread within modeling limits".into());
        }
        let label = (!self.label.trim().is_empty()).then(|| self.label.clone());
        if let Some(record) = self.existing {
            let move_by = plants::planar_move(
                document,
                &multicad_core::parameters::evaluate(document).map_err(|e| e.to_string())?,
                record,
                self.position,
                self.rotation_deg,
            )
            .map_err(|e| e.to_string())?;
            Ok(PlantCommand::Edit(Box::new(plants::PlantEditRequest {
                record,
                height_mm: self.height,
                spread_mm: self.spread,
                tree_dimensions: self.tree_dimensions,
                name: self.name.clone(),
                settings: plants::PlantInstance {
                    symbol_instance: record,
                    size_basis: self.size_basis,
                    label,
                    plan_visible: self.plan_visible,
                },
                move_by,
            })))
        } else {
            let half = self.rotation_deg.to_radians() / 2.;
            let mut request = self.seed.clone().ok_or("Choose a planting preset")?;
            let template =
                plants::template_for(&request.definition.template, request.definition.root)
                    .map_err(|e| e.to_string())?
                    .expect("generic plant");
            request.placement.name = self.name.clone();
            request.placement.placement = Placement {
                translation_mm: self.position,
                rotation_xyzw: [0., 0., half.portable_sin(), half.portable_cos()],
            };
            for (id, value) in [
                (template.height_parameter, self.height),
                (template.spread_parameter, self.spread),
            ] {
                request.placement.overrides.insert(
                    id,
                    symbols::SymbolValue {
                        value,
                        unit: "mm".into(),
                    },
                );
            }
            if let Some(tree_dimensions) = self.tree_dimensions {
                request
                    .set_tree_dimensions(tree_dimensions)
                    .map_err(|error| error.to_string())?;
            }
            request.settings.size_basis = self.size_basis;
            request.settings.label = label;
            request.settings.plan_visible = self.plan_visible;
            Ok(PlantCommand::Place(Box::new(request)))
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        use crate::localization::text;

        let (preset, spread) = match self.kind {
            PlantKind::Tree => ("Generic tree", "Crown diameter"),
            PlantKind::Shrub => ("Generic shrub", "Spread"),
        };
        if self.existing.is_some() {
            ui.label(&self.name);
        } else {
            ui.label(text(preset));
        }
        let mut changed = number(ui, "Height", "mm", &mut self.height, 1. ..=1e7, "");
        changed |= number(ui, spread, "mm", &mut self.spread, 1. ..=1e7, "");
        if let Some(dimensions) = &mut self.tree_dimensions {
            changed |= number(
                ui,
                "Trunk diameter",
                "mm",
                &mut dimensions.trunk_diameter_mm,
                1. ..=1e7,
                "",
            );
            changed |= number(
                ui,
                "Crown clearance",
                "mm",
                &mut dimensions.crown_clearance_mm,
                0. ..=1e7,
                "Ground level to the underside of the crown",
            );
            changed |= number(
                ui,
                "Root-space diameter",
                "mm",
                &mut dimensions.root_diameter_mm,
                1. ..=1e7,
                "Required root-space footprint",
            );
            changed |= number(
                ui,
                "Root-space depth",
                "mm",
                &mut dimensions.root_depth_mm,
                1. ..=1e7,
                "Required root space below ground",
            );
        }
        let placement = if self.existing.is_some() {
            "Move in view"
        } else {
            "Place in view"
        };
        if ui.selectable_label(self.placing, text(placement)).clicked() {
            self.placing = !self.placing;
            changed = true;
        }
        if self.awaiting_placement() {
            controls::form_instruction(
                ui,
                if self.existing.is_some() {
                    "Click in the garden view to move the plant"
                } else {
                    "Click in the garden view to place the plant"
                },
            );
        }
        ui.collapsing(text("Placement settings"), |ui| {
            ui.label(text("Name"));
            changed |= ui
                .add(
                    controls::inspector_text_edit(&mut self.name)
                        .desired_width(controls::inspector_width(ui)),
                )
                .changed();
            for (label, value) in ["Position X", "Position Y", "Elevation Z"]
                .into_iter()
                .zip(&mut self.position)
            {
                if number(
                    ui,
                    label,
                    "mm",
                    value,
                    f64::NEG_INFINITY..=f64::INFINITY,
                    "",
                ) {
                    self.placed = true;
                    self.placing = false;
                    changed = true;
                }
            }
            changed |= number(
                ui,
                "Rotation",
                "deg",
                &mut self.rotation_deg,
                f64::NEG_INFINITY..=f64::INFINITY,
                "",
            );
            ui.label(text("Size describes"));
            ui.horizontal_wrapped(|ui| {
                changed |= ui
                    .selectable_value(
                        &mut self.size_basis,
                        SizeBasis::PlannedMature,
                        text("Planned / mature"),
                    )
                    .changed();
                changed |= ui
                    .selectable_value(&mut self.size_basis, SizeBasis::Current, text("Current"))
                    .changed();
            });
            changed |= ui
                .checkbox(
                    &mut self.plan_visible,
                    text("Show footprint in planting plans"),
                )
                .changed();
            ui.label(text("Optional plan label"));
            changed |= ui
                .add(
                    controls::inspector_text_edit(&mut self.label)
                        .desired_width(controls::inspector_width(ui)),
                )
                .changed();
        });
        changed
    }
    pub(super) fn position_at(&mut self, p: [f64; 2]) -> Result<(), String> {
        if !self.placing {
            return Err("Start plant placement first".into());
        }
        if let Some(ground) = &self.ground {
            self.position[2] = ground.height_at(p);
        }
        self.position[0] = p[0];
        self.position[1] = p[1];
        self.placed = true;
        self.placing = false;
        Ok(())
    }
    pub fn viewport(&mut self, view: TerminationViewport<'_>) -> bool {
        let frame = multicad_core::sketch::Frame {
            origin: [0., 0., self.position[2]],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            n: [0., 0., 1.],
        };
        let hit = view.pointer.and_then(|p| match &self.ground {
            Some(g) => terrain_hit(g, view.camera.ray(p, view.rect)?, view.camera.perspective),
            None => view.camera.on_plane(p, view.rect, frame),
        });
        let center = if self.placing {
            hit.unwrap_or([self.position[0], self.position[1]])
        } else {
            [self.position[0], self.position[1]]
        };
        let z = if self.placing {
            self.ground
                .as_ref()
                .map_or(self.position[2], |g| g.height_at(center))
        } else {
            self.position[2]
        };
        let points = (0..=64)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / 64.;
                let p = view.camera.project(
                    [
                        (center[0] + self.spread / 2. * a.portable_cos()) as f32,
                        (center[1] + self.spread / 2. * a.portable_sin()) as f32,
                        z as f32,
                    ],
                    view.rect,
                );
                egui::pos2(p[0], p[1])
            })
            .collect();
        view.painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(2., egui::Color32::from_rgb(95, 185, 110)),
        ));
        if self.placing
            && view.clicked
            && let Some(p) = hit
        {
            return self.position_at(p).is_ok();
        }
        false
    }
}

// Intersect the actual sloping grade under the pointer. Projecting
// onto z=0 first would offset plants sideways in perspective.
fn terrain_hit(
    ground: &model::GroundDefinition,
    ray: crate::viewport::Ray,
    perspective: bool,
) -> Option<[f64; 2]> {
    let o = ray.origin();
    let d = ray.direction();
    let mut best = f64::INFINITY;
    let mut result = None;
    let mut accept = |t: f64| {
        if t >= best || !t.is_finite() || (perspective && t < 0.) {
            return;
        }
        let xy = [o[0] + t * d[0], o[1] + t * d[1]];
        if (ground.height_at(xy) - o[2] - t * d[2]).abs() < 1e-6 {
            best = t;
            result = Some(xy);
        }
    };
    if d[2].abs() > 1e-10 {
        accept((ground.elevation_mm - o[2]) / d[2]);
    }
    for patch in &ground.patches {
        if d[2].abs() > 1e-10 {
            accept((ground.elevation_mm + patch.rise_mm - o[2]) / d[2]);
        }
        for axis in 0..2 {
            for sign in [-1., 1.] {
                let slope = -sign * 2. * patch.rise_mm / patch.half_size_mm[axis];
                let denom = d[2] - slope * d[axis];
                if denom.abs() > 1e-10 {
                    let plane = ground.elevation_mm
                        + 2. * patch.rise_mm
                        + slope * (o[axis] - patch.center_mm[axis]);
                    accept((plane - o[2]) / denom);
                }
            }
        }
    }
    result
}

fn number(
    ui: &mut egui::Ui,
    label: &str,
    unit: &str,
    value: &mut f64,
    range: std::ops::RangeInclusive<f64>,
    help: &str,
) -> bool {
    crate::numeric_field::NumericField::new(label, unit)
        .id(ui.make_persistent_id(("plant-dimension", label)))
        .help(help)
        .value(ui, value, range)
        .input
        .changed()
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::commands::Channel;
    #[test]
    fn planting_intersects_the_ramp_before_the_baseline_in_perspective() {
        let mut session = Session::new(Document::new("Site").unwrap()).unwrap();
        let ground = model::GroundDefinition {
            elevation_mm: 200.,
            patches: vec![model::GradePatch {
                center_mm: [0., 0.],
                half_size_mm: [2000., 1000.],
                rise_mm: 300.,
            }],
        };
        let edit = model::prepare_ground(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            Some(&ground),
        )
        .unwrap();
        session.commit(edit).unwrap();
        let mut plant = PlantPanel::for_preset(session.document(), PlantKind::Shrub).unwrap();
        let ray = crate::viewport::Ray::new([2500., 0., 1350.], [-1., 0., -1.]).unwrap();
        let xy = terrain_hit(&ground, ray, true).unwrap();
        plant.position_at(xy).unwrap();
        for (value, expected) in plant.position.into_iter().zip([1500., 0., 350.]) {
            assert!((value - expected).abs() < 1e-6);
        }
    }
    #[test]
    fn viewport_click_configures_a_cancellable_native_plant_then_reopens_and_edits_it() {
        let mut session = Session::new(Document::new("Garden UI").unwrap()).unwrap();
        let before = session.document().clone();
        let mut panel = PlantPanel::for_preset(session.document(), PlantKind::Tree).unwrap();
        assert!(panel.request(session.document()).is_err());
        let context = egui::Context::default();
        context
            .run_ui(Default::default(), |ui| {
                let painter = ui.painter().clone();
                let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
                let view = TerminationViewport {
                    scene: None,
                    report: None,
                    camera: crate::camera::Camera {
                        roll: 0.0,
                        yaw: 0.,
                        pitch: std::f32::consts::FRAC_PI_2,
                        scale: 0.05,
                        target: [1000., 2000., 0.],
                        perspective: false,
                    },
                    rect,
                    pointer: Some(rect.center()),
                    clicked: true,
                    painter: &painter,
                    section: None,
                };
                assert!(panel.viewport(view));
            })
            .drop_without_applying_deltas();
        assert_eq!(panel.position, [1000., 2000., 0.]);
        assert_eq!(session.document(), &before);
        let request = panel.request(session.document()).unwrap();
        let PlantCommand::Place(ref created) = request else {
            panic!()
        };
        let record = created.placement.record;
        let instance = created.placement.instance;
        let first = request
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        multicad_model::Compiler::default()
            .compile(first.prepared.document(), session.revision())
            .unwrap();
        assert_eq!(session.document(), &before);
        // Dropping the candidate is Cancel; repeating Preview retains the output IDs.
        drop(first);
        let prepared = request
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        assert_eq!(session.revision(), 1);
        let facts = crate::architecture_view::Levels::new(session.document(), session.revision());
        assert_eq!(facts.level_for(instance), Some(None));
        assert!(
            facts
                .rows
                .iter()
                .find(|row| row.id.is_none())
                .unwrap()
                .members
                .iter()
                .any(|member| member.id == instance && member.kind == "Plant")
        );
        let mut edit = PlantPanel::existing(session.document(), record).unwrap();
        assert_eq!(edit.position, [1000., 2000., 0.]);
        edit.spread = 4500.;
        edit.position = [3000., 4000., 200.];
        edit.rotation_deg = 90.;
        edit.label = "T1".into();
        let prepared = edit
            .request(session.document())
            .unwrap()
            .prepare(&session, Actor::local(Channel::Ui))
            .unwrap();
        multicad_model::Compiler::default()
            .compile(prepared.prepared.document(), session.revision())
            .unwrap();
        session.commit(prepared.prepared).unwrap();
        let resolved = plants::resolve(session.document(), session.parameters(), record)
            .unwrap()
            .unwrap();
        assert_eq!(resolved.instance, instance);
        assert_eq!(resolved.spread_mm, 4500.);
        assert_eq!(resolved.label.as_deref(), Some("T1"));
        assert_eq!(
            model::resolve_instance_pose(session.document(), instance, session.parameters())
                .unwrap()
                .translation_mm,
            [3000., 4000., 200.]
        );
    }
}

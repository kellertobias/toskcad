use super::{
    Dimension, DimensionField, Document, EntityId, TerminationViewport, egui, length, mm, model,
};
use crate::{
    architecture_view::elevation_label,
    viewport::{PickFilter, PickOptions},
};
use multicad_core::parameters::{EvaluatedParameters, Unit};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LevelDirection {
    Above,
    Below,
}
impl LevelDirection {
    pub(crate) fn action(self) -> &'static str {
        match self {
            Self::Above => "Create level above",
            Self::Below => "Create level below",
        }
    }
    fn position(self) -> &'static str {
        match self {
            Self::Above => "above",
            Self::Below => "below",
        }
    }
    fn sign(self) -> f64 {
        match self {
            Self::Above => 1.,
            Self::Below => -1.,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WallEdge {
    Top,
    Base,
}
impl WallEdge {
    fn label(self) -> &'static str {
        match self {
            Self::Top => "Wall top",
            Self::Base => "Wall base",
        }
    }
    fn action(self) -> &'static str {
        match self {
            Self::Top => "Pick wall top",
            Self::Base => "Pick wall base",
        }
    }
}

enum ElevationSource {
    Height,
    Picking(WallEdge),
    Picked {
        edge: WallEdge,
        part: EntityId,
        elevation: f64,
    },
}

pub(super) struct LevelPlacement {
    reference: EntityId,
    direction: LevelDirection,
    height: DimensionField,
    source: ElevationSource,
}
impl LevelPlacement {
    pub(super) fn new(
        document: &Document,
        reference: EntityId,
        direction: LevelDirection,
    ) -> Result<Self, String> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
        let level = model::resolve_level(document, &parameters, reference)
            .map_err(|error| error.to_string())?;
        Ok(Self {
            reference,
            direction,
            height: mm(level.height_mm)?,
            source: ElevationSource::Height,
        })
    }

    pub(super) fn direction(&self) -> LevelDirection {
        self.direction
    }

    pub(super) fn picking(&self) -> bool {
        matches!(self.source, ElevationSource::Picking(_))
    }

    fn reference_elevation(
        &self,
        document: &Document,
        parameters: &EvaluatedParameters,
    ) -> Result<f64, String> {
        model::resolve_level(document, parameters, self.reference)
            .map(|level| level.elevation_mm)
            .map_err(|error| error.to_string())
    }

    fn checked_elevation(&self, origin: f64, value: f64) -> Result<f64, String> {
        if !value.is_finite() || (value - origin) * self.direction.sign() <= 0. {
            return Err(format!(
                "The new elevation must be {} the reference level",
                self.direction.position()
            ));
        }
        Ok(value)
    }

    pub(super) fn elevation(&self, document: &Document) -> Result<Dimension, String> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
        let origin = self.reference_elevation(document, &parameters)?;
        let value = match self.source {
            ElevationSource::Height => {
                let height = self
                    .height
                    .resolve(document)?
                    .value_in(Unit::Millimeter, Some(&parameters))?;
                origin + self.direction.sign() * height
            }
            ElevationSource::Picking(_) => {
                return Err("Click a wall in the viewport to use its elevation".into());
            }
            ElevationSource::Picked { elevation, .. } => elevation,
        };
        self.checked_elevation(origin, value).map(length)
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, document: &Document) -> bool {
        if let Some(level) = document.get(self.reference) {
            ui.label(crate::localization::localized_format!(
                "Reference level · {}",
                "Bezugsgeschoss · {}",
                level.name
            ));
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(
                    matches!(self.source, ElevationSource::Height),
                    "Enter height",
                )
                .clicked()
            {
                self.source = ElevationSource::Height;
                changed = true;
            }
            for edge in [WallEdge::Top, WallEdge::Base] {
                let selected = match self.source {
                    ElevationSource::Picking(side) | ElevationSource::Picked { edge: side, .. } => {
                        side == edge
                    }
                    ElevationSource::Height => false,
                };
                if ui.selectable_label(selected, edge.action()).clicked() {
                    self.source = ElevationSource::Picking(edge);
                    changed = true;
                }
            }
        });
        match self.source {
            ElevationSource::Height => {
                changed |= self.height.show(
                    ui,
                    crate::localization::text("Height difference"),
                    crate::localization::text("Positive distance from the reference level"),
                );
            }
            ElevationSource::Picking(_) => {}
            ElevationSource::Picked {
                edge,
                part,
                elevation,
            } => {
                let name = document.get(part).map_or("Wall", |part| part.name.as_str());
                ui.label(format!(
                    "{} · {name} · {}",
                    edge.label(),
                    elevation_label(elevation)
                ));
            }
        }
        changed
    }

    pub(super) fn viewport(
        &mut self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: TerminationViewport<'_>,
    ) -> Result<bool, String> {
        let ElevationSource::Picking(edge) = self.source else {
            return Ok(false);
        };
        let Some(scene) = view.scene.filter(|scene| {
            scene.stamp().document == document.id() && scene.stamp().revision == revision
        }) else {
            return if view.clicked {
                Err("Wait for the current model before picking a wall".into())
            } else {
                Ok(false)
            };
        };
        let Some(pointer) = view.pointer.filter(|p| view.rect.contains(*p)) else {
            return Ok(false);
        };
        let hit = scene.pick_screen_with(
            view.camera,
            view.rect,
            pointer,
            PickOptions {
                filter: PickFilter::Faces,
                include_hidden: false,
                section: view.section,
            },
        );
        let Some((part, wall)) = hit.and_then(|hit| {
            crate::modeling::opening::wall_of_part(document, hit.instance)
                .map(|wall| (hit.instance, wall))
        }) else {
            return if view.clicked {
                Err("Pick an Architecture wall in the viewport".into())
            } else {
                Ok(false)
            };
        };
        let wall = model::read_wall(document, wall).map_err(|error| error.to_string())?;
        let wall =
            model::resolve_wall(document, parameters, &wall).map_err(|error| error.to_string())?;
        let value = match edge {
            WallEdge::Top => wall.base_z_mm + wall.height_mm,
            WallEdge::Base => wall.base_z_mm,
        };
        let origin = self.reference_elevation(document, parameters)?;
        let checked = self.checked_elevation(origin, value);
        let tint = if checked.is_ok() {
            egui::Color32::from_rgb(255, 176, 64)
        } else {
            egui::Color32::LIGHT_RED
        };
        for i in 0..wall.points.len() - usize::from(!wall.closed) {
            let [a, b] = [wall.points[i], wall.points[(i + 1) % wall.points.len()]];
            if let Some(line) =
                view.camera
                    .segment([a[0], a[1], value], [b[0], b[1], value], view.rect)
            {
                view.painter
                    .line_segment(line, egui::Stroke::new(1.5, tint));
            }
        }
        if view.clicked {
            self.source = ElevationSource::Picked {
                edge,
                part,
                elevation: checked?,
            };
            return Ok(true);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{architecture_view::Levels, camera::Camera};
    use multicad_core::commands::{Actor, Channel};
    use multicad_model::Compiler;

    #[test]
    fn relative_level_uses_entered_height_and_exact_wall_top_or_base() {
        use super::super::{ArchitectureCommand, ArchitecturePanel};

        let (mut session, [ground, upper], _, _) = crate::architecture_view::tests::building();
        let actor = Actor::local(Channel::Ui);
        let (wall_type, prepared) = model::prepare_wall_type(
            &session,
            session.revision(),
            actor.clone(),
            "Wall type",
            &model::WallTypeDefinition {
                thickness: length(200.),
                height: length(2400.),
                justification: model::Justification::Center,
                material: None,
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        let request = model::WallRequest::new(
            "Wall reference",
            model::WallDefinition {
                route: None,
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                wall_type,
                layer_placement: None,
                path: vec![[length(0.), length(0.)], [length(4000.), length(0.)]],
                closed: false,
                automatic_slab: false,
                level: Some(ground),
                base_z: length(125.),
                thickness: None,
                height: None,
                justification: None,
                openings: vec![],
                cutouts: vec![],
            },
        );
        let prepared =
            model::prepare_wall(&session, session.revision(), actor.clone(), &request).unwrap();
        session.commit(prepared.prepared).unwrap();

        let mut above = ArchitecturePanel::level_relative(
            session.document(),
            "Roof".into(),
            ground,
            LevelDirection::Above,
        )
        .unwrap();
        above.level_placement.as_mut().unwrap().height.text = "-3.25 m".into();
        assert!(
            above
                .request(session.document(), true)
                .unwrap_err()
                .contains("above")
        );
        above.level_placement.as_mut().unwrap().height.text = "3.25 m".into();
        let prepared = above
            .request(session.document(), true)
            .unwrap()
            .prepare(&session, actor.clone())
            .unwrap();
        assert_eq!(model::levels(session.document()).count(), 2);
        session.commit(prepared.prepared).unwrap();

        let mut below = ArchitecturePanel::level_relative(
            session.document(),
            "Lower datum".into(),
            upper,
            LevelDirection::Below,
        )
        .unwrap();
        let native = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let scene =
            crate::modeling::native_fixture::scene(session.document(), native.snapshot(), 0)
                .unwrap();
        let camera = Camera {
            pitch: std::f32::consts::FRAC_PI_2,
            yaw: 0.,
            roll: 0.,
            target: [2000., 0., 3000.],
            scale: 0.1,
            perspective: false,
        };
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let ctx = egui::Context::default();
        for (edge, expected) in [(WallEdge::Top, 2525.), (WallEdge::Base, 125.)] {
            below.level_placement.as_mut().unwrap().source = ElevationSource::Picking(edge);
            assert!(
                below
                    .request(session.document(), true)
                    .unwrap_err()
                    .contains("Click a wall")
            );
            let mut output = ctx.run_ui(Default::default(), |ui| {
                assert!(below.viewport(
                    session.document(),
                    session.revision(),
                    session.parameters(),
                    TerminationViewport {
                        scene: Some(&scene),
                        report: None,
                        camera,
                        rect,
                        pointer: Some(rect.center()),
                        clicked: true,
                        painter: ui.painter(),
                        section: None,
                    }
                ));
            });
            output.textures_delta.clear();
            let ArchitectureCommand::Level { value, .. } =
                below.request(session.document(), true).unwrap()
            else {
                panic!("expected a level request")
            };
            assert_eq!(value.elevation, length(expected));
        }
        let prepared = below
            .request(session.document(), true)
            .unwrap()
            .prepare(&session, actor.clone())
            .unwrap();
        assert_eq!(model::levels(session.document()).count(), 3);
        session.commit(prepared.prepared).unwrap();
        let levels = Levels::new(session.document(), session.revision());
        assert_eq!(
            levels
                .rows
                .iter()
                .filter(|row| row.id.is_some())
                .map(|row| (row.name.as_str(), row.elevation_mm.clone().unwrap()))
                .collect::<Vec<_>>(),
            [
                ("Ground", 0.),
                ("Lower datum", 125.),
                ("Upper", 3000.),
                ("Roof", 3250.)
            ]
        );
        session.undo(session.revision(), actor).unwrap();
        assert!(!model::levels(session.document()).any(|level| level.name == "Lower datum"));
    }
}

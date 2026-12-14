use super::{Document, TerminationViewport, egui, model};
use crate::viewport::{PickFilter, PickOptions};
use multicad_core::parameters::EvaluatedParameters;

#[derive(Clone, Copy, PartialEq, Eq)]
enum WallEdge {
    Top,
    Base,
}
impl WallEdge {
    fn action(self) -> &'static str {
        match self {
            Self::Top => "Pick wall top",
            Self::Base => "Pick wall base",
        }
    }
}

#[derive(Default)]
pub(super) struct LevelPlacement {
    edge: Option<WallEdge>,
}
impl LevelPlacement {
    pub(super) fn picking(&self) -> bool {
        self.edge.is_some()
    }

    pub(super) fn cancel(&mut self) {
        self.edge = None;
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let previous = self.edge;
        ui.horizontal_wrapped(|ui| {
            for edge in [WallEdge::Top, WallEdge::Base] {
                let selected = self.edge == Some(edge);
                if ui
                    .selectable_label(selected, crate::localization::text(edge.action()))
                    .clicked()
                {
                    self.edge = (!selected).then_some(edge);
                }
            }
        });
        previous != self.edge
    }

    pub(super) fn viewport(
        &mut self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: TerminationViewport<'_>,
    ) -> Result<Option<f64>, String> {
        let Some(edge) = self.edge else {
            return Ok(None);
        };
        let Some(scene) = view.scene.filter(|scene| {
            scene.stamp().document == document.id() && scene.stamp().revision == revision
        }) else {
            return if view.clicked {
                Err("Wait for the current model before picking a wall".into())
            } else {
                Ok(None)
            };
        };
        let Some(pointer) = view.pointer.filter(|p| view.rect.contains(*p)) else {
            return Ok(None);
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
        let Some(wall) =
            hit.and_then(|hit| crate::modeling::opening::wall_of_part(document, hit.instance))
        else {
            return if view.clicked {
                Err("Pick an Architecture wall in the viewport".into())
            } else {
                Ok(None)
            };
        };
        let wall = model::read_wall(document, wall).map_err(|error| error.to_string())?;
        let wall =
            model::resolve_wall(document, parameters, &wall).map_err(|error| error.to_string())?;
        let value = match edge {
            WallEdge::Top => wall.base_z_mm + wall.height_mm,
            WallEdge::Base => wall.base_z_mm,
        };
        let ends = wall.points.last().zip(wall.points.first());
        let points = wall
            .points
            .iter()
            .zip(wall.points.iter().skip(1))
            .chain(ends.filter(|_| wall.closed));
        let tint = egui::Color32::from_rgb(255, 176, 64);
        for (&a, &b) in points {
            if let Some(line) =
                view.camera
                    .segment([a[0], a[1], value], [b[0], b[1], value], view.rect)
            {
                view.painter
                    .line_segment(line, egui::Stroke::new(1.5, tint));
            }
        }
        if view.clicked {
            self.cancel();
            return Ok(Some(value));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{architecture_view::Levels, camera::Camera};
    use multicad_core::commands::{Actor, Channel};
    use multicad_model::Compiler;

    #[test]
    fn add_level_uses_entered_elevation_and_exact_wall_top_or_base() {
        use super::super::{ArchitectureCommand, ArchitecturePanel, EntityId, length};

        let (mut session, [ground, _], _, _) = crate::architecture_view::tests::building();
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
                tilt_deg: 0.,
                stair_cut: None,
                automatic_slab: false,
                level: Some(ground),
                base_z: length(125.123456),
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

        let mut manual = ArchitecturePanel::level(session.document(), "Roof".into(), None).unwrap();
        manual.elevation.text = "3.25 m".into();
        let prepared = manual
            .request(session.document(), true)
            .unwrap()
            .prepare(&session, actor.clone())
            .unwrap();
        assert_eq!(model::levels(session.document()).count(), 2);
        session.commit(prepared.prepared).unwrap();

        let mut picked =
            ArchitecturePanel::level(session.document(), "Lower datum".into(), None).unwrap();
        picked.elevation = super::super::DimensionField::from_dimension(&length(0.), "m").unwrap();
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
        for (edge, expected) in [(WallEdge::Top, 2525.123456), (WallEdge::Base, 125.123456)] {
            picked.level_placement.as_mut().unwrap().edge = Some(edge);
            assert!(
                picked
                    .request(session.document(), true)
                    .unwrap_err()
                    .contains("Click a wall")
            );
            let mut output = ctx.run_ui(Default::default(), |ui| {
                assert!(picked.viewport(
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
                picked.request(session.document(), true).unwrap()
            else {
                panic!("expected a level request")
            };
            assert_eq!(value.elevation, length(expected));
        }
        let prepared = picked
            .request(session.document(), true)
            .unwrap()
            .prepare(&session, actor.clone())
            .unwrap();
        assert_eq!(model::levels(session.document()).count(), 3);
        session.commit(prepared.prepared).unwrap();
        let levels = Levels::new(session.document(), session.revision());
        assert_eq!(
            levels
                .sidebar_rows()
                .into_iter()
                .filter(|row| row.id.is_some())
                .map(|row| (row.name.as_str(), row.elevation_mm.clone().unwrap()))
                .collect::<Vec<_>>(),
            [
                ("Roof", 3250.),
                ("Upper", 3000.),
                ("Lower datum", 125.123456),
                ("Ground", 0.),
            ]
        );
        session.undo(session.revision(), actor).unwrap();
        assert!(!model::levels(session.document()).any(|level| level.name == "Lower datum"));
    }
}

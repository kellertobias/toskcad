//! Graphical inputs and resolver-derived plan cues; native Preview owns solids.
use super::*;
use multicad_core::parameters::EvaluatedParameters;
use multicad_precision::PortableMath as _;
mod wall_clearance;
pub(super) use wall_clearance::WallClearance;

const WALL_SNAP_RADIUS_POINTS: f64 = 12.;
const CORNER_RECHECK_MM: f64 = 1e-6;
const WALL_COLLISION: &str =
    "Stair footprint overlaps a wall. Move it clear or hold Shift for free placement.";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StairEnter {
    Direction { free: bool },
    Apply,
}

fn fit_start(
    document: &Document,
    parameters: &EvaluatedParameters,
    walls: &WallClearance,
    radius: f64,
    definition: &mut StairDefinition,
    resolved: &mut model::ResolvedStair,
) -> Option<[f64; 2]> {
    let offset = |stair: &model::ResolvedStair| {
        let footprints: Vec<_> = stair
            .pieces
            .iter()
            .map(model::StairPiece::plan_corners)
            .collect();
        walls.start_offset(
            &footprints,
            stair.walking_line[0],
            radius,
            stair.pieces[0].width_mm,
        )
    };
    if let Some(offset) = offset(resolved) {
        return Some(offset);
    }

    // Let the first riser be placed in a narrow space that only fits a
    // different heading. The second click still chooses the final direction.
    let nearest = (definition.direction_deg / 45.).round() * 45.;
    let mut alternative = definition.clone();
    for step in [0., 45., -45., 90., -90., 135., -135., 180.] {
        alternative.direction_deg = (nearest + step + 180.).rem_euclid(360.) - 180.;
        if alternative.direction_deg != definition.direction_deg
            && let Ok(stair) = model::resolve_stair(document, parameters, &alternative)
            && let Some(offset) = offset(&stair)
        {
            definition.direction_deg = alternative.direction_deg;
            *resolved = stair;
            return Some(offset);
        }
    }
    None
}

impl ArchitecturePanel {
    pub(in crate::modeling) fn uses_stair_enter(&self) -> bool {
        self.kind == ArchitectureKind::Stair && !self.stair_base_draft()
    }

    pub(in crate::modeling) fn queue_stair_enter(&mut self, free: bool) {
        if self.level.is_none() {
            self.error = Some("Choose a base level for the stair".into());
        } else if !self.stair_placing {
            self.stair_enter = Some(StairEnter::Apply);
        } else if self.stair_start_pick.is_some() {
            self.stair_enter = Some(StairEnter::Direction { free });
        } else {
            self.error = Some(self.stair_step().into());
        }
    }

    pub(in crate::modeling) fn take_stair_apply(&mut self, enabled: bool) -> bool {
        let requested = self.stair_enter == Some(StairEnter::Apply);
        if requested || !enabled {
            self.stair_enter = None;
        }
        enabled && requested
    }

    pub(super) fn awaiting_stair_placement(&self) -> bool {
        self.kind == ArchitectureKind::Stair
            && !self.stair_base_draft()
            && (self.stair_placing || self.level.is_none())
    }

    pub(super) fn stair_step(&self) -> &'static str {
        if !self.stair_placing {
            "Preview and Apply the stair"
        } else if self.stair_corner_picked {
            "Click to confirm the wall corner"
        } else if self.stair_start_pick.is_some() {
            "Click to set the walking direction"
        } else {
            "Click to place the first riser"
        }
    }

    pub(super) fn stair_viewport(
        &mut self,
        document: &Document,
        revision: u64,
        parameters: &EvaluatedParameters,
        view: TerminationViewport<'_>,
    ) -> bool {
        let keyboard_free = if let Some(StairEnter::Direction { free }) = self.stair_enter {
            self.stair_enter = None;
            Some(free)
        } else {
            None
        };
        let confirm = keyboard_free.is_some();
        let Some(level) = self.level.filter(|_| !self.stair_base_draft()) else {
            if confirm {
                self.error = Some("Choose a base level for the stair".into());
            }
            return false;
        };
        let resolved_level = match model::resolve_level(document, parameters, level) {
            Ok(value) => value,
            Err(error) => {
                if confirm {
                    self.error = Some(error.to_string());
                }
                return false;
            }
        };
        let elevation = resolved_level.elevation_mm;
        let frame = multicad_core::sketch::Frame {
            origin: [0., 0., elevation],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            n: [0., 0., 1.],
        };
        let free = keyboard_free.unwrap_or_else(|| {
            view.painter.ctx().input(|input| {
                if view.clicked {
                    crate::selection_input::primary_click_modifiers(input, view.rect).shift
                } else {
                    input.modifiers.shift
                }
            })
        });
        let hit = view
            .pointer
            .filter(|point| view.rect.contains(*point))
            .and_then(|point| view.camera.on_plane(point, view.rect, frame));
        let mut definition = match self.stair(document) {
            Ok(value) => value,
            Err(error) => {
                if confirm {
                    self.error = Some(error);
                }
                return false;
            }
        };
        let mut position = None;
        let picking_start = self.stair_start_pick.is_none();
        let hold_corner = self.stair_corner_picked && self.stair_snap && !free;
        if self.stair_placing
            && let Some(raw) = hit
        {
            let point = if self.stair_snap && !free {
                raw.map(|value| (value / 10.).round() * 10.)
            } else {
                raw
            };
            if hold_corner {
                position = Some(self.start);
            } else if let Some(picked) = self.stair_start_pick {
                let delta = [point[0] - self.start[0], point[1] - self.start[1]];
                let motion = [raw[0] - picked[0], raw[1] - picked[1]];
                if motion[0].portable_hypot(motion[1]) > 1e-6
                    && delta[0].portable_hypot(delta[1]) > 1e-6
                {
                    let angle = delta[1].portable_atan2(delta[0]).to_degrees();
                    definition.direction_deg = if free {
                        angle
                    } else {
                        (angle / 45.).round() * 45.
                    };
                    position = Some(self.start);
                } else if view.clicked {
                    self.error = Some("Choose a direction away from the first riser".into());
                }
            } else {
                definition.start = point.map(length);
                position = Some(point);
            }
        }
        if (confirm || hold_corner) && position.is_none() {
            // A stationary pointer or a pointer outside the canvas leaves
            // the provisional heading visible and ready to choose.
            position = Some(self.start);
        }
        let mut resolved = match model::resolve_stair(document, parameters, &definition) {
            Ok(value) => value,
            Err(error) => {
                if confirm {
                    self.error = Some(error.to_string());
                }
                return false;
            }
        };
        let mut blocked = false;
        let mut changed = false;
        let mut corner = None;
        let mut corner_lost = false;
        if let Some(mut point) = position {
            if !free {
                let scene = view.scene.filter(|scene| {
                    let stamp = scene.stamp();
                    stamp.document == document.id() && stamp.revision == revision
                });
                let walls = self.stair_walls.get_or_insert_with(|| {
                    WallClearance::new(document, parameters, revision, level, elevation, scene)
                });
                if walls.revision != revision
                    || walls.level != level
                    || walls.scene != scene.map(|scene| scene.stamp())
                {
                    *walls =
                        WallClearance::new(document, parameters, revision, level, elevation, scene);
                }
                if self.stair_snap
                    && (picking_start || hold_corner)
                    && let StairForm::QuarterTurn { turn } = definition.form
                {
                    let radius = if picking_start {
                        (WALL_SNAP_RADIUS_POINTS / f64::from(view.camera.scale)).min(250.)
                    } else {
                        CORNER_RECHECK_MM
                    };
                    let footprints: Vec<_> = resolved
                        .pieces
                        .iter()
                        .map(model::StairPiece::plan_corners)
                        .collect();
                    corner = walls.corner_snap(
                        &footprints,
                        point,
                        definition.direction_deg,
                        turn,
                        radius,
                    );
                }
                if picking_start {
                    let radius = (WALL_SNAP_RADIUS_POINTS / f64::from(view.camera.scale)).min(250.);
                    let offset = if let Some(snap) = &corner {
                        definition.direction_deg = snap.direction_deg;
                        Some(snap.offset)
                    } else {
                        fit_start(
                            document,
                            parameters,
                            walls,
                            radius,
                            &mut definition,
                            &mut resolved,
                        )
                    };
                    match offset {
                        Some([x, y]) if corner.is_some() || x != 0. || y != 0. => {
                            point = [point[0] + x, point[1] + y];
                            definition.start = point.map(length);
                            let Ok(snapped) =
                                model::resolve_stair(document, parameters, &definition)
                            else {
                                return false;
                            };
                            resolved = snapped;
                        }
                        Some(_) => {}
                        None => blocked = true,
                    }
                } else {
                    let footprints: Vec<_> = resolved
                        .pieces
                        .iter()
                        .map(model::StairPiece::plan_corners)
                        .collect();
                    blocked = walls.intersects(&footprints, [0., 0.]);
                    corner_lost = hold_corner && corner.is_none();
                    if corner_lost {
                        self.stair_corner_picked = false;
                    }
                }
            }
            if view.clicked || confirm {
                if blocked {
                    self.error = Some(WALL_COLLISION.into());
                } else if !corner_lost {
                    if picking_start {
                        self.start = point;
                        self.stair_start_pick = hit;
                        self.stair_corner_picked = corner.is_some();
                    } else {
                        self.stair_placing = false;
                        self.stair_start_pick = None;
                        self.stair_corner_picked = false;
                        if confirm {
                            self.stair_enter = Some(StairEnter::Apply);
                        }
                    }
                    self.direction_deg = definition.direction_deg;
                    self.stamp.changed();
                    self.error = None;
                    changed = true;
                }
            }
        }
        let color = if blocked {
            egui::Color32::LIGHT_RED
        } else {
            egui::Color32::from_rgb(230, 190, 95)
        };
        if self.stair_placing {
            let level = document
                .get(level)
                .map_or("Base level", |level| level.name.as_str());
            view.painter.text(
                view.rect.left_top() + egui::vec2(12., 12.),
                egui::Align2::LEFT_TOP,
                format!(
                    "{level} · {}",
                    crate::localization::text(if blocked {
                        WALL_COLLISION
                    } else {
                        self.stair_step()
                    })
                ),
                egui::FontId::proportional(12.),
                color,
            );
        }
        {
            let project = |point: [f64; 2]| {
                let pixel = view.camera.project(
                    [point[0] as f32, point[1] as f32, elevation as f32],
                    view.rect,
                );
                egui::pos2(pixel[0], pixel[1])
            };
            let stroke = egui::Stroke::new(1.5, color);
            if let Some(snap) = corner {
                let wall_stroke = egui::Stroke::new(3., egui::Color32::LIGHT_BLUE);
                for face in snap.faces {
                    view.painter.line_segment(face.map(project), wall_stroke);
                }
                let at = project(snap.point);
                view.painter.circle_stroke(at, 5., wall_stroke);
                view.painter.text(
                    at + egui::vec2(8., -8.),
                    egui::Align2::LEFT_BOTTOM,
                    crate::localization::text("Wall corner"),
                    egui::FontId::proportional(11.),
                    wall_stroke.color,
                );
            }
            for piece in &resolved.pieces {
                let corners = piece.plan_corners();
                view.painter.add(egui::Shape::line(
                    corners
                        .into_iter()
                        .chain([corners[0]])
                        .map(project)
                        .collect(),
                    stroke,
                ));
            }
            for segment in resolved.walking_line.windows(2) {
                let start = project(segment[0]);
                let end = project(segment[1]);
                view.painter.arrow(start, end - start, stroke);
            }
            if self.stair_start_pick.is_some()
                && let Some(segment) = resolved.walking_line.get(..2)
            {
                let at = project([
                    (segment[0][0] + segment[1][0]) * 0.5,
                    (segment[0][1] + segment[1][1]) * 0.5,
                ]);
                view.painter.text(
                    at + egui::vec2(6., -8.),
                    egui::Align2::LEFT_BOTTOM,
                    crate::localization::text("Walking direction"),
                    egui::FontId::proportional(11.),
                    stroke.color,
                );
            }
            if let Some(start) = resolved.walking_line.first() {
                let point = project(*start);
                view.painter.circle_filled(point, 3., stroke.color);
                view.painter.text(
                    point + egui::vec2(6., -6.),
                    egui::Align2::LEFT_BOTTOM,
                    crate::localization::text("First riser"),
                    egui::FontId::proportional(11.),
                    stroke.color,
                );
            }
        }
        changed
    }
}

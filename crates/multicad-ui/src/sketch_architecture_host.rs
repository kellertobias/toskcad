//! Architecture's local view/level controls and canonical modeling entry points.
use super::*;
use crate::{
    architecture_view::{self, elevation_label},
    model_tree::TreeEvents,
};
use multicad_core::project_file::ProjectResources;
use std::collections::BTreeSet;

impl SketchEditor {
    pub(crate) fn use_section_plane(
        &mut self,
        session: &Session,
        id: EntityId,
    ) -> Result<(), String> {
        self.solid
            .section
            .use_plane(session, id, self.evaluated.as_ref())
    }
    pub(crate) fn section_view(&mut self) -> &mut crate::viewport::SectionView {
        &mut self.solid.section
    }
    pub(super) fn modeling_section(&self) -> Option<crate::viewport::SectionPlane> {
        if !self.measurement.active() {
            if self.model.screw_connection_picker().is_some()
                || self.model.profile_connection_picker().is_some()
            {
                return None;
            }
            if let Some(section) = self.connection_section {
                return Some(section);
            }
        }
        if self.architecture.planar() {
            None
        } else {
            self.solid.section.plane()
        }
    }
    pub(crate) fn viewport_png_available(&self) -> bool {
        !self.architecture.planar()
            && self.developed_viewport.is_none()
            && self.viewport_rect.is_some()
    }

    pub fn architecture_recall(&self) -> architecture_view::Recall {
        self.architecture.recall
    }
    pub fn saved_architecture_view(&self) -> Option<architecture_view::Recall> {
        self.architecture.saved()
    }
    pub fn restore_architecture_view(&mut self, recall: architecture_view::Recall) {
        self.architecture.restore(recall, &mut self.camera);
    }
    pub fn set_architecture_active(&mut self, active: bool, session: &Session) {
        if active {
            self.architecture
                .sync(session.document(), session.revision());
        }
        let was_planar = self.architecture.planar();
        self.architecture
            .set_enabled(active && !self.editing && !self.picking, &mut self.camera);
        if !self.architecture.enabled
            && let Some(previous) = self.architecture.previous_section.take()
        {
            self.solid.section = previous;
        }
        if !was_planar
            && self.architecture.planar()
            && !session.document().entities().any(|entity| {
                matches!(
                    entity.data,
                    EntityData::Part { .. } | EntityData::Instance { .. }
                )
            })
        {
            self.camera.scale = 0.05;
        }
    }
    pub(super) fn prepare_architecture_level(&mut self, session: &Session) -> Result<(), String> {
        self.architecture
            .sync(session.document(), session.revision());
        self.architecture.elevation()?;
        self.model
            .set_architecture_level(self.architecture.recall.level);
        Ok(())
    }
    pub(super) fn architecture_panel(
        &mut self,
        ui: &mut egui::Ui,
        session: &Session,
        resources: &ProjectResources,
        feed: &crate::viewport::SceneFeed,
        scene: Option<&crate::viewport::Scene>,
    ) {
        if !self.architecture.enabled {
            return;
        }
        let can_change = !self.has_pending_edits() && !self.measurement.active();
        let can_author = can_change && self.model.has_backend();
        let can_view =
            (!self.has_pending_edits() || self.model.active()) && !self.measurement.active();
        let mut active = self.architecture.recall.level;
        let mut focus_level = None;
        let mut selected = None;
        let mut edit = false;
        let mut edit_level = None;
        let new_level =
            crate::controls::sidebar_heading(ui, crate::localization::text("Levels"), |ui| {
                ui.add_enabled_ui(can_author, |ui| {
                    icons::compact_button(ui, Icon::New, "Add Level")
                })
                .inner
                .clicked()
            });
        let elevation = self.architecture.elevation();
        if let Err(error) = &elevation {
            ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
        }
        if self.architecture.planar() && active.is_some() && elevation.is_ok() {
            use crate::viewport::PlanReferenceSide;
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(
                    &mut self.architecture.references_above,
                    egui::RichText::new(crate::localization::text("Levels above"))
                        .color(PlanReferenceSide::Above.color()),
                );
                ui.checkbox(
                    &mut self.architecture.references_below,
                    egui::RichText::new(crate::localization::text("Levels below"))
                        .color(PlanReferenceSide::Below.color()),
                );
            });
        }
        egui::ScrollArea::vertical()
            .id_salt("architecture-level-groups")
            .max_height(230.)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if let Some(levels) = &self.architecture.levels {
                    for level in levels.sidebar_rows() {
                        let elevation = level.elevation_mm.as_ref().map_or_else(
                            |_| "needs repair".into(),
                            |&value| elevation_label(value),
                        );
                        let label = egui::RichText::new(format!("{} · {elevation}", level.name));
                        let is_active = active == level.id;
                        let label = if is_active { label.strong() } else { label };
                        ui.push_id(level.id, |ui| {
                            ui.horizontal(|ui| {
                                let editable = level.id.filter(|_| is_active);
                                let reserved =
                                    editable.map_or(0., |_| 24. + ui.spacing().item_spacing.x);
                                let width = (ui.available_width()
                                    - reserved
                                    - 2. * ui.spacing().button_padding.x)
                                    .max(0.);
                                let label = egui::WidgetText::from(label).into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Wrap),
                                    width,
                                    egui::TextStyle::Button,
                                );
                                let response = ui.add_enabled(
                                    can_view,
                                    egui::Button::selectable(is_active, label),
                                );
                                if let Some(id) = level.id
                                    && can_change
                                {
                                    response.context_menu(|ui| {
                                        if ui
                                            .button(crate::localization::text("Focus submodel"))
                                            .clicked()
                                        {
                                            focus_level = Some(id);
                                            ui.close();
                                        }
                                    });
                                }
                                if response.clicked() {
                                    if self.focused_level(session.document()) && can_change {
                                        focus_level = level.id;
                                    }
                                    active = level.id;
                                }
                                response.on_hover_text(
                                    level.owner.as_ref().map_or_else(Clone::clone, |owner| {
                                        format!("Owner · {owner}")
                                    }),
                                );
                                if let Some(id) = editable {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .add_enabled_ui(can_author, |ui| {
                                                    icons::compact_button(
                                                        ui,
                                                        Icon::Sketch,
                                                        "Edit level",
                                                    )
                                                })
                                                .inner
                                                .clicked()
                                            {
                                                edit_level = Some(id);
                                            }
                                        },
                                    );
                                }
                            });
                        });
                        if active == level.id {
                            ui.indent(("architecture-level-members", level.id), |ui| {
                                match &level.owner {
                                    Ok(owner) => {
                                        ui.weak(crate::localization::localized_format!(
                                            "Owner · {owner}",
                                            "Zugeordnet zu · {owner}"
                                        ));
                                    }
                                    Err(error) => {
                                        ui.colored_label(
                                            Color32::LIGHT_RED,
                                            crate::localization::feedback(error),
                                        );
                                    }
                                }
                                if let Err(error) = &level.elevation_mm {
                                    ui.colored_label(
                                        Color32::LIGHT_RED,
                                        crate::localization::feedback(error),
                                    );
                                }
                                if level.members.is_empty() {
                                    ui.weak(crate::localization::text("No level-owned objects"));
                                }
                                for member in &level.members {
                                    let response = ui.add_enabled(
                                        can_change,
                                        egui::Button::selectable(
                                            self.tree_selection.contains(&member.id),
                                            format!("{} · {}", member.kind, member.name),
                                        ),
                                    );
                                    if response.clicked() || response.double_clicked() {
                                        selected = Some(member.id);
                                    }
                                    edit |= response.double_clicked();
                                }
                            });
                        }
                    }
                    for error in &levels.diagnostics {
                        ui.colored_label(Color32::LIGHT_RED, crate::localization::feedback(error));
                    }
                }
            });
        if let Some(id) = focus_level {
            self.queue_submodel(ui, Some(id));
        }
        if active != self.architecture.recall.level {
            self.architecture.recall.level = active;
            if self.architecture.planar() {
                self.architecture.constrain(&mut self.camera);
            }
            self.model.set_architecture_level(active);
            ui.ctx().request_repaint();
        }
        if let Some(id) = selected {
            self.handle_tree_events(
                session,
                scene,
                TreeEvents {
                    selection: Some(BTreeSet::from([id])),
                    ..Default::default()
                },
            );
            if edit
                && let Err(error) =
                    self.edit_architecture_member(session, resources, feed, id, false)
            {
                self.message = error;
            }
        }
        if new_level || edit_level.is_some() {
            match self
                .model
                .begin_level(session, resources, edit_level, Channel::Ui)
            {
                Ok(()) => {
                    self.message =
                        "Level · change its source dimensions, then Preview and Apply".into()
                }
                Err(error) => self.message = error,
            }
        }
        if self.model.active() {
            ui.label(crate::localization::localized_format!(
                "Object · {}",
                "Objekt · {}",
                self.model.label()
            ));
        } else if let Some(member) = self.architecture.levels.as_ref().and_then(|levels| {
            levels
                .rows
                .iter()
                .flat_map(|level| &level.members)
                .find(|member| {
                    self.tree_selection.contains(&member.id)
                        || self.solid.selected_id() == Some(member.id)
                })
        }) {
            ui.label(crate::localization::localized_format!(
                "Object · {}",
                "Objekt · {}",
                member.kind
            ));
            if matches!(member.kind, "Equipment" | "Plant")
                && self
                    .tree_selection
                    .iter()
                    .copied()
                    .chain(self.solid.selected_ids())
                    .all(|id| id == member.id)
            {
                let id = member.id;
                let edit_label = if member.kind == "Plant" {
                    "Edit planting"
                } else {
                    "Edit equipment"
                };
                ui.horizontal_wrapped(|ui| {
                    for (label, move_in_view) in [(edit_label, false), ("Move in view", true)] {
                        if ui
                            .add_enabled(
                                can_author,
                                egui::Button::new(crate::localization::text(label)),
                            )
                            .clicked()
                            && let Err(error) = self.edit_architecture_member(
                                session,
                                resources,
                                feed,
                                id,
                                move_in_view,
                            )
                        {
                            self.message = error;
                        }
                    }
                });
            }
        }
        ui.separator();
    }
    fn edit_architecture_member(
        &mut self,
        session: &Session,
        resources: &ProjectResources,
        feed: &crate::viewport::SceneFeed,
        id: EntityId,
        move_in_view: bool,
    ) -> Result<(), String> {
        if crate::modeling::ModelToolController::editable(session.document(), id) {
            return self.begin_feature_edit(session, resources, feed, id, Channel::Ui);
        }
        if let Some(EntityData::Part { features, .. }) = session.document().get(id).map(|e| &e.data)
            && let Some(feature) = features.iter().rev().find(|feature| {
                crate::modeling::ModelToolController::editable(session.document(), **feature)
            })
        {
            return self.begin_feature_edit(session, resources, feed, *feature, Channel::Ui);
        }
        let record = session.document().entities().find_map(|entity| {
            if matches!(&entity.data, EntityData::Extension { definition, .. } if definition.type_id == multicad_core::symbols::INSTANCE_TYPE) {
                multicad_core::symbols::read_instance(session.document(),entity.id).ok()
                    .filter(|symbol| symbol.instance == id).map(|_|entity.id)
            } else { None }
        }).ok_or("Select an editable Architecture object")?;
        if !self.primitive_ready() {
            return Err("Apply or cancel the active operation before editing equipment".into());
        }
        if multicad_core::plants::resolve(session.document(), session.parameters(), record)
            .map_err(|error| error.to_string())?
            .is_some()
        {
            self.model.begin_planting_existing(
                session,
                resources,
                record,
                Channel::Ui,
                move_in_view,
            )?;
            self.message = crate::localization::text(if move_in_view {
                "Click in the garden view to move the plant"
            } else {
                "Edit the plant dimensions or move it in the view"
            })
            .into();
            return Ok(());
        }
        self.model.begin_equipment_existing(
            session,
            resources,
            record,
            move_in_view,
            Channel::Ui,
        )?;
        self.message = if move_in_view {
            "Equipment · click the new position in the view, then Apply"
        } else {
            "Equipment · edit its saved controls or choose Move in view"
        }
        .into();
        Ok(())
    }
}

//! Edit project-local symbol geometry with the regular Model workspace.
use super::*;
use multicad_core::{
    commands::SessionStamp,
    project_file::ContentHash,
    symbols::{self, SymbolDefinition},
};

pub(super) struct SharedGeometryEdit {
    pub parent: EntityId,
    definition: EntityId,
    original_pin: ContentHash,
    resources_fingerprint: String,
    staged: Option<StagedGeometry>,
}

#[derive(Clone, Copy)]
struct StagedGeometry {
    source: SessionStamp,
    pin: ContentHash,
}

impl Application {
    pub(super) fn open_shared_geometry(&mut self, definition: EntityId) -> Result<(), String> {
        let parent = self.current();
        if parent.pending_edits() || parent.sketch.symbol_active() {
            return Err("Apply or cancel the active tool before editing shared geometry".into());
        }
        let document = parent.session.document();
        if !symbols::is_project_local(document, definition).map_err(|error| error.to_string())? {
            return Err("Choose a project-local linked copy to edit its shared geometry".into());
        }
        if let Some(index) = self.projects.iter().position(|project| {
            project
                .shared_geometry
                .as_ref()
                .is_some_and(|edit| edit.parent == parent.local_id && edit.definition == definition)
        }) {
            self.activate_project(index);
            return Ok(());
        }
        let symbol = symbols::read_definition(document, definition).map_err(|e| e.to_string())?;
        let original_pin = symbol.pin().map_err(|e| e.to_string())?;
        let mut draft = Project::new(symbol.template)?;
        draft.resources = parent.resources.clone();
        draft.view = crate::recent_projects::RecentView {
            mode: Mode::Model,
            workspace: "Common".into(),
            ..Default::default()
        };
        draft.shared_geometry = Some(SharedGeometryEdit {
            parent: parent.local_id,
            definition,
            original_pin,
            resources_fingerprint: parent.resources.fingerprint(),
            staged: None,
        });
        self.projects.push(draft);
        self.activate_project(self.projects.len() - 1);
        self.message = crate::localization::text(
            "Edit the shared model, then review the changes for its linked copies.",
        )
        .into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn show_shared_geometry_controls(&mut self, ui: &mut egui::Ui) {
        if self.current().shared_geometry.is_none() {
            return;
        }
        let (review, discard) = egui::Panel::top("shared-symbol-geometry")
            .frame(
                egui::Frame::new()
                    .fill(crate::theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let enabled = self.current().session.dirty()
                        && !self.current().pending_edits()
                        && self.file_action.is_none()
                        && !self.file_busy();
                    let review = ui
                        .add_enabled(
                            enabled,
                            egui::Button::new(crate::localization::text(
                                "Review changes for linked copies",
                            )),
                        )
                        .on_disabled_hover_text(crate::localization::text(
                            "Apply the edits in this workspace before reviewing linked copies.",
                        ))
                        .clicked();
                    let discard = ui
                        .add_enabled(
                            self.can_close_project(),
                            egui::Button::new(crate::localization::text("Discard shared edits")),
                        )
                        .clicked();
                    (review, discard)
                })
                .inner
            })
            .inner;
        let result = if review {
            self.review_shared_geometry()
        } else if discard {
            self.request_close_project()
        } else {
            return;
        };
        if let Err(error) = result {
            self.message = crate::localization::feedback(error);
            self.message_error = true;
        }
        ui.ctx().request_repaint();
    }

    fn review_shared_geometry(&mut self) -> Result<(), String> {
        let draft = self.current();
        let edit = draft
            .shared_geometry
            .as_ref()
            .ok_or("Open the shared geometry first")?;
        if draft.pending_edits() {
            return Err("Apply the edits in this workspace before reviewing linked copies.".into());
        }
        if draft.resources.fingerprint() != edit.resources_fingerprint {
            return Err("This shared edit adds or changes project files. Use the original project's assets when editing linked geometry.".into());
        }
        let parent_index = self
            .projects
            .iter()
            .position(|project| project.local_id == edit.parent)
            .ok_or("The original project is closed")?;
        let parent = &self.projects[parent_index];
        if parent.pending_edits() {
            return Err("Apply or cancel the active tool in the original project first".into());
        }
        let document = parent.session.document();
        let current =
            symbols::read_definition(document, edit.definition).map_err(|e| e.to_string())?;
        if current.pin().map_err(|error| error.to_string())? != edit.original_pin {
            return Err("The shared definition changed in the original project. Reopen its current geometry before making further changes.".into());
        }
        if &current.template == draft.session.document() {
            return Err("The shared geometry has no changes to review".into());
        }
        let replacement = SymbolDefinition {
            revision: symbols::next_revision(document, current.symbol, &current.revision)
                .map_err(|error| error.to_string())?,
            template: draft.session.document().clone(),
            ..current
        };
        let staged = StagedGeometry {
            source: parent.session.stamp(),
            pin: replacement.pin().map_err(|error| error.to_string())?,
        };
        let definition = edit.definition;
        let parent = &mut self.projects[parent_index];
        parent.sketch.begin_shared_geometry_update(
            &parent.session,
            &parent.resources,
            definition,
            replacement,
        )?;
        if let Some(edit) = &mut self.current_mut().shared_geometry {
            edit.staged = Some(staged);
        }
        self.activate_project(parent_index);
        self.mode = Mode::Model;
        self.tab = 0;
        self.message = crate::localization::text(
            "Review the linked copies, then Apply the shared geometry update.",
        )
        .into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn cancel_shared_geometry_review(&mut self) {
        let Some(edit) = self.current().shared_geometry.as_ref() else {
            return;
        };
        let (Some(staged), Some(parent)) = (
            edit.staged,
            self.projects.iter().position(|p| p.local_id == edit.parent),
        ) else {
            return;
        };
        let definition = edit.definition;
        self.projects[parent]
            .sketch
            .cancel_shared_geometry_update(definition, staged.pin);
    }

    pub(super) fn has_dirty_shared_geometry_draft(&self) -> bool {
        let parent = self.current().local_id;
        self.projects.iter().any(|project| {
            project
                .shared_geometry
                .as_ref()
                .is_some_and(|edit| edit.parent == parent)
                && project.dirty()
        })
    }

    pub(super) fn close_clean_shared_geometry_drafts(&mut self) {
        let parent = self.current().local_id;
        while let Some(index) = self.projects.iter().position(|project| {
            project
                .shared_geometry
                .as_ref()
                .is_some_and(|edit| edit.parent == parent)
        }) {
            self.remove_inactive_shared_geometry(index);
        }
    }

    fn remove_inactive_shared_geometry(&mut self, index: usize) {
        let draft = self.projects.remove(index);
        self.control_bindings.retain(|_, id| *id != draft.local_id);
        if index < self.active {
            self.active -= 1;
        }
        let reindex = |(owner, command)| {
            (owner != index).then_some((owner - usize::from(owner > index), command))
        };
        self.active_tool = self.active_tool.and_then(reindex);
        self.last_model_tool = self.last_model_tool.and_then(reindex);
    }

    pub(super) fn close_applied_shared_geometry(&mut self) {
        let parent = self.current();
        let parent_id = parent.local_id;
        let parent_stamp = parent.session.stamp();
        if let Some(index) = self.projects.iter().position(|p| {
            p.shared_geometry.as_ref().is_some_and(|edit| {
                edit.parent == parent_id
                    && edit
                        .staged
                        .is_some_and(|stage| stage.source != parent_stamp)
            })
        }) {
            let edit = self.projects[index].shared_geometry.as_mut().unwrap();
            let definition = edit.definition;
            let staged = edit.staged.take().unwrap();
            let applied = symbols::read_definition(self.current().session.document(), definition)
                .ok()
                .filter(|value| value.pin().is_ok_and(|pin| pin == staged.pin));
            if let Some(value) = applied {
                let draft = &mut self.projects[index];
                if !draft.pending_edits() && draft.session.document() == &value.template {
                    self.remove_inactive_shared_geometry(index);
                } else if let Some(edit) = &mut draft.shared_geometry {
                    // More draft changes may have been made while the checked
                    // snapshot was waiting for Apply in the parent project.
                    edit.original_pin = staged.pin;
                }
            }
        }
    }
}

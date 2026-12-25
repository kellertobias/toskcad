use super::*;
use crate::storage::FileRequest;
use multicad_core::{commands::SessionStamp, symbols::SymbolPrepared};

#[cfg(test)]
mod tests;

impl Application {
    fn project_reference_document_ready(&self) -> bool {
        self.current().shared_geometry.is_none()
            && !self.current().pending_edits()
            && self.current().sketch.mesh_placement_ready()
    }

    pub(super) fn project_reference_target_ready(&self) -> bool {
        self.mode == Mode::Model && self.project_reference_document_ready()
    }

    pub(super) fn project_reference_from_library_ready(&self) -> bool {
        self.project_reference_document_ready() && !self.file_busy() && self.file_action.is_none()
    }

    pub(super) fn project_reference_picker_ready(&self) -> bool {
        self.mode == Mode::Model && self.project_reference_from_library_ready()
    }

    pub(super) fn place_project_from_library(&mut self, command: Command) -> Result<(), String> {
        if !self.project_reference_from_library_ready() {
            return Err("Finish the active edit before placing a project".into());
        }
        if self.mode != Mode::Model {
            self.invoke(Command::Mode(Mode::Model), &[], Channel::Ui)?;
        }
        self.invoke(command, &[], Channel::Ui)?;
        self.current_mut().sketch.close_symbol_browser();
        Ok(())
    }

    pub(super) fn open_project_reference_picker(
        &mut self,
        action: FileAction,
    ) -> Result<(), String> {
        if !self.project_reference_picker_ready() {
            return Err("Open Model and finish the active edit before placing a project".into());
        }
        self.file_action = Some(action);
        self.file_document = Some(self.current().local_id);
        self.file_path.clear();
        self.picker_started = false;
        self.replacement = None;
        self.message = if matches!(action, FileAction::IncludeFile(_)) {
            crate::localization::localized_format!(
                "Choose a ToskCAD project to copy into this document",
                "ToskCAD-Projekt zum Kopieren in dieses Dokument auswählen"
            )
        } else {
            crate::localization::localized_format!(
                "Choose a native ToskCAD project to place",
                "Ein natives ToskCAD-Projekt zum Platzieren auswählen"
            )
        };
        self.message_error = false;
        Ok(())
    }

    pub(super) fn begin_project_reference(
        &mut self,
        source: PathBuf,
        channel: Channel,
    ) -> Result<(), String> {
        self.file_action = None;
        self.file_document = None;
        if !self.project_reference_target_ready() {
            return Err("Open Model and finish the active edit before placing a project".into());
        }
        if !multicad_core::project_path::is_project_path(&source) {
            return Err("Choose a native ToskCAD .tcd project".into());
        }
        let project = self.current();
        let pending = PendingFile::ProjectReference {
            local: project.local_id,
            session: project.session.stamp(),
            resources: project.resources.clone(),
        };
        let request = FileRequest::PlaceProject {
            source,
            destination: project.path.clone(),
            session: project.session.preparation_snapshot(),
            actor: Actor::local(channel),
        };
        let id = self.storage.submit(request)?;
        self.pending_files.insert(id, pending);
        self.message = crate::localization::localized_format!(
            "Reading and checking native project geometry…",
            "Native Projektgeometrie wird gelesen und geprüft …",
        );
        self.message_error = false;
        Ok(())
    }

    pub(super) fn finish_project_reference(
        &mut self,
        local: EntityId,
        session: SessionStamp,
        resources: ProjectResources,
        result: Result<Box<SymbolPrepared>, String>,
    ) -> Result<(), String> {
        if !self.project_reference_target_ready() {
            return Err(
                "The receiving project changed while reading the file. Choose it again.".into(),
            );
        }
        let project = self.current_mut();
        if project.local_id != local
            || project.session.stamp() != session
            || project.resources != resources
        {
            return Err(
                "The receiving project changed while reading the file. Choose it again.".into(),
            );
        }
        let placement = result?;
        let [occurrence] = placement.instances.as_slice() else {
            return Err("A project reference must place one native occurrence".into());
        };
        let occurrence = *occurrence;
        let name = placement
            .prepared
            .document()
            .get(occurrence)
            .ok_or("The placed project occurrence is missing")?
            .name
            .clone();
        project
            .session
            .commit(placement.prepared)
            .map_err(|error| error.to_string())?;
        project.sketch.accept_project_reference(occurrence);
        self.message = crate::localization::localized_format!(
            "Placed {name} · use Move / Copy to position it",
            "{name} platziert · zum Positionieren Verschieben / Kopieren verwenden",
        );
        self.message_error = false;
        Ok(())
    }
}

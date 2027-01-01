use super::*;
use crate::storage::FileRequest;
use multicad_core::model::imports::MeshReference;

#[cfg(test)]
mod tests;

impl Application {
    pub(super) fn open_mesh_picker(&mut self) -> Result<(), String> {
        if self.current().pending_edits() || !self.current().sketch.mesh_placement_ready() {
            return Err("Finish the active tool before placing a mesh reference".into());
        }
        if self.file_busy() || self.file_action.is_some() {
            return Err("Complete the current file operation first".into());
        }
        self.file_action = Some(FileAction::PlaceMesh);
        self.file_document = Some(self.current().local_id);
        self.file_path.clear();
        self.picker_started = false;
        self.replacement = None;
        self.message = "Choose an STL, OBJ or 3MF file".into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn begin_mesh_import(&mut self, path: PathBuf) -> Result<(), String> {
        self.file_action = None;
        self.file_document = None;
        let project = self.current();
        if project.pending_edits() || !project.sketch.mesh_placement_ready() {
            return Err("Finish the active tool before placing a mesh reference".into());
        }
        let pending = PendingFile::Mesh {
            local: project.local_id,
            session: project.session.stamp(),
        };
        let id = self.storage.submit(FileRequest::ReadMesh(path))?;
        self.pending_files.insert(id, pending);
        self.message = "Reading mesh reference…".into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn finish_mesh_import(
        &mut self,
        local: EntityId,
        session: multicad_core::commands::SessionStamp,
        result: Result<MeshReference, String>,
    ) -> Result<(), String> {
        let project = self.current_mut();
        if project.local_id != local
            || project.session.stamp() != session
            || project.pending_edits()
        {
            return Err(
                "The document changed while reading the mesh. Choose the file again.".into(),
            );
        }
        let reference = result?;
        let name = std::path::Path::new(&reference.source_name)
            .file_stem()
            .and_then(|part| part.to_str())
            .unwrap_or(&reference.source_name)
            .trim();
        let name = if name.is_empty() {
            "Mesh reference"
        } else {
            name
        };
        project.sketch.begin_mesh_placement(
            &project.session,
            &project.resources,
            name.to_owned(),
            reference,
        )?;
        if self.mode != Mode::Model {
            self.mode = Mode::Model;
            self.tab = self
                .registry
                .workspace(Mode::Model)
                .tabs
                .iter()
                .position(|tab| tab.title == "Architecture")
                .unwrap_or(0);
        }
        self.message = "Drag the handles to place the mesh reference, then choose Apply".into();
        self.message_error = false;
        Ok(())
    }
}

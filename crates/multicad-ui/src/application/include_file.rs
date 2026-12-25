//! Include a snapshot as an editable group. Both file parsing and transaction
//! preparation run on the file worker, using the same snapshot throughout.
use super::*;
use crate::{
    controls,
    localization::text,
    storage::{FileRequest, IncludeRequest, IncludedFile},
};
use multicad_core::{commands::SessionStamp, document::Placement};
use multicad_precision::PortableMath as _;

pub(super) struct Target {
    local: EntityId,
    stamp: SessionStamp,
    resources: ProjectResources,
    channel: Channel,
}

pub(super) struct Draft {
    target: Target,
    source: Box<ProjectFile>,
    name: String,
    movable: bool,
    translation: [f64; 3],
    rotation: f64,
}

impl Draft {
    fn placement(&self) -> Placement {
        if !self.movable {
            return Placement::default();
        }
        let (sin, cos) = (self.rotation.to_radians() * 0.5).portable_sin_cos();
        Placement {
            translation_mm: self.translation,
            rotation_xyzw: [0., 0., sin, cos],
        }
    }

    fn show(&mut self, ui: &mut egui::Ui) -> (bool, bool) {
        ui.label(text(
            "Copy the contents into an editable group. The original file stays unchanged.",
        ));
        ui.add_space(8.);
        let name = ui.label(text("Group name"));
        ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY))
            .labelled_by(name.id);
        ui.add_space(8.);
        if self.movable {
            ui.label(text("Offset from the source position"));
            ui.columns(3, |columns| {
                for ((ui, axis), value) in columns
                    .iter_mut()
                    .zip(["X", "Y", "Z"])
                    .zip(&mut self.translation)
                {
                    ui.add_sized(
                        [ui.available_width(), 26.],
                        egui::DragValue::new(value)
                            .prefix(format!("{axis} "))
                            .suffix(" mm")
                            .speed(1.)
                            .range(-1e9..=1e9),
                    );
                }
            });
            ui.horizontal(|ui| {
                let label = ui.label(text("Rotate around Z"));
                ui.add(
                    egui::DragValue::new(&mut self.rotation)
                        .range(-360.0..=360.0)
                        .suffix("°"),
                )
                .labelled_by(label.id);
            });
            ui.small(text("Offsets move the whole assembly. Levels and drawings keep their local coordinates."));
        } else {
            ui.label(text(
                "These contents can only be included at their original coordinates.",
            ));
        }
        ui.add_space(12.);
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
            let accent = ui.visuals().selection.bg_fill;
            let include = controls::dialog_action(
                ui,
                text("Include copy"),
                "",
                width,
                !self.name.trim().is_empty(),
                Some(accent),
            )
            .clicked();
            let cancel =
                controls::dialog_action(ui, text("Cancel"), "Esc", width, true, None).clicked();
            (include, cancel)
        })
        .inner
    }
}

impl Application {
    pub(super) fn inspect_include(
        &mut self,
        path: PathBuf,
        channel: Channel,
    ) -> Result<(), String> {
        self.file_action = None;
        self.file_document = None;
        if !self.project_reference_target_ready()
            || !multicad_core::project_path::is_project_path(&path)
        {
            return Err("Finish the current edit and choose a native ToskCAD project".into());
        }
        let project = self.current();
        let target = Target {
            local: project.local_id,
            stamp: project.session.stamp(),
            resources: project.resources.clone(),
            channel,
        };
        let id = self.storage.submit(FileRequest::InspectInclude(path))?;
        self.pending_files
            .insert(id, PendingFile::Include(Box::new(target)));
        self.message = text("Reading the project to include…").into();
        self.message_error = false;
        Ok(())
    }

    fn validate_inclusion(&self, target: &Target) -> Result<(), String> {
        let project = self.current();
        if project.local_id != target.local
            || project.session.stamp() != target.stamp
            || project.resources != target.resources
            || !self.project_reference_target_ready()
        {
            return Err("The receiving project changed. Choose the file again.".into());
        }
        Ok(())
    }

    pub(super) fn begin_inclusion(
        &mut self,
        target: Target,
        (source, movable): (Box<ProjectFile>, bool),
    ) -> Result<(), String> {
        self.validate_inclusion(&target)?;
        if self.file_action.is_some() {
            return Err("Another file operation started. Choose the file again.".into());
        }
        if source.document.id() == self.current().session.document().id() {
            return Err("A project cannot include itself".into());
        }
        self.file_action = Some(FileAction::IncludeFile(target.channel));
        self.file_document = Some(target.local);
        self.include_draft = Some(Draft {
            target,
            name: source.document.name().to_owned(),
            source,
            movable,
            translation: [0.; 3],
            rotation: 0.,
        });
        self.message = text("Include file").into();
        Ok(())
    }

    pub(super) fn include_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = self.include_draft.as_mut() else {
            return;
        };
        let response = controls::modal(ctx, "include-file", "Include file", |ui| draft.show(ui));
        let (include, cancel) = response.inner;
        if !include && !cancel && !response.should_close() {
            return;
        }
        self.file_action = None;
        self.file_document = None;
        let draft = self.include_draft.take().unwrap();
        if !include {
            self.message = text("Cancelled").into();
            self.message_error = false;
        } else if let Err(error) = self.submit_inclusion(draft) {
            self.message = error;
            self.message_error = true;
        }
    }

    fn submit_inclusion(&mut self, draft: Draft) -> Result<(), String> {
        self.validate_inclusion(&draft.target)?;
        let request = IncludeRequest {
            placement: draft.placement(),
            session: self.current().session.preparation_snapshot(),
            resources: draft.target.resources.clone(),
            source: *draft.source,
            actor: Actor::local(draft.target.channel),
            name: draft.name,
        };
        let id = self
            .storage
            .submit(FileRequest::Include(Box::new(request)))?;
        self.pending_files
            .insert(id, PendingFile::Include(Box::new(draft.target)));
        self.message = text("Checking the editable copy…").into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn finish_inclusion(
        &mut self,
        target: Target,
        included: IncludedFile,
    ) -> Result<(), String> {
        self.validate_inclusion(&target)?;
        let project = self.current_mut();
        let name = included
            .prepared
            .document()
            .get(included.group)
            .filter(|entity| matches!(entity.data, EntityData::Group {}))
            .ok_or("Missing included group")?
            .name
            .clone();
        project
            .session
            .commit_with_resources(
                included.prepared,
                &mut project.resources,
                included.resources,
            )
            .map_err(|error| error.to_string())?;
        project.editor.reload(&project.session);
        project
            .sketch
            .accept_inclusion(project.session.document(), included.group);
        self.message = crate::localization::localized_format!(
            "Included {name} as an editable group · Undo removes the copy",
            "{name} als bearbeitbare Gruppe eingefügt · Rückgängig entfernt die Kopie"
        );
        self.message_error = false;
        Ok(())
    }
}

//! Hosts the STEP and KiCad import Inspector in the 3D workspace.
use super::*;
use crate::{
    mechanical_import::{
        MechanicalImport, MechanicalImportBackendRef, Outcome, SourceKind, Target,
    },
    viewport::{Scene, SceneFeed, VisibilityFilter},
};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct MechanicalPreview {
    current: Option<MechanicalImportView>,
    /// The same evaluated geometry in ordinary colors while the committed feed catches up.
    committed: Option<Arc<Scene>>,
    pub(super) fit_pending: bool,
}

struct MechanicalImportView {
    candidate: Arc<Scene>,
    context: Arc<Scene>,
    painted: Arc<Scene>,
    bounds: Option<[[f64; 3]; 2]>,
}

impl MechanicalPreview {
    pub(super) fn is_preview(&self, scene: &Arc<Scene>) -> bool {
        self.current
            .as_ref()
            .is_some_and(|view| Arc::ptr_eq(&view.painted, scene))
    }
    pub(super) fn is_handoff(&self, scene: &Arc<Scene>) -> bool {
        self.committed
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, scene))
    }
    pub(super) fn fit_bounds(&self) -> Option<[[f64; 3]; 2]> {
        self.fit_pending.then_some(self.current.as_ref()?.bounds)?
    }
}

impl SketchEditor {
    pub fn mechanical_import_active(&self) -> bool {
        self.mechanical.active()
    }
    pub fn mechanical_import(&mut self) -> &mut MechanicalImport {
        &mut self.mechanical
    }
    /// The import to update: the one owning the selected Parts, or the only
    /// import in the document.
    pub fn mechanical_update_target(
        &self,
        document: &Document,
    ) -> Result<(SourceKind, EntityId), String> {
        let selection = self
            .tree_selection
            .iter()
            .copied()
            .chain(self.solid.selected_ids());
        crate::mechanical_import::update_target(document, selection)
    }
    /// Starts reading a picked STEP or KiCad file; nothing changes until Apply.
    pub fn begin_mechanical_import(
        &mut self,
        backend: MechanicalImportBackendRef,
        kind: SourceKind,
        path: std::path::PathBuf,
        target: Target,
    ) -> Result<(), String> {
        if self.has_pending_edits() {
            return Err("Apply or discard pending edits before importing".into());
        }
        self.tool = None;
        self.clear_drawing_progress();
        self.mechanical.begin(backend, kind, path, target)?;
        self.mechanical_preview = MechanicalPreview {
            fit_pending: true,
            ..Default::default()
        };
        self.architecture.set_plan(false, &mut self.camera);
        self.fit_requested = false;
        self.show_inspector = true;
        self.message = crate::localization::localized_format!(
            "{} {} · review the preview, then Apply",
            "{} {} · Vorschau prüfen und dann übernehmen",
            if matches!(target, Target::Update(_)) {
                "Update"
            } else {
                "Import"
            },
            kind.label()
        );
        Ok(())
    }
    pub(super) fn mechanical_import_inspector(&mut self, ui: &mut egui::Ui, session: &mut Session) {
        let checked = self
            .mechanical
            .preview_scene(session)
            .map(|(scene, _)| scene.clone());
        let outcome = self.mechanical.show(ui, session);
        if matches!(outcome, Some(Outcome::Applied { .. })) {
            ui.ctx().request_repaint();
        }
        self.finish_mechanical(checked, outcome);
    }
    pub(crate) fn command_mechanical(
        &mut self,
        session: &mut Session,
        command: crate::registry::Command,
    ) -> Result<String, String> {
        use crate::registry::Command;
        let checked = self
            .mechanical
            .preview_scene(session)
            .map(|(scene, _)| scene.clone());
        let outcome = match command {
            Command::Apply => self.mechanical.apply(session)?,
            Command::Discard => {
                self.mechanical.cancel();
                Outcome::Cancelled
            }
            Command::Preview if self.mechanical.can_apply(session) => {
                return Ok("Import preview ready · Apply or discard".into());
            }
            Command::Preview => {
                return Err(self
                    .mechanical
                    .error()
                    .unwrap_or("Wait for a valid import preview")
                    .to_owned());
            }
            _ => return Err("Use preview, apply or discard".into()),
        };
        self.finish_mechanical(checked, Some(outcome));
        Ok(self.message.clone())
    }
    fn finish_mechanical(&mut self, checked: Option<Arc<Scene>>, outcome: Option<Outcome>) {
        match outcome {
            Some(Outcome::Applied { label, summary }) => {
                self.message = crate::localization::localized_format!(
                    "{label} · {summary} · Undo restores the previous document",
                    "{label} · {summary} · „Rückgängig“ stellt das vorherige Dokument wieder her"
                );
                if let Some(view) = self.mechanical_preview.current.take()
                    && checked.is_some_and(|checked| Arc::ptr_eq(&view.candidate, &checked))
                {
                    self.mechanical_preview.committed = Some(view.context);
                }
            }
            Some(Outcome::Cancelled) => {
                self.mechanical_preview = Default::default();
                self.message = "Import cancelled · document unchanged".into();
            }
            None => {
                if !self.mechanical.active()
                    && let Some(error) = self.mechanical.error()
                {
                    self.message = error.into();
                }
            }
        }
    }

    pub(super) fn mechanical_preview_scene(
        &mut self,
        session: &Session,
        feed: &SceneFeed,
    ) -> Result<Option<Arc<Scene>>, String> {
        if let Some((candidate, roots)) = self.mechanical.preview_scene(session)
            && !self.measurement.active()
        {
            if let Some(view) = &self.mechanical_preview.current
                && Arc::ptr_eq(candidate, &view.candidate)
            {
                return Ok(Some(view.painted.clone()));
            }
            self.mechanical_preview.current = None;
            let document = self.mechanical.preview_document(session).ok_or(
                "The pending import lost the checked document before displaying its geometry",
            )?;
            let context = VisibilityFilter::default().apply(
                candidate,
                document,
                candidate.stamp().revision,
            )?;
            let (painted, bounds) = context.import_presentation(roots);
            self.mechanical_preview.current = Some(MechanicalImportView {
                candidate: candidate.clone(),
                context,
                painted: painted.clone(),
                bounds,
            });
            return Ok(Some(painted));
        }
        self.mechanical_preview.current = None;
        let document = session.document().id();
        let revision = session.revision();
        if let Some(committed) = &self.mechanical_preview.committed
            && committed.stamp().document == document
            && committed.stamp().revision == revision
            && !feed.is_current(document, revision)
            && !self.measurement.active()
        {
            return Ok(Some(committed.clone()));
        }
        self.mechanical_preview.committed = None;
        Ok(None)
    }

    #[cfg(test)]
    pub(crate) fn mechanical_display_for_tests(&self) -> Option<&Arc<Scene>> {
        Some(&self.mechanical_preview.current.as_ref()?.painted)
    }
}

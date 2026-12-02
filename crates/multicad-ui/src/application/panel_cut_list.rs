use super::*;

impl Application {
    pub(super) fn panel_cut_list_entry(&self) -> Result<(), &'static str> {
        if self.mode != Mode::Model {
            return Err("Open Model to view the panel cut list");
        }
        if self.current().pending_edits() {
            return Err("Apply or discard the current edits before opening the cut list");
        }
        if !self.export_io_allowed() {
            return Err("Complete the current file operation first");
        }
        if !self.current().exchange.has_backend() {
            return Err("Native output service is not installed");
        }
        Ok(())
    }

    pub(super) fn open_panel_cut_list(
        &mut self,
        args: &[&str],
        channel: Channel,
    ) -> Result<(), String> {
        if !args.is_empty() {
            return Err("Cut list does not accept arguments".into());
        }
        self.panel_cut_list_entry()?;
        let project = self.current_mut();
        project
            .exchange
            .open_panel_cut_list(&project.session, channel)?;
        self.message = "Cut list".into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn panel_cut_list_dialog(&mut self, ctx: &egui::Context) {
        let ready = self.export_io_allowed();
        let can_export = self.file_picker.is_some();
        let mode = self.mode;
        let project = self.current_mut();
        if !project.exchange.panel_cut_list_open() {
            return;
        }
        if mode != Mode::Model {
            if ready {
                project.exchange.close_panel_cut_list();
            }
            return;
        }
        project
            .exchange
            .show_panel_cut_list(ctx, &project.session, ready, can_export);
        self.start_schedule_save();
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_harness::Harness;
    use super::*;
    use crate::exchange::ScheduleTestService;
    use multicad_core::schedules::{ScheduleKind, ScheduleSpec};
    use std::sync::Arc;

    #[test]
    fn wood_cut_list_opens_native_rows_without_changing_the_project_or_workspace() {
        let document = Document::new("Wall").unwrap();
        let mut h = Harness::new(document.clone());
        let backend = ScheduleTestService::default();
        let shared = backend.clone();
        h.app
            .set_export_backends(Arc::new(move || Box::new(shared.clone())))
            .unwrap();
        h.click_label("Wood");
        let tab = h.app.tab;
        h.click_label("Cut list");
        assert!(h.app.current().exchange.panel_cut_list_open());
        assert!(
            h.texts()
                .iter()
                .any(|label| label == "Building the current schedule…")
        );
        {
            let jobs = backend.jobs.lock().unwrap();
            assert_eq!(jobs.len(), 1);
            assert_eq!(jobs[0].3, ScheduleSpec::new(ScheduleKind::PanelCutList));
            assert!(jobs[0].4.is_none());
        }
        backend.answer(0);
        assert!(h.texts().iter().any(|label| label == "Leg"));
        h.key(egui::Key::Escape);
        assert!(!h.app.current().exchange.panel_cut_list_open());
        assert_eq!(h.app.mode, Mode::Model);
        assert_eq!(h.app.tab, tab);
        assert_eq!(h.app.current().session.document(), &document);
        assert_eq!(h.app.current().session.revision(), 0);
        assert_eq!(
            h.app.current().exchange.schedule_spec(),
            ScheduleSpec::new(ScheduleKind::Bom)
        );
    }
}

//! Drawings is an entry point to the existing native output service.
use super::*;
use multicad_core::exchange::PageRef;
impl Application {
    pub(super) fn drawing_pdf_entry(&self) -> Result<PageRef, String> {
        let project = self.current();
        if self.file_busy() || self.file_action.is_some() {
            return Err("Finish the current file operation before opening PDF export".into());
        }
        if let Some(reason) = project.exchange.drawing_pdf_open_blocker() {
            return Err(reason.into());
        }
        if project.editor.dirty() || project.sketch.has_pending_edits() {
            return Err(
                "Apply or cancel parameter/modeling edits before opening drawing PDF export".into(),
            );
        }
        if self.export_blocks(Command::Extension("drawing-pdf")) {
            return Err("Save or discard export-set edits first".into());
        }
        project.drawings.pdf_entry(&project.session)
    }
    fn open_drawing_pdf_request(&mut self, requested: Option<PageRef>) -> Result<(), String> {
        let page = self.drawing_pdf_entry()?;
        if requested.is_some_and(|requested| requested != page) {
            return Err("The selected drawing sheet changed. Open PDF export again.".into());
        }
        let p = self.current_mut();
        p.drawings.sync(&p.session)?;
        p.exchange.open_drawing_pdf(&p.session, page)?;
        if self.mode != Mode::Drawings {
            self.mode = Mode::Drawings;
            self.tab = self.workbench_tab(Mode::Drawings, Command::Extension("drawing-pdf"));
        }
        self.message = "Choose the PDF sheet scope and output location".into();
        self.message_error = false;
        Ok(())
    }
    pub(super) fn open_drawing_pdf(&mut self) -> Result<(), String> {
        self.open_drawing_pdf_request(None)
    }
    pub(super) fn handle_drawing_pdf_request(&mut self) {
        if let Some(page) = self.current_mut().drawings.take_pdf_request()
            && let Err(error) = self.open_drawing_pdf_request(Some(page))
        {
            self.message = error;
            self.message_error = true;
        }
    }
    pub(super) fn drawing_pdf_dialog(&mut self, ctx: &egui::Context) {
        let allow_io = self.export_io_allowed() && self.file_action.is_none() && !self.file_busy();
        let p = self.current_mut();
        let source_ready =
            p.drawings.pdf_source_ready() && !p.editor.dirty() && !p.sketch.has_pending_edits();
        p.exchange
            .show_drawing_pdf(ctx, &p.session, source_ready, allow_io);
        if let Some((message, error)) = p.exchange.take_notice() {
            self.message = message;
            self.message_error = error;
        }
        self.start_export_folder();
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_harness::Harness;
    use super::*;
    use crate::drawings::DrawingTool;
    struct Storage;
    impl DocumentStorage for Storage {
        fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
            panic!("PDF dialog must not save source")
        }
        fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
            Err("unused".into())
        }
    }
    fn frame(
        app: &mut Application,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400., 900.),
                )),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| app.show(ui),
        )
    }
    fn click(app: &mut Application, ctx: &egui::Context, label: &str) {
        let out = frame(app, ctx, vec![]);
        let bounds = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter_map(|(_, n)| (n.label() == Some(label)).then(|| n.bounds()).flatten())
            .max_by(|a, b| {
                ((a.x1 - a.x0) * (a.y1 - a.y0)).total_cmp(&((b.x1 - b.x0) * (b.y1 - b.y0)))
            })
            .unwrap_or_else(|| panic!("Missing {label}"));
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.) as f32,
            ((bounds.y0 + bounds.y1) / 2.) as f32,
        );
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(
                app,
                ctx,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
    }

    #[test]
    fn both_pdf_actions_follow_the_saved_sheet_at_ordinary_and_compact_widths() {
        use multicad_core::drawings;

        fn pdf_buttons(h: &mut Harness, reason: Option<&str>) -> Vec<egui::Pos2> {
            let mut out = h.render(vec![]);
            out.textures_delta.clear();
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let mut buttons = nodes
                .iter()
                .filter_map(|(_, node)| {
                    (node.label() == Some("Export as PDF")
                        && node.role() == egui::accesskit::Role::Button)
                        .then_some(node)
                })
                .map(|node| {
                    assert_eq!(node.is_disabled(), reason.is_some());
                    if let Some(reason) = reason {
                        assert_eq!(node.description(), Some(reason));
                    }
                    let b = node.bounds().unwrap();
                    egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32)
                })
                .collect::<Vec<_>>();
            assert_eq!(buttons.len(), 2);
            if let Some(reason) = reason {
                assert!(out.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text)
                    if text.galley.text() == reason && shape.clip_rect.contains_rect(text.visual_bounding_rect()))));
            }
            buttons.sort_by(|a, b| a.y.total_cmp(&b.y));
            out.drop_without_applying_deltas();
            buttons
        }

        let empty = Document::new("No PDF sources").unwrap();
        let mut sheetless = Session::new(empty.clone()).unwrap();
        let (book, prepared) = drawings::prepare_create(
            &sheetless,
            0,
            Actor::local(Channel::Ui),
            "Existing drawing",
            None,
        )
        .unwrap();
        sheetless.commit(prepared).unwrap();
        let sheet = drawings::Page::new("PDF-1");
        let page = sheet.id;
        let prepared = drawings::prepare(
            &sheetless,
            sheetless.revision(),
            Actor::local(Channel::Ui),
            book,
            drawings::PageAction::Add(sheet),
        )
        .unwrap();
        let selected_source = prepared.document().clone();

        let command = Command::Extension("drawing-pdf");
        for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
            for (document, reason, start) in [
                (
                    &empty,
                    "Create a drawing before exporting PDF.",
                    "No drawing pages",
                ),
                (
                    sheetless.document(),
                    "Add a sheet before exporting PDF.",
                    "This drawing has no pages",
                ),
            ] {
                let mut h = Harness::with_size(document.clone(), size);
                h.app
                    .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
                    .unwrap();
                assert!(!h.app.enabled(command));
                assert_eq!(h.app.invoke(command, &[], Channel::Ui).unwrap_err(), reason);
                let buttons = pdf_buttons(&mut h, Some(reason));
                let texts = h.texts();
                assert_eq!(texts.iter().filter(|text| *text == start).count(), 1);
                assert!(
                    !texts
                        .iter()
                        .any(|text| text == "Select a page or add a new page.")
                );
                if document == &empty {
                    assert_eq!(
                        texts.iter().filter(|text| *text == "New drawing").count(),
                        1
                    );
                }
                for button in buttons {
                    h.click_at(button);
                    assert!(!h.app.current().exchange.drawing_pdf_open());
                }
                assert_eq!(h.app.current().session.document(), document);
                assert_eq!(h.revision(), 0);
            }

            let mut h = Harness::with_size(selected_source.clone(), size);
            // The initial check must work before the Drawings editor has rendered or populated its cache.
            assert!(h.app.enabled(command));
            h.app
                .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
                .unwrap();
            for button in pdf_buttons(&mut h, None) {
                h.click_at(button);
                assert!(h.app.current().exchange.drawing_pdf_open());
                assert_eq!(
                    h.app.current().drawings.selected_page(),
                    Some(PageRef { book, page })
                );
                let texts = h.texts();
                for expected in [
                    "Current sheet",
                    "All sheets in this drawing",
                    "All project sheets",
                ] {
                    assert!(texts.iter().any(|text| text == expected));
                }
                assert!(
                    texts
                        .iter()
                        .any(|text| text.contains("Existing drawing / PDF-1"))
                );
                h.key(egui::Key::Escape);
                assert!(!h.app.current().exchange.drawing_pdf_open());
            }
            assert_eq!(h.app.current().session.document(), &selected_source);
            assert_eq!(h.revision(), 0);
            assert!(!h.app.current().session.can_undo());
        }
    }
    #[test]
    fn sidebar_opens_real_pdf_modal_and_escape_keeps_unapplied_drawing_content() {
        let mut app = Application::new(Box::new(Storage)).unwrap();
        app.pending_files.clear();
        app.invoke(Command::Drawing(DrawingTool::NewDocument), &[], Channel::Ui)
            .unwrap();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]).drop_without_applying_deltas();
        }
        click(&mut app, &ctx, "Export as PDF");
        assert!(
            app.current().exchange.drawing_pdf_open(),
            "opening release must not dismiss modal"
        );
        let out = frame(&mut app, &ctx, vec![]);
        let labels: Vec<_> = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter_map(|(_, n)| n.label())
            .collect();
        for expected in [
            "Current sheet",
            "All sheets in this drawing",
            "All project sheets",
            "Choose folder…",
            "Export PDF",
        ] {
            assert!(labels.contains(&expected), "Missing {expected}");
        }
        assert!(out.shapes.iter().any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.job.text == "Output location")));
        out.drop_without_applying_deltas();
        click(&mut app, &ctx, "Cancel");
        assert!(!app.current().exchange.drawing_pdf_open());
        app.invoke(Command::Drawing(DrawingTool::Text), &[], Channel::Ui)
            .unwrap();
        *app.current_mut().drawings.pending_note_text().unwrap() =
            "Retain this draft through PDF cancellation".into();
        app.current_mut().drawings.finish_placement().unwrap();
        let before = app.current().session.document().clone();
        app.open_drawing_pdf().unwrap();
        frame(&mut app, &ctx, vec![]).drop_without_applying_deltas();
        assert!(app.current().drawings.dirty());
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        )
        .drop_without_applying_deltas();
        assert!(!app.current().exchange.drawing_pdf_open());
        assert!(app.current().drawings.dirty());
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Drawing(DrawingTool::Apply), &[], Channel::Ui)
            .unwrap();
        let selected = app.current().drawings.selected_page().unwrap();
        let book =
            multicad_core::drawings::read(app.current().session.document(), selected.book).unwrap();
        assert_eq!(
            book.pages
                .iter()
                .find(|p| p.id == selected.page)
                .unwrap()
                .notes[0]
                .text,
            "Retain this draft through PDF cancellation"
        );
    }
}

//! Captured viewports and rendered images share the PNG picker and file job.
use super::*;
use crate::{preview_capture, storage::FileRequest};
use multicad_core::commands::SessionStamp;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) enum State {
    #[default]
    Idle,
    Capture {
        tag: EntityId,
        project: EntityId,
        source: SessionStamp,
        frame: Option<(egui::Rect, f32)>,
        deadline: Instant,
        destination: Option<PathBuf>,
    },
    Choose(egui::ColorImage),
}

impl State {
    pub(super) fn capturing(&self) -> bool {
        matches!(self, Self::Capture { .. })
    }

    pub(super) fn needs_frame(&self) -> bool {
        matches!(self, Self::Capture { frame: None, .. })
    }
}

impl Application {
    fn has_exportable_viewport(&self) -> bool {
        !self.welcome && self.mode == Mode::Model && self.current().sketch.viewport_png_available()
    }

    pub(super) fn viewport_png_available(&self) -> bool {
        self.has_exportable_viewport()
            && self.file_picker.is_some()
            && !self.file_busy()
            && self.file_action.is_none()
    }

    pub(super) fn begin_viewport_png(&mut self, args: &[&str]) -> Result<(), String> {
        if !args.is_empty() {
            return Err("Choose the PNG destination in the save dialog".into());
        }
        self.capture_to(None)
    }

    pub(super) fn capture_to(&mut self, destination: Option<PathBuf>) -> Result<(), String> {
        if !self.has_exportable_viewport() {
            return Err("Open a Model 3D viewport to export a PNG".into());
        }
        self.check_png_destination(destination.is_none())?;
        let current = self.current();
        self.viewport_png = State::Capture {
            tag: EntityId::new(),
            project: current.local_id,
            source: current.session.stamp(),
            frame: None,
            destination,
            deadline: Instant::now() + Duration::from_secs(3),
        };
        self.message = "Capturing the 3D viewport…".into();
        self.message_error = false;
        Ok(())
    }

    fn check_png_destination(&self, needs_picker: bool) -> Result<(), String> {
        if needs_picker && self.file_picker.is_none() {
            return Err("Native file dialogs are unavailable in this host".into());
        }
        if self.file_busy() || self.file_action.is_some() {
            return Err("Complete the current file operation first".into());
        }
        Ok(())
    }

    /// Save a completed render at its original resolution without a window capture.
    pub(crate) fn save_render_png(&mut self, image: egui::ColorImage) -> Result<(), String> {
        self.check_png_destination(true)?;
        let [w, h] = image.size;
        if w == 0
            || h == 0
            || w.max(h) > i32::MAX as usize
            || w.checked_mul(h) != Some(image.pixels.len())
        {
            return Err("Invalid render image dimensions".into());
        }
        self.choose_png(image, None)
    }

    fn choose_png(
        &mut self,
        image: egui::ColorImage,
        destination: Option<PathBuf>,
    ) -> Result<(), String> {
        self.viewport_png = State::Choose(image);
        if let Some(path) = destination {
            return self.write_viewport_png(path);
        }
        self.file_action = Some(FileAction::ViewportPng);
        self.file_document = Some(self.current().local_id);
        self.file_path.clear();
        self.picker_started = false;
        self.message = "Choose where to save the viewport PNG".into();
        self.message_error = false;
        Ok(())
    }

    pub(super) fn drive_viewport_png(&mut self, ctx: &egui::Context) {
        if matches!(self.viewport_png, State::Choose(_)) {
            if self.file_action != Some(FileAction::ViewportPng) {
                self.viewport_png = State::Idle;
            }
            return;
        }
        let State::Capture {
            tag,
            project,
            source,
            frame,
            deadline,
            destination,
        } = &self.viewport_png
        else {
            return;
        };
        let deadline = *deadline;
        let current = self.current();
        if !self.has_exportable_viewport()
            || current.local_id != *project
            || current.session.validate_stamp(source).is_err()
        {
            self.fail_viewport_png("The Model viewport changed during capture. Export it again.");
            return;
        }
        if let Some((rect, scale)) = *frame {
            if let Some(screenshot) = preview_capture::window_screenshot(ctx, *tag) {
                let destination = destination.clone();
                match preview_capture::crop(&screenshot, rect, scale)
                    .and_then(|image| self.choose_png(image, destination))
                {
                    Ok(()) => ctx.request_repaint(),
                    Err(error) => self.fail_viewport_png(error),
                }
                return;
            }
        } else if let Some(rect) = current.sketch.viewport_rect
            && crate::viewport::paint_export_frame(
                ctx,
                rect,
                current.session.document().id(),
                current.session.revision(),
            )
        {
            let tag = *tag;
            if let State::Capture { frame, .. } = &mut self.viewport_png {
                *frame = Some((rect, ctx.pixels_per_point()));
            }
            preview_capture::request_window_screenshot(ctx, tag);
        }
        if Instant::now() >= deadline {
            self.fail_viewport_png(
                "Could not capture the Model 3D viewport. Wait for it to draw and try again.",
            );
        } else {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }

    fn fail_viewport_png(&mut self, error: impl Into<String>) {
        self.viewport_png = State::Idle;
        self.message = error.into();
        self.message_error = true;
    }

    pub(super) fn write_viewport_png(&mut self, mut path: PathBuf) -> Result<(), String> {
        if path.extension().is_none() {
            path.set_extension("png");
        }
        if !path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
        {
            return Err("Choose a destination with a .png extension".into());
        }
        let State::Choose(image) = std::mem::take(&mut self.viewport_png) else {
            return Err("Capture the 3D viewport before exporting it".into());
        };
        let id = self.storage.submit(FileRequest::WriteViewportPng {
            path: path.clone(),
            image,
        })?;
        self.pending_files
            .insert(id, PendingFile::ViewportPng { path });
        self.message = "Writing the viewport PNG…".into();
        self.message_error = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        super::ui_harness::{Harness, SIZE},
        *,
    };
    use crate::file_picker::{FilePicker, Kind, Reply, Request as PickerRequest};
    use multicad_core::model::{self, PrimitiveParameters, PrimitiveRequest};
    use std::{
        io::BufReader,
        sync::{Arc, Mutex},
    };

    #[derive(Clone, Default)]
    struct Picker(Arc<Mutex<Vec<PickerRequest>>>);
    impl FilePicker for Picker {
        fn start(&mut self, request: PickerRequest) -> Result<(), String> {
            self.0.lock().unwrap().push(request);
            Ok(())
        }
        fn poll(&mut self) -> Option<Reply> {
            None
        }
    }

    fn fixture() -> (Harness, Picker) {
        let mut session = Session::new(Document::new("Viewport proof").unwrap()).unwrap();
        let primitive = PrimitiveRequest::new(
            "Stock",
            PrimitiveParameters::Box {
                size: [80., 60., 40.].map(model::length),
                frame: Default::default(),
            },
        );
        let prepared =
            model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &primitive).unwrap();
        session.commit(prepared.prepared).unwrap();
        let mut harness = Harness::new(session.document().clone());
        let picker = Picker::default();
        harness.app.set_file_picker(Box::new(picker.clone()));
        (harness, picker)
    }

    fn begin(h: &mut Harness) -> egui::UserData {
        h.app
            .invoke(Command::ExportViewportPng, &[], Channel::Ui)
            .unwrap();
        screenshot_request(h)
    }

    fn screenshot_request(h: &mut Harness) -> egui::UserData {
        let output = h.render(vec![]);
        let tag = output
            .viewport_output
            .values()
            .flat_map(|viewport| &viewport.commands)
            .find_map(|command| match command {
                egui::ViewportCommand::Screenshot(user_data) => Some(user_data.clone()),
                _ => None,
            })
            .expect("native window screenshot request");
        output.drop_without_applying_deltas();
        tag
    }

    fn inject(h: &mut Harness, tag: egui::UserData, image: egui::ColorImage) {
        h.frame(vec![egui::Event::Screenshot {
            viewport_id: egui::ViewportId::ROOT,
            user_data: tag,
            image: Arc::new(image),
        }]);
        h.frame(vec![]);
    }

    fn request(picker: &Picker) -> PickerRequest {
        let requests = picker.0.lock().unwrap();
        let request = requests.last().expect("PNG picker opened after capture");
        assert_eq!(request.kind, Kind::SaveViewportPng);
        assert_eq!(
            request.suggested_name.as_deref(),
            Some("Viewport proof.png")
        );
        request.clone()
    }

    #[test]
    fn render_png_uses_the_picker_and_saves_exact_pixels_without_a_model_capture() {
        let (mut h, picker) = fixture();
        h.app.mode = Mode::Export;
        let before = h.app.current().session.stamp();
        let pixels = vec![
            Color32::RED,
            Color32::TRANSPARENT,
            Color32::BLUE,
            Color32::GREEN,
        ];
        let image = egui::ColorImage::new([2, 2], pixels.clone());
        h.app.save_render_png(image.clone()).unwrap();
        assert!(!h.app.capture_pending());
        assert!(h.app.save_render_png(image).is_err());
        h.frame(vec![]);
        let request = request(&picker);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("render.png");
        h.app.accept_picker_reply(Reply {
            id: request.id,
            result: Ok(Some(path.clone())),
        });
        h.until("render PNG written", |app| {
            app.status().0.starts_with("Exported viewport PNG")
        });
        let mut reader = png::Decoder::new(BufReader::new(std::fs::File::open(path).unwrap()))
            .read_info()
            .unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut bytes).unwrap();
        assert_eq!([frame.width, frame.height], [2, 2]);
        assert_eq!(frame.color_type, png::ColorType::Rgba);
        assert_eq!(
            bytes,
            pixels
                .iter()
                .flat_map(Color32::to_srgba_unmultiplied)
                .collect::<Vec<_>>()
        );
        assert_eq!(h.app.current().session.stamp(), before);
    }

    #[test]
    fn command_writes_captured_png_to_typed_path_without_picker() {
        let (mut h, picker) = fixture();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("view  with spaces.png");
        h.app
            .submit_line(format!("viewport-png {}", path.display()));
        assert!(!h.app.message_error, "{}", h.app.message);
        let tag = screenshot_request(&mut h);
        inject(
            &mut h,
            tag,
            egui::ColorImage::filled([SIZE.x as usize, SIZE.y as usize], Color32::BLUE),
        );
        h.until("typed viewport export", |app| {
            app.status().0.starts_with("Exported viewport PNG")
        });
        assert!(path.is_file());
        assert!(picker.0.lock().unwrap().is_empty());
    }

    #[test]
    fn viewport_png_crops_the_active_split_pane_at_native_pixels_and_never_mutates_source() {
        let (mut h, picker) = fixture();
        let before = h.app.current().session.document().clone();
        let before_revision = h.app.current().session.revision();
        h.click_label("Viewport settings");
        h.click_label("Multi-view");
        h.frame(vec![]);
        let panes = h.app.current().sketch.viewport_panes_for_tests();
        assert_eq!(panes.len(), 4);
        let chosen = panes[2].1;
        h.click_at(chosen.center());
        h.frame(vec![]);
        assert_eq!(h.app.current().sketch.viewport_rect, Some(chosen));
        let tag = begin(&mut h);
        assert!(picker.0.lock().unwrap().is_empty());
        let mut window = egui::ColorImage::filled([SIZE.x as usize, SIZE.y as usize], Color32::RED);
        let [left, top, right, bottom] =
            [chosen.left(), chosen.top(), chosen.right(), chosen.bottom()]
                .map(|v| v.round() as usize);
        for row in top..bottom {
            let start = row * window.size[0];
            window.pixels[(start + left)..(start + right)].fill(Color32::GREEN);
        }
        inject(&mut h, tag, window);
        let request = request(&picker);
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("active pane");
        h.app.accept_picker_reply(Reply {
            id: request.id,
            result: Ok(Some(path.clone())),
        });
        h.until("the viewport PNG write", |app| {
            app.status().0.starts_with("Exported viewport PNG")
        });
        let mut reader = png::Decoder::new(BufReader::new(
            std::fs::File::open(path.with_extension("png")).unwrap(),
        ))
        .read_info()
        .unwrap();
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let frame = reader.next_frame(&mut bytes).unwrap();
        assert_eq!(
            [frame.width as usize, frame.height as usize],
            [right - left, bottom - top]
        );
        assert!(
            bytes
                .as_chunks::<3>()
                .0
                .iter()
                .all(|pixel| *pixel == [0, 255, 0])
        );
        assert_eq!(h.app.current().session.document(), &before);
        assert_eq!(h.app.current().session.revision(), before_revision);
        assert!(!h.app.current().session.can_undo());
    }

    #[test]
    fn viewport_png_refuses_architecture_plan_and_handles_cancel_and_write_errors() {
        let (mut h, picker) = fixture();
        let document = h.app.current().session.document().clone();
        h.click_label("Architecture");
        if !h.app.current().sketch.architecture_recall().plan {
            h.click_label("3D");
        }
        assert!(h.app.current().sketch.architecture_recall().plan);
        assert!(!h.app.enabled(Command::ExportViewportPng));
        assert!(
            h.app
                .invoke(Command::ExportViewportPng, &[], Channel::Ui)
                .unwrap_err()
                .contains("Model 3D viewport")
        );
        h.click_label("2D");
        h.frame(vec![]);
        assert!(h.app.enabled(Command::ExportViewportPng));
        let directory = tempfile::tempdir().unwrap();
        let size = [SIZE.x as usize, SIZE.y as usize];
        let tag = begin(&mut h);
        inject(&mut h, tag, egui::ColorImage::filled(size, Color32::BLUE));
        let cancelled = request(&picker);
        h.app.accept_picker_reply(Reply {
            id: cancelled.id,
            result: Ok(None),
        });
        h.frame(vec![]);
        assert!(h.app.status().0.contains("cancelled"));
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
        assert!(matches!(h.app.viewport_png, State::Idle));

        let tag = begin(&mut h);
        inject(
            &mut h,
            tag,
            egui::ColorImage::filled([1, 1], Color32::BLACK),
        );
        assert!(h.app.status().1);
        assert_eq!(
            picker.0.lock().unwrap().len(),
            1,
            "a failed capture must not open the picker"
        );

        let tag = begin(&mut h);
        inject(&mut h, tag, egui::ColorImage::filled(size, Color32::BLUE));
        let write = request(&picker);
        let missing = directory.path().join("missing").join("unwritable.png");
        h.app.accept_picker_reply(Reply {
            id: write.id,
            result: Ok(Some(missing)),
        });
        h.until("the viewport PNG write error", |app| {
            app.status().0.contains("Could not write viewport PNG")
        });
        assert!(h.app.status().1);
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
        assert_eq!(h.app.current().session.document(), &document);
        assert_eq!(h.app.current().session.revision(), 0);
    }
}

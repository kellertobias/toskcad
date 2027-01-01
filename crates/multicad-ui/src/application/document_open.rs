//! Command-line, drop and OS open requests use the ordinary File → Open route.
//! Projects, models and boards get tabs. DXFs are previewed one at a time.
use super::*;
use multicad_core::project_path::is_desktop_document;

/// Bounded so a flood of external requests cannot grow without limit.
const MAX_QUEUED: usize = 64;

impl Application {
    /// Only read formats supported by File → Open.
    pub fn request_open_documents(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            if !is_desktop_document(&path) {
                self.message = crate::localization::localized_format!(
                    "{} is not a ToskCAD project (.tcd or .multicad) or a DXF, STEP, 3MF, OBJ or KiCad PCB file",
                    "{} ist kein ToskCAD-Projekt (.tcd oder .multicad) und keine DXF-, STEP-, 3MF-, OBJ- oder KiCad-Platinendatei",
                    path.display()
                );
                self.message_error = true;
                continue;
            }
            if self.document_opens.len() >= MAX_QUEUED {
                self.message =
                    "Too many projects were requested at once; some were not opened".into();
                self.message_error = true;
                break;
            }
            if !self.document_opens.contains(&path)
                && !self
                    .dxf_preview
                    .as_ref()
                    .is_some_and(|viewer| viewer.path == path)
            {
                self.document_opens.push_back(path);
            }
        }
    }
    /// Start the next queued open when no file operation is running.
    pub(super) fn drive_document_opens(&mut self, ctx: &egui::Context) -> bool {
        #[cfg(all(target_os = "macos", not(test)))]
        self.request_open_documents(crate::native_window::take_opened_documents(ctx));
        ctx.input(|i| {
            self.request_open_documents(
                i.raw
                    .dropped_files
                    .iter()
                    .map(|file| file.path().to_path_buf()),
            )
        });
        if self.dxf_preview.is_some() || self.close_confirm {
            return false;
        }
        if self.document_opens.is_empty() || self.file_busy() || self.file_action.is_some() {
            return !self.document_opens.is_empty();
        }
        let path = self.document_opens.pop_front().expect("checked non-empty");
        if let Err(error) = self.load_path(path) {
            self.message = error;
            self.message_error = true;
        }
        !self.document_opens.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::*;
    use multicad_core::project_file::ContentHash;
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };
    #[derive(Clone, Default)]
    struct Opened(Arc<Mutex<Vec<PathBuf>>>);
    impl DocumentStorage for Opened {
        fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
            Ok(())
        }
        fn load(&mut self, _: &Path) -> Result<Document, String> {
            Err("No source".into())
        }
        fn open_project(&mut self, path: &Path) -> Result<LoadedProject, StorageError> {
            self.0.lock().unwrap().push(path.to_path_buf());
            Ok(LoadedProject {
                file: ProjectFile::new(
                    Document::new(path.file_stem().unwrap().to_str().unwrap()).unwrap(),
                )
                .unwrap(),
                stamp: Some(FileStamp {
                    manifest: ContentHash::of(path.as_os_str().as_encoded_bytes()),
                    length: 1,
                }),
                diagnostics: vec![],
            })
        }
    }
    fn settle(app: &mut Application) {
        for _ in 0..200 {
            app.drive_document_opens(&egui::Context::default());
            app.poll_files();
            if app.document_opens.is_empty() && !app.file_busy() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("external opens did not settle");
    }
    #[test]
    fn associated_tcd_and_legacy_files_open_in_order_without_renaming() {
        let storage = Opened::default();
        let mut app = Application::welcome(Box::new(storage.clone())).unwrap();
        app.request_open_documents([
            PathBuf::from("/private/tmp/assoc/Upper.TCD"),
            PathBuf::from("/private/tmp/assoc/legacy.multicad"),
            PathBuf::from("/private/tmp/assoc/new.tcd"),
            PathBuf::from("/private/tmp/assoc/new.tcd"),
        ]);
        settle(&mut app);
        assert_eq!(
            *storage.0.lock().unwrap(),
            vec![
                PathBuf::from("/private/tmp/assoc/Upper.TCD"),
                PathBuf::from("/private/tmp/assoc/legacy.multicad"),
                PathBuf::from("/private/tmp/assoc/new.tcd"),
            ]
        );
        assert!(!app.welcome);
        let paths: Vec<_> = app.projects.iter().filter_map(|p| p.path.clone()).collect();
        assert_eq!(paths.len(), 3);
        assert!(paths.contains(&PathBuf::from("/private/tmp/assoc/legacy.multicad")));
        // Asking again for an open project activates it instead of reading it twice.
        app.request_open_documents([PathBuf::from("/private/tmp/assoc/legacy.multicad")]);
        settle(&mut app);
        assert_eq!(storage.0.lock().unwrap().len(), 3);
        assert_eq!(
            app.current().path.as_deref(),
            Some(Path::new("/private/tmp/assoc/legacy.multicad"))
        );
    }
    #[test]
    fn desktop_step_and_three_mf_open_in_fitted_tabs_without_placement_or_source_writes() {
        use super::super::ui_harness::Harness;
        use crate::mechanical_import::tests::{backend, boxes};
        use multicad_core::exchange::LengthUnit;
        use multicad_model::export::mesh::{BuildItem, MeshObject, three_mf};
        let dir = tempfile::tempdir().unwrap();
        let step = dir.path().join("Far bracket.StP");
        boxes(&step, &[([20., 10., 4.], [3200., 4100., 0.])]);
        let mesh = dir.path().join("Metric build.3MF");
        let part = MeshObject {
            name: "Wedge".into(),
            vertices: vec![[0., 0., 0.], [20., 0., 0.], [0., 10., 0.], [0., 0., 30.]],
            triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
        };
        let build = BuildItem {
            object: 0,
            rotation: [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]],
            translation_mm: [80., 40., 0.],
        };
        std::fs::write(
            &mesh,
            three_mf(&[part], &[build], LengthUnit::Centimeter).unwrap(),
        )
        .unwrap();
        let obj = dir.path().join("Plate.OBJ");
        std::fs::write(
            &obj,
            "# units: cm\nv 0 0 0\nv 3 0 0\nv 3 2 0\nv 0 2 0\nf -4 -3 -2 -1\n",
        )
        .unwrap();
        let mut h = Harness::new(Document::new("Unrelated edits").unwrap());
        h.app.set_mechanical_import_backend(backend());
        let original = h.app.current().session.document().clone();
        for (path, expected) in [
            (&step, [[3200., 4100., 0.], [3220., 4110., 4.]]),
            (&obj, [[0., 0., 0.], [30., 20., 0.]]),
            (&mesh, [[70., 40., 0.], [80., 60., 30.]]),
        ] {
            let bytes = std::fs::read(path).unwrap();
            if path == &step {
                h.app.request_open_documents([path.clone()]);
            } else {
                h.app
                    .dispatch_file_path(FileAction::Open, path.clone(), Channel::Ui)
                    .unwrap();
            }
            h.until("opened model scene", |app| {
                let p = app.current();
                app.message_error
                    || (p.imported_from.as_ref() == Some(path)
                        && p.scene.is_current(p.session.document().id(), 0))
            });
            assert!(!h.app.message_error, "{}", h.app.message);
            h.frame(vec![]);
            h.frame(vec![]);
            assert_eq!(h.app.mode(), Mode::Model);
            let p = h.app.current();
            assert!(!p.dirty() && p.path.is_none() && p.file_stamp.is_none());
            assert!(!p.sketch.model_active());
            let scene = p.scene.visible().unwrap();
            assert_eq!(scene.instances().len(), 1);
            let bounds = scene
                .native_instance_bounds(scene.instances()[0].id)
                .unwrap();
            let rect = p.sketch.viewport_rect.unwrap();
            for (pt, want) in bounds.into_iter().zip(expected) {
                assert!(
                    pt.iter().zip(want).all(|(v, w)| (*v - w).abs() < 1e-5),
                    "{bounds:?}"
                );
                let [x, y, _] = p.sketch.camera.project(pt.map(|v| v as f32), rect);
                assert!(
                    rect.contains(egui::pos2(x, y)),
                    "model opened off screen: {x} {y}"
                );
            }
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
        h.app.request_open_documents([step.clone()]);
        h.frame(vec![]);
        assert_eq!(h.app.projects.len(), 4);
        assert_eq!(h.app.current().imported_from, Some(step));
        assert_eq!(h.app.projects[0].session.document(), &original);
    }

    #[test]
    fn dropped_kicad_board_includes_rotated_step_and_back_envelope() {
        use super::super::ui_harness::Harness;
        use crate::mechanical_import::tests::{backend, boxes};
        use multicad_core::model::imports;
        #[derive(Debug)]
        struct DropFile(PathBuf);
        impl egui::DroppedFile for DropFile {
            fn path(&self) -> &Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                panic!("must read on worker")
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Main.kicad_pcb");
        boxes(
            &dir.path().join("housing.step"),
            &[([20., 10., 4.], [0.; 3])],
        );
        let source = r#"(kicad_pcb (version 20240108)(general (thickness 1.6))
(gr_rect(start 0 0)(end 80 50)(layer "Edge.Cuts"))
(footprint "Housing" (layer "F.Cu")(at 20 20)(property "Reference" "U1")
(model "housing.step" (offset(xyz 0 0 10))(rotate(xyz 90 0 0))))
(footprint "Header" (layer "B.Cu")(at 60 14)(property "Reference" "J1")
(fp_rect(start -3 -2)(end 3 2)(layer "B.CrtYd"))
(pad "1" thru_hole circle (at 0 0)(size 2 2)(drill 1))))"#;
        std::fs::write(&path, source).unwrap();
        let mut h = Harness::new(Document::new("Keep").unwrap());
        h.app.set_mechanical_import_backend(backend());
        h.ctx
            .run_ui(
                egui::RawInput {
                    dropped_files: vec![std::sync::Arc::new(DropFile(path.clone()))],
                    ..Default::default()
                },
                |ui| h.app.show(ui),
            )
            .drop_without_applying_deltas();
        h.until("PCB and components", |app| {
            let p = app.current();
            app.message_error
                || (p.imported_from.as_ref() == Some(&path)
                    && p.scene.is_current(p.session.document().id(), 0))
        });
        assert!(!h.app.message_error, "{}", h.app.message);
        assert_eq!(h.app.mode(), Mode::Model);
        let p = h.app.current();
        let doc = p.session.document();
        let board = imports::read_board(doc, imports::boards(doc).next().unwrap().id).unwrap();
        assert_eq!(board.holes.len(), 1);
        let scene = p.scene.visible().unwrap();
        assert_eq!(scene.instances().len(), 3);
        assert_eq!(imports::components(doc).count(), 2);
        for feature in imports::components(doc) {
            let c = imports::read_component(doc, feature.id).unwrap();
            let bounds = scene.native_instance_bounds(c.output.body).unwrap();
            if c.footprint.reference == "U1" {
                assert!(c.model.is_some());
                let expected = [[20., -20., 1.6], [40., -16., 11.6]];
                assert!(
                    bounds
                        .iter()
                        .flatten()
                        .zip(expected.into_iter().flatten())
                        .all(|(v, w)| (v - w).abs() < 1e-5),
                    "{bounds:?}"
                );
            } else {
                assert!(c.model.is_none());
                assert!((bounds[0][2] + 5.).abs() < 1e-6 && bounds[1][2].abs() < 1e-6);
            }
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    }
    #[test]
    fn invalid_external_models_do_not_replace_the_current_document() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Application::welcome(Box::new(Opened::default())).unwrap();
        app.set_mechanical_import_backend(crate::mechanical_import::tests::backend());
        for name in ["broken.step", "broken.3mf"] {
            let path = dir.path().join(name);
            std::fs::write(&path, b"invalid").unwrap();
            app.request_open_documents([path]);
            settle(&mut app);
            assert!(
                app.message_error && app.message.contains(name),
                "{}",
                app.message
            );
            assert!(app.welcome && app.projects.len() == 1);
        }
    }

    #[test]
    fn unsupported_files_are_refused_visibly_and_never_read() {
        let storage = Opened::default();
        let mut app = Application::welcome(Box::new(storage.clone())).unwrap();
        app.request_open_documents([PathBuf::from("/private/tmp/assoc/board.dwg")]);
        settle(&mut app);
        assert!(storage.0.lock().unwrap().is_empty());
        assert!(app.message_error && app.message.contains(".tcd"));
    }
}

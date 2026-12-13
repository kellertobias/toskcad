//! Global Import commands: STEP files and KiCad boards through the native
//! file dialog, read and checked off the window thread, and applied from the
//! Inspector as one undoable transaction.
use super::*;
use crate::mechanical_import::{MechanicalImportBackendRef, SourceKind, Target};

pub(super) const IMPORT_STEP: &str = "import-step";
pub(super) const IMPORT_KICAD: &str = "import-kicad";
pub(super) const IMPORT_UPDATE: &str = "import-update";

pub(super) fn status_after_frame(
    project: &mut Project,
    was_active: bool,
    was_ready: bool,
) -> Option<(String, bool)> {
    if !was_active {
        return None;
    }
    let import = project.sketch.mechanical_import();
    if let Some(error) = import.error() {
        return Some((error.to_owned(), true));
    }
    if !import.active() {
        return Some((
            crate::localization::text("Import cancelled · document unchanged").into(),
            false,
        ));
    }
    let ready = import.can_apply(&project.session);
    (ready != was_ready).then(|| {
        let text = if ready {
            crate::localization::localized_format!(
                "Import preview ready · Apply to keep",
                "Importvorschau bereit · Mit Übernehmen speichern"
            )
        } else {
            crate::localization::localized_format!(
                "Review the updated import options in the inspector",
                "Geänderte Importoptionen im Inspektor prüfen"
            )
        };
        (text, false)
    })
}

impl Application {
    /// The composition root supplies the native STEP/KiCad reader; without it
    /// the import commands stay disabled.
    pub fn set_mechanical_import_backend(&mut self, backend: MechanicalImportBackendRef) {
        self.mechanical_imports = Some(backend);
    }
    pub(super) fn mechanical_import_enabled(&self, id: &str) -> bool {
        let p = self.current();
        self.mechanical_imports.is_some()
            && !p.pending_edits()
            && !self.file_busy()
            && self.file_action.is_none()
            && (id != IMPORT_UPDATE
                || p.sketch
                    .mechanical_update_target(p.session.document())
                    .is_ok())
    }
    /// Opens the native dialog for a first import or an update.
    pub(super) fn request_mechanical_import(&mut self, id: &str) -> Result<(), String> {
        if self.mechanical_imports.is_none() {
            return Err("STEP and KiCad import is unavailable in this host".into());
        }
        if self.current().pending_edits() {
            return Err("Apply or discard pending edits before importing".into());
        }
        if self.file_busy() || self.file_action.is_some() {
            return Err("Complete the current file operation first".into());
        }
        let (kind, target) = match id {
            IMPORT_STEP => (SourceKind::Step, None),
            IMPORT_KICAD => (SourceKind::Kicad, None),
            _ => {
                let p = self.current();
                let (kind, target) = p.sketch.mechanical_update_target(p.session.document())?;
                (kind, Some(target))
            }
        };
        self.file_action = Some(FileAction::Mechanical(kind, target));
        self.file_document = Some(self.current().local_id);
        self.file_path.clear();
        self.picker_started = false;
        self.replacement = None;
        self.message = crate::localization::localized_format!(
            "Choose a {} file",
            "Eine {}-Datei auswählen",
            match kind {
                SourceKind::Step => "STEP (.step, .stp)",
                SourceKind::Kicad => "KiCad board (.kicad_pcb)",
            }
        );
        self.message_error = false;
        Ok(())
    }
    pub(super) fn begin_mechanical_import(
        &mut self,
        kind: SourceKind,
        target: Option<EntityId>,
        path: PathBuf,
    ) -> Result<(), String> {
        self.file_action = None;
        self.file_document = None;
        let backend = self
            .mechanical_imports
            .clone()
            .ok_or("STEP and KiCad import is unavailable in this host")?;
        let target = target.map_or(Target::New, Target::Update);
        self.current_mut()
            .sketch
            .begin_mechanical_import(backend, kind, path, target)?;
        self.mode = Mode::Model;
        self.message = crate::localization::localized_format!(
            "Reading the {} file…",
            "{}-Datei wird gelesen…",
            kind.label()
        );
        self.message_error = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::ui_harness::Harness;
    use super::*;
    use crate::{
        camera::Camera,
        file_picker::{FilePicker, Kind, Reply, Request as PickerRequest},
        mechanical_import::{
            Report,
            tests::{Scratch, assert_member, backend, boxes, embedded, fixture, settle},
        },
        viewport::Scene,
    };
    use multicad_core::model::{self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest};
    use std::sync::{Arc, Mutex};
    struct Storage;
    impl DocumentStorage for Storage {
        fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
            panic!("imports must not write the project");
        }
        fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
            Err("unused".into())
        }
    }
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
    type Requests = Arc<Mutex<Vec<PickerRequest>>>;
    fn picker_for(app: &mut Application) -> Requests {
        let requests = Arc::new(Mutex::new(Vec::new()));
        app.set_file_picker(Box::new(Picker(requests.clone())));
        requests
    }
    fn app() -> (Application, Requests) {
        let mut app = Application::new(Box::new(Storage)).unwrap();
        app.pending_files.clear();
        let requests = picker_for(&mut app);
        (app, requests)
    }
    /// Run a command through the picker and answer with `path`.
    fn pick(
        app: &mut Application,
        requests: &Requests,
        id: &'static str,
        path: Option<PathBuf>,
    ) -> PickerRequest {
        app.invoke(Command::Extension(id), &[], Channel::Ui)
            .unwrap();
        app.start_native_picker().unwrap();
        let request = requests.lock().unwrap().last().unwrap().clone();
        app.accept_picker_reply(Reply {
            id: request.id,
            result: Ok(path),
        });
        request
    }
    fn wait(app: &mut Application) {
        let p = app.current_mut();
        settle(p.sketch.mechanical_import(), &p.session);
    }
    fn apply(app: &mut Application) {
        let p = app.current_mut();
        let import = p.sketch.mechanical_import();
        assert!(import.can_apply(&p.session), "{:?}", import.checked());
        import.apply(&mut p.session).unwrap();
    }

    fn model_window(document: Document) -> (Harness, Requests) {
        let mut h = Harness::with_size(document, egui::vec2(1440., 1050.));
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.app.set_mechanical_import_backend(backend());
        let requests = picker_for(&mut h.app);
        (h, requests)
    }

    fn pending_geometry(h: &mut Harness) -> (Arc<Scene>, Vec<EntityId>) {
        h.until("the checked import in the Model viewport", |app| {
            app.current()
                .sketch
                .mechanical_display_for_tests()
                .is_some()
        });
        h.frame(vec![]);
        let painted = crate::viewport::painted_scene(&h.ctx).unwrap();
        let p = h.app.current_mut();
        let (_, imported) = p
            .sketch
            .mechanical_import()
            .preview_scene(&p.session)
            .unwrap();
        let imported = imported.to_vec();
        let display = p.sketch.mechanical_display_for_tests().unwrap().clone();
        assert!(
            Arc::ptr_eq(&painted, &display),
            "the Model viewport paints the pending scene"
        );
        assert!(!imported.is_empty());
        assert!(imported.iter().all(|&id| display.displays_instance(id)));
        (display, imported)
    }

    fn assert_framed(scene: &Scene, camera: Camera, rect: egui::Rect) {
        let [min, max] = scene.world_bounds().unwrap();
        for corner in 0..8 {
            let point = std::array::from_fn(|i| {
                (if corner & (1 << i) == 0 {
                    min[i]
                } else {
                    max[i]
                }) as f32
            });
            let [x, y, _] = camera.project(point, rect);
            assert!(
                rect.contains(egui::pos2(x, y)),
                "preview must frame {point:?}"
            );
        }
    }

    fn orbit(h: &mut Harness) -> Camera {
        let sketch = &h.app.current().sketch;
        let original = sketch.camera;
        let start = sketch.viewport_rect.unwrap().center();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        h.frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
        h.frame(vec![egui::Event::PointerMoved(start + egui::vec2(15., 8.))]);
        let end = start + egui::vec2(37., 20.);
        h.frame(vec![egui::Event::PointerMoved(end)]);
        h.frame(vec![button(end, false)]);
        let orbited = h.app.current().sketch.camera;
        assert_ne!(
            orbited.basis(),
            original.basis(),
            "the pending model can orbit"
        );
        orbited
    }

    fn apply_from_inspector(h: &mut Harness) -> Arc<Scene> {
        let revision = h.revision() + 1;
        h.click_label("Apply");
        h.until("the committed import's native model", |app| {
            let p = app.current();
            p.session.revision() == revision
                && p.scene.is_current(p.session.document().id(), revision)
        });
        let p = h.app.current();
        assert!(!p.sketch.mechanical_import_active());
        assert!(p.sketch.mechanical_display_for_tests().is_none());
        assert!(p.session.can_undo());
        p.scene.visible().unwrap().clone()
    }

    fn assert_geometry_matches(preview: &Scene, applied: &Scene, ids: &[EntityId]) {
        for &id in ids {
            let instance = |scene: &Scene| {
                scene
                    .instances()
                    .iter()
                    .find(|instance| instance.id == id)
                    .unwrap()
                    .clone()
            };
            let before = instance(preview);
            let after = instance(applied);
            assert_eq!(before.transform, after.transform);
            assert_ne!(before.color, after.color, "only the pending body is tinted");
            let before = &preview.geometries()[&before.geometry];
            let after = &applied.geometries()[&after.geometry];
            assert_eq!(before.vertices(), after.vertices());
            assert_eq!(before.indices(), after.indices());
        }
    }

    #[test]
    fn global_import_routes_keep_registered_native_readers_without_an_import_workbench() {
        let registry = crate::registry::Registry::default();
        assert!(
            !registry
                .workspace(Mode::Model)
                .tabs
                .iter()
                .any(|tab| tab.title == "Import")
        );
        for id in [IMPORT_STEP, IMPORT_KICAD, IMPORT_UPDATE] {
            assert_eq!(registry.tool(id).unwrap().action, Command::Extension(id));
        }
        let (mut app, _) = app();
        assert!(!app.enabled(Command::Extension(IMPORT_STEP)), "no reader");
        assert!(
            app.invoke(Command::Extension(IMPORT_STEP), &[], Channel::Ui)
                .is_err()
        );
        app.set_mechanical_import_backend(backend());
        assert!(app.enabled(Command::Extension(IMPORT_STEP)));
        assert!(app.enabled(Command::Extension(IMPORT_KICAD)));
        assert!(
            !app.enabled(Command::Extension(IMPORT_UPDATE)),
            "nothing to update yet"
        );
    }

    #[test]
    fn command_step_import_checks_native_geometry_before_apply_or_discard() {
        let dir = Scratch::new();
        let path = dir.0.join("Bracket  1.step");
        boxes(&path, &[([10., 20., 30.], [0.; 3])]);
        let (mut h, requests) = model_window(Document::new("STEP command").unwrap());
        for action in ["discard", "apply"] {
            h.app.submit_line(format!("import-step {}", path.display()));
            assert!(!h.app.message_error, "{}", h.app.message);
            pending_geometry(&mut h);
            h.app.submit_line("preview".into());
            assert!(!h.app.message_error, "{}", h.app.message);
            assert_eq!(h.revision(), 0);
            h.app.submit_line(action.into());
            assert!(!h.app.message_error, "{}", h.app.message);
            assert!(!h.app.current().sketch.mechanical_import_active());
            h.frame(vec![]);
        }
        assert_eq!(h.revision(), 1);
        assert!(requests.lock().unwrap().is_empty());
        assert_eq!(
            h.app
                .current()
                .session
                .activity()
                .last()
                .unwrap()
                .actor
                .channel,
            Channel::CommandLine
        );
    }
    #[test]
    fn step_import_through_the_native_dialog_previews_then_applies_once() {
        let dir = Scratch::new();
        let path = dir.0.join("bracket.step");
        boxes(
            &path,
            &[
                ([10., 20., 30.], [2000., 0., 0.]),
                ([5., 5., 5.], [2100., 0., 0.]),
            ],
        );
        let source = Document::new("STEP preview in an empty model").unwrap();
        let (mut h, requests) = model_window(source.clone());
        let cancelled = pick(&mut h.app, &requests, IMPORT_STEP, None);
        assert_eq!(cancelled.kind, Kind::ImportStep);
        assert!(!h.app.current().sketch.mechanical_import_active());
        assert!(!h.app.message_error && h.app.message.contains("unchanged"));
        pick(&mut h.app, &requests, IMPORT_STEP, Some(path));
        assert!(!h.app.message_error, "{}", h.app.message);
        assert_eq!(h.app.mode, Mode::Model);
        assert!(h.app.current().sketch.mechanical_import_active());
        assert!(
            !h.app.enabled(Command::Extension(IMPORT_KICAD)),
            "an open import blocks another"
        );
        let (preview, imported) = pending_geometry(&mut h);
        let p = h.app.current();
        assert_eq!(p.session.document(), &source);
        assert_eq!(p.session.revision(), 0);
        assert!(p.scene.visible().unwrap().instances().is_empty());
        assert_framed(&preview, p.sketch.camera, p.sketch.viewport_rect.unwrap());
        let orbited = orbit(&mut h);
        h.frame(vec![]);
        assert_eq!(
            h.app.current().sketch.camera,
            orbited,
            "preview does not refit after orbit"
        );
        let applied = apply_from_inspector(&mut h);
        assert_geometry_matches(&preview, &applied, &imported);
        assert_eq!(h.revision(), 1);
        // One Part per STEP file, holding both of the file's solids.
        let document = h.app.current().session.document();
        assert_eq!(
            multicad_core::model::imports::step_bodies(document).count(),
            1
        );
        let source = multicad_core::model::imports::step_sources(document)
            .next()
            .unwrap()
            .id;
        let stored = multicad_core::model::imports::read_step_source(document, source).unwrap();
        let [solid] = stored.solids.as_slice() else {
            panic!("one stored solid per file")
        };
        let part = embedded(&solid.brep);
        assert_eq!(part.solid_count().unwrap(), 2);
        assert_member(&part, [2000., 0., 0.], [10., 20., 30.], true);
        assert_member(&part, [2100., 0., 0.], [5., 5., 5.], true);
    }

    #[test]
    fn kicad_component_checkbox_updates_the_painted_board_before_apply() {
        let dir = Scratch::new();
        let corpus = PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../multicad-app/tests/fixtures/exchange/corpus"
        ));
        let board = dir.0.join("board-with-part.kicad_pcb");
        std::fs::copy(
            corpus.join("kicad-boards/board-with-part.kicad_pcb"),
            &board,
        )
        .unwrap();
        std::fs::copy(
            corpus.join("occt-cylinder.step"),
            dir.0.join("occt-cylinder.step"),
        )
        .unwrap();
        let session = Document::new("KiCad preview").unwrap();
        let (mut h, requests) = model_window(session.clone());
        assert_eq!(
            pick(&mut h.app, &requests, IMPORT_KICAD, Some(board)).kind,
            Kind::ImportKicad
        );
        let (with_component, imported_before) = pending_geometry(&mut h);
        assert_eq!(imported_before.len(), 2, "board and linked part");
        let p = h.app.current_mut();
        assert!(matches!(p.sketch.mechanical_import().report(),
            Some(Report::KicadNew { components, .. }) if components == &[("U1".to_owned(), true)]));
        let orbited = orbit(&mut h);
        h.click_nth_checkbox("U1 · ", 0);
        let (board_only, imported_after) = pending_geometry(&mut h);
        assert_eq!(imported_after.len(), 1);
        assert_eq!(board_only.instances().len(), 1);
        assert_eq!(with_component.instances().len(), 2);
        let [min, max] = board_only.instance_bounds(imported_after[0]).unwrap();
        for (axis, extent) in [60., 40., 1.6].into_iter().enumerate() {
            assert!((max[axis] - min[axis] - extent).abs() < 1e-6);
        }
        assert!(
            imported_before
                .iter()
                .any(|&id| with_component.instance_bounds(id) == Some([min, max]))
        );
        assert_eq!(
            h.app.current().sketch.camera,
            orbited,
            "option changes keep the user's view"
        );
        assert_eq!(h.app.current().session.document(), &session);
        let applied = apply_from_inspector(&mut h);
        assert_geometry_matches(&board_only, &applied, &imported_after);
        let p = h.app.current();
        assert_eq!(model::imports::boards(p.session.document()).count(), 1);
        assert_eq!(model::imports::components(p.session.document()).count(), 0);
    }

    #[test]
    fn cancel_and_an_invalid_next_file_keep_only_the_existing_model() {
        let mut session = Session::new(Document::new("Existing model").unwrap()).unwrap();
        let stock = PrimitiveRequest::new(
            "Existing stock",
            PrimitiveParameters::Box {
                size: [45., 30., 10.].map(model::length),
                frame: PrimitiveFrame::default(),
            },
        );
        let prepared =
            model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &stock).unwrap();
        session.commit(prepared.prepared).unwrap();
        let source = session.document().clone();
        let (mut h, requests) = model_window(source.clone());
        let canonical = h.app.current().scene.visible().unwrap().clone();
        assert_eq!(canonical.instances().len(), 1);
        let dir = Scratch::new();
        let path = dir.0.join("pending.step");
        boxes(&path, &[([20., 5., 8.], [65., 16., 0.])]);
        pick(&mut h.app, &requests, IMPORT_STEP, Some(path));
        let (preview, imported) = pending_geometry(&mut h);
        assert_eq!(
            h.app.status(),
            ("Import preview ready · Apply to keep", false)
        );
        assert_eq!(preview.instances().len(), 2);
        let existing = preview
            .instances()
            .iter()
            .find(|instance| instance.id == stock.body)
            .unwrap();
        assert_eq!(existing.color, canonical.instances()[0].color);
        assert_eq!(
            preview.instance_bounds(stock.body),
            canonical.instance_bounds(stock.body)
        );
        let pending = preview
            .instances()
            .iter()
            .find(|instance| instance.id == imported[0])
            .unwrap();
        assert_ne!(
            pending.color, existing.color,
            "pending geometry is distinguished"
        );
        assert_eq!(h.app.current().session.document(), &source);
        h.click_label("Cancel");
        h.frame(vec![]);
        assert!(
            h.app
                .current()
                .sketch
                .mechanical_display_for_tests()
                .is_none()
        );
        assert!(!h.app.current().sketch.mechanical_import_active());
        assert_eq!(
            h.app.status(),
            ("Import cancelled · document unchanged", false)
        );

        let invalid = dir.0.join("invalid.step");
        std::fs::write(&invalid, "This is not a STEP document.").unwrap();
        pick(&mut h.app, &requests, IMPORT_STEP, Some(invalid));
        h.frame(vec![]);
        assert!(
            h.app
                .current()
                .sketch
                .mechanical_display_for_tests()
                .is_none()
        );
        h.until("the invalid-file notice", |app| app.status().1);
        let p = h.app.current_mut();
        assert!(p.sketch.mechanical_import().error().is_some());
        assert!(p.sketch.mechanical_display_for_tests().is_none());
        assert_eq!(p.session.document(), &source);
        assert_eq!(p.session.revision(), 0);
        let current = p.scene.visible().unwrap();
        assert_eq!(current.instances().len(), 1);
        assert_eq!(
            current.instance_bounds(stock.body),
            canonical.instance_bounds(stock.body)
        );
        assert!(!current.displays_instance(imported[0]));
    }

    #[test]
    fn update_import_picks_the_selected_imports_kind_and_cancel_keeps_the_source() {
        let (mut app, requests) = app();
        app.set_mechanical_import_backend(backend());
        let first = pick(
            &mut app,
            &requests,
            IMPORT_KICAD,
            Some(fixture("control-panel.kicad_pcb")),
        );
        assert_eq!(first.kind, Kind::ImportKicad);
        wait(&mut app);
        apply(&mut app);
        assert!(app.enabled(Command::Extension(IMPORT_UPDATE)));
        let source = app.current().session.document().clone();
        let update = pick(
            &mut app,
            &requests,
            IMPORT_UPDATE,
            Some(fixture("control-panel-revB.kicad_pcb")),
        );
        assert_eq!(update.kind, Kind::ImportKicad, "the only import is a board");
        let board = multicad_core::model::imports::boards(&source)
            .next()
            .unwrap()
            .id;
        assert_eq!(
            app.current_mut().sketch.mechanical_import().target(),
            Some(Target::Update(board))
        );
        wait(&mut app);
        let report = app
            .current_mut()
            .sketch
            .mechanical_import()
            .report()
            .cloned();
        assert!(
            matches!(&report, Some(crate::mechanical_import::Report::KicadUpdate { plan, .. })
                if plan.added == ["SW3"] && plan.missing == ["D1"]),
            "{report:?}"
        );
        app.current_mut().sketch.cancel();
        assert!(!app.current().sketch.mechanical_import_active());
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 1);
    }
}

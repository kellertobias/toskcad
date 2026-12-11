use super::*;
use crate::{
    application::ui_harness::Harness,
    file_picker::{self, FilePicker},
    modeling::ModelingTool,
};
use multicad_core::{model, project_file, symbols};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

struct NativeProjectFixture;

impl DocumentStorage for NativeProjectFixture {
    fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
        Err("Fixture saves explicitly".into())
    }

    fn load(&mut self, _: &Path) -> Result<Document, String> {
        Err("Fixture uses native placement".into())
    }

    fn prepare_project_reference(
        &mut self,
        session: &Session,
        actor: Actor,
        destination: Option<&Path>,
        source: &Path,
    ) -> Result<SymbolPrepared, String> {
        multicad_model::project_references::prepare_checked_reference_file(
            session,
            actor,
            destination,
            source,
        )
        .map_err(|error| error.to_string())
    }
}

struct Picker(Arc<Mutex<Vec<file_picker::Request>>>);

impl FilePicker for Picker {
    fn start(&mut self, request: file_picker::Request) -> Result<(), String> {
        self.0.lock().unwrap().push(request);
        Ok(())
    }

    fn poll(&mut self) -> Option<file_picker::Reply> {
        None
    }
}

fn choose(h: &mut Harness, path: Option<PathBuf>, from_library: bool) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    h.app.set_file_picker(Box::new(Picker(requests.clone())));
    if from_library {
        h.click_label("Library");
    } else {
        h.click_label("Relations");
    }
    h.click_label("Place project");
    h.until("the native project picker", |_| {
        !requests.lock().unwrap().is_empty()
    });
    let request = requests.lock().unwrap().pop().unwrap();
    assert_eq!(request.kind, file_picker::Kind::OpenProject);
    assert_eq!(h.app.mode(), Mode::Model);
    assert!(!h.app.current().sketch.symbol_library_active());
    h.app.accept_picker_reply(file_picker::Reply {
        id: request.id,
        result: Ok(path),
    });
}

#[test]
fn model_places_one_pinned_project_and_reuses_move_after_picker_cancel_and_failure() {
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("Bench.tcd");
    let mut source = Session::new(Document::new("Bench component source").unwrap()).unwrap();
    let part = model::PrimitiveRequest::new(
        "Bench block",
        model::PrimitiveParameters::Box {
            size: [45., 30., 12.].map(model::length),
            frame: Default::default(),
        },
    );
    let edit = model::prepare_primitive(&source, 0, Actor::local(Channel::Ui), &part).unwrap();
    source.commit(edit.prepared).unwrap();
    project_file::write(
        &ProjectFile::new(source.document().clone()).unwrap(),
        &mut std::fs::File::create(&path).unwrap(),
        Default::default(),
    )
    .unwrap();

    let original = Document::new("Workshop receiving project").unwrap();
    let mut h = Harness::new(original.clone());
    h.app.storage = crate::storage::FileWorker::new(Box::new(NativeProjectFixture)).unwrap();
    choose(&mut h, None, false);
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), &original);

    let broken = temporary.path().join("broken.tcd");
    std::fs::write(&broken, b"not a native project").unwrap();
    choose(&mut h, Some(broken), false);
    h.until("the visible project placement error", |app| {
        app.message_error
    });
    assert!(h.app.message.contains("Cannot read"), "{}", h.app.message);
    assert_eq!(h.app.current().session.document(), &original);

    h.click_label("Drawings");
    choose(&mut h, Some(path), true);
    h.until("the native project occurrence is ready to move", |app| {
        assert!(!app.message_error, "{}", app.message);
        let project = app.current();
        project.session.revision() == 1
            && project.scene.is_current(project.session.document().id(), 1)
            && app.enabled(Command::Modeling(ModelingTool::Move))
    });
    assert_eq!(h.app.projects.len(), 1);
    assert_eq!(h.revision(), 1);
    let project = h.app.current();
    let document = project.session.document();
    let [occurrence] = project
        .sketch
        .tree_selection_for_tests()
        .iter()
        .copied()
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    assert_eq!(document.get(occurrence).unwrap().name, "Bench");
    let reference = symbols::read_instance(document, occurrence).unwrap();
    assert_eq!(
        symbols::project_source_of(document, reference.definition)
            .unwrap()
            .unwrap()
            .1
            .document,
        source.document().id()
    );

    h.click_label("Move / Copy");
    h.type_into_field("Z", "35");
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("an applicable move preview", |app| {
        app.enabled(Command::Apply)
    });
    h.click_label("Apply");
    h.until("the moved native project reference", |app| {
        let project = app.current();
        project.scene.is_current(project.session.document().id(), 2)
    });
    let project = h.app.current();
    let bounds = project
        .scene
        .visible()
        .unwrap()
        .native_instance_bounds(occurrence)
        .unwrap();
    assert_eq!(bounds, [[0., 0., 35.], [45., 30., 47.]]);

    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert!(h.app.current().session.document().get(occurrence).is_some());
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &original);
}

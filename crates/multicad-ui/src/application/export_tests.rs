//! Window lifecycle checks use a controlled output adapter; native STEP geometry
//! and filesystem publication have separate multicad-model integration tests.
use super::*;
use crate::exchange::{ExportBackend, ExportTool};
use multicad_core::{exchange::*, project_file::ContentHash};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
#[derive(Default)]
struct State {
    replies: VecDeque<ExportReply>,
    run: Option<(EntityId, Document, u64, PreviewKey, Actor)>,
    recipe_failure: bool,
}
struct Backend(Arc<Mutex<State>>);
impl ExportBackend for Backend {
    fn preview(
        &mut self,
        d: &Document,
        r: u64,
        set: EntityId,
        a: Actor,
    ) -> Result<EntityId, ExportError> {
        let id = EntityId::new();
        let selection = resolve(d, r, set)?;
        let files = filenames(&selection, d.name())?;
        let blocked = self.0.lock().unwrap().recipe_failure;
        let recipes = selection
            .recipes
            .iter()
            .map(|recipe| RecipeReport {
                recipe: recipe.id,
                status: if blocked {
                    RecipeStatus::Unsupported("The source scope has no drawings to export".into())
                } else {
                    RecipeStatus::Ready
                },
                files: if blocked {
                    0
                } else {
                    files.iter().filter(|file| file.recipe == recipe.id).count()
                },
                excluded_aids: vec![],
            })
            .collect();
        let p = ExportPreview {
            requested_by: a.clone(),
            key: PreviewKey {
                source: selection.stamp.clone(),
                set,
                plan_hash: ContentHash::document(d).unwrap(),
            },
            provider: "Controlled lifecycle adapter".into(),
            selection,
            recipes,
            artifacts: files
                .into_iter()
                .filter(|_| !blocked)
                .map(|file| ExportArtifact {
                    planar: None,
                    mesh: None,
                    drawing: None,
                    schedule: None,
                    output: file,
                    producer: EntityId::new(),
                    solid: EntityId::new(),
                    volume_mm3: 1.,
                    solid_count: 1,
                    bounds_mm: [[0.; 3], [1.; 3]],
                })
                .collect(),
            excluded: vec![],
            excluded_surfaces: vec![],
        };
        self.0.lock().unwrap().replies.push_back(ExportReply {
            id,
            document: d.id(),
            revision: r,
            actor: a,
            result: ExportResult::Preview(Ok(Box::new(p))),
        });
        Ok(id)
    }
    fn run(
        &mut self,
        d: &Document,
        r: u64,
        key: &PreviewKey,
        _: &Path,
        a: Actor,
    ) -> Result<EntityId, ExportError> {
        let id = EntityId::new();
        self.0.lock().unwrap().run = Some((id, d.clone(), r, key.clone(), a));
        Ok(id)
    }
    fn cancel(&mut self, _: EntityId) -> bool {
        true
    }
    fn poll(&mut self) -> Option<ExportReply> {
        self.0.lock().unwrap().replies.pop_front()
    }
    fn pending(&self) -> bool {
        false
    }
}
struct Store;
impl DocumentStorage for Store {
    fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
        Ok(())
    }
    fn load(&mut self, _: &Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
fn fixture() -> (Application, Arc<Mutex<State>>) {
    let mut app = Application::new(Box::new(Store)).unwrap();
    app.pending_files.clear();
    let p = app.current_mut();
    let mut e = Entity::new(
        "Panel",
        EntityData::Part {
            features: vec![],
            material: None,
            tags: Default::default(),
        },
    );
    e.id = EntityId::new();
    p.session
        .apply(Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Lifecycle source".into(),
            edits: vec![Mutation::Insert(e)],
        })
        .unwrap();
    p.editor.reload(&p.session);
    let state = Arc::new(Mutex::new(State::default()));
    let shared = state.clone();
    app.set_export_backends(Arc::new(move || Box::new(Backend(shared.clone()))))
        .unwrap();
    (app, state)
}
fn frame(app: &mut Application, ctx: &egui::Context) {
    render_export(app, ctx, vec![]).drop_without_applying_deltas();
}

fn render_export(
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
            events,
            ..Default::default()
        },
        |ui| app.show(ui),
    )
}
fn ready(app: &mut Application) {
    app.invoke(Command::Export(ExportTool::NewSet), &[], Channel::Ui)
        .unwrap();
    app.invoke(Command::Export(ExportTool::SaveSet), &[], Channel::Ui)
        .unwrap();
    app.invoke(Command::Export(ExportTool::Preview), &[], Channel::Mcp)
        .unwrap();
    let p = app.current_mut();
    p.exchange.poll(&p.session);
}
#[test]
fn front_panel_drawings_check_outputs_and_require_the_same_folder_for_both_run_actions() {
    use crate::file_picker::{self, FilePicker};
    use multicad_core::project_file;

    struct Picker(Arc<Mutex<Option<file_picker::Request>>>);
    impl FilePicker for Picker {
        fn start(&mut self, request: file_picker::Request) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(request);
            Ok(())
        }
        fn poll(&mut self) -> Option<file_picker::Reply> {
            None
        }
    }

    let bytes = include_bytes!("../../../../examples/front-panel.tcd");
    let document = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let set = sets(&document)
        .find(|id| document.get(*id).unwrap().name == "Front panel drawings")
        .unwrap();
    let mut app = Application::with_document(Box::new(Store), document.clone()).unwrap();
    app.pending_files.clear();
    let state = Arc::new(Mutex::new(State::default()));
    let shared = state.clone();
    app.set_export_backends(Arc::new(move || Box::new(Backend(shared.clone()))))
        .unwrap();
    let request = Arc::new(Mutex::new(None));
    app.set_file_picker(Box::new(Picker(request.clone())));
    app.invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
        .unwrap();
    let preview = |app: &mut Application| {
        app.invoke(Command::Export(ExportTool::Preview), &[], Channel::Ui)
            .unwrap();
        let project = app.current_mut();
        project.exchange.poll(&project.session);
    };
    let project = app.current_mut();
    project.exchange.load(&project.session, set).unwrap();
    preview(&mut app);

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let inspect = |app: &mut Application, enabled: bool, status: &str, problem: Option<&str>| {
        frame(app, &ctx);
        let output = render_export(app, &ctx, vec![]);
        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        let run_buttons: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| node.label() == Some("Run export set"))
            .collect();
        assert_eq!(run_buttons.len(), 2);
        assert!(
            run_buttons
                .iter()
                .all(|(_, node)| node.is_disabled() != enabled)
        );
        let picker = nodes
            .iter()
            .filter(|(_, node)| node.label() == Some("Choose folder…"))
            .collect::<Vec<_>>();
        assert_eq!(picker.len(), 1);
        let picker = picker[0].1.bounds().unwrap();
        assert!(
            picker.x1 < 900.,
            "the picker belongs beside Run in the preview: {picker:?}"
        );
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| {
                if let egui::Shape::Text(text) = &shape.shape {
                    Some(text.galley.text())
                } else {
                    None
                }
            })
            .collect();
        assert!(texts.contains(&status), "{texts:?}");
        if let Some(problem) = problem {
            assert!(
                texts.iter().filter(|text| text.contains(problem)).count() >= 2,
                "{texts:?}"
            );
        }
        if !enabled {
            assert!(!texts.contains(&"Ready to export"));
        }
        if status != "Blocked · Review the output checks below." {
            assert!(texts.contains(&"PDF (.pdf) · Ready · 1 file(s)"));
            assert!(texts.contains(&"Drawing DXF (.dxf) · Ready · 4 file(s)"));
        }
        output.drop_without_applying_deltas();
        egui::pos2(
            ((picker.x0 + picker.x1) * 0.5) as f32,
            ((picker.y0 + picker.y1) * 0.5) as f32,
        )
    };

    let pos = inspect(
        &mut app,
        false,
        "Output checks passed.",
        Some("Choose an output folder"),
    );
    let temp = tempfile::tempdir().unwrap();
    for pressed in [true, false] {
        render_export(
            &mut app,
            &ctx,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
        .drop_without_applying_deltas();
    }
    frame(&mut app, &ctx);
    let picker = request
        .lock()
        .unwrap()
        .take()
        .expect("native folder request");
    assert_eq!(picker.kind, file_picker::Kind::ChooseFolder);
    app.accept_picker_reply(file_picker::Reply {
        id: picker.id,
        result: Ok(Some(temp.path().into())),
    });
    inspect(&mut app, true, "Ready to export", None);

    let missing = temp.path().join("missing");
    let file = temp.path().join("a-file");
    std::fs::write(&file, b"file").unwrap();
    for (path, problem) in [
        ("relative", "not an absolute path"),
        (missing.to_str().unwrap(), "does not exist"),
        (file.to_str().unwrap(), "is a file, not a folder"),
    ] {
        app.current_mut().exchange.set_directory(path);
        inspect(&mut app, false, "Output checks passed.", Some(problem));
    }
    app.current_mut()
        .exchange
        .deny_directory_for_test(temp.path().to_str().unwrap());
    inspect(
        &mut app,
        false,
        "Output checks passed.",
        Some("cannot write into"),
    );
    app.current_mut()
        .exchange
        .set_directory(temp.path().to_str().unwrap());
    inspect(&mut app, true, "Ready to export", None);

    state.lock().unwrap().recipe_failure = true;
    preview(&mut app);
    inspect(
        &mut app,
        false,
        "Blocked · Review the output checks below.",
        None,
    );
    app.current_mut().exchange.set_directory("");
    inspect(
        &mut app,
        false,
        "Blocked · Review the output checks below.",
        Some("Choose an output folder"),
    );
    assert!(state.lock().unwrap().run.is_none());
    assert_eq!(app.current().session.document(), &document);

    app.invoke(Command::Export(ExportTool::NewSet), &[], Channel::Ui)
        .unwrap();
    app.invoke(Command::Export(ExportTool::SaveSet), &[], Channel::Ui)
        .unwrap();
    assert_eq!(app.current().session.revision(), 1);
    assert!(app.current().exchange.directory().is_empty());
}

#[test]
fn export_drafts_gate_other_editors_save_undo_and_close_routes_to_export() {
    let (mut app, _) = fixture();
    app.invoke(Command::Export(ExportTool::NewSet), &[], Channel::Ui)
        .unwrap();
    assert!(app.current().pending_edits());
    for command in [
        Command::Save,
        Command::Undo,
        Command::Parameter,
        Command::Mode(Mode::Model),
        Command::Drawing(crate::drawings::DrawingTool::AddPage),
    ] {
        assert!(!app.enabled(command));
        assert!(app.invoke(command, &[], Channel::Ui).is_err());
    }
    app.invoke(Command::Apply, &[], Channel::Mcp).unwrap();
    assert!(!app.current().pending_edits());
    assert_eq!(app.mode, Mode::Export);
    app.invoke(Command::Export(ExportTool::NewSet), &[], Channel::Ui)
        .unwrap();
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert!(!app.current().pending_edits());
}
#[test]
fn accepted_write_guards_quit_until_hidden_tab_reply_and_file_dialog_blocks_new_jobs() {
    let (mut app, state) = fixture();
    ready(&mut app);
    let rev = app.current().session.revision();
    app.current_mut().session.mark_saved(rev).unwrap();
    assert!(
        !app.should_defer_close(),
        "Read-only preview is not an unsaved source change"
    );
    app.file_action = Some(FileAction::Open);
    assert!(
        app.invoke(
            Command::Export(ExportTool::Run),
            &[temp_dir().as_str()],
            Channel::Mcp
        )
        .is_err()
    );
    app.file_action = None;
    app.invoke(
        Command::Export(ExportTool::Run),
        &[temp_dir().as_str()],
        Channel::Mcp,
    )
    .unwrap();
    assert!(app.should_defer_close());
    let ctx = egui::Context::default();
    assert!(app.confirm_close_without_saving(&ctx).is_err());
    app.invoke(Command::New, &[], Channel::Ui).unwrap();
    let active = app.active;
    assert_ne!(active, 0);
    let (id, d, r, key, a) = state.lock().unwrap().run.take().unwrap();
    state.lock().unwrap().replies.push_back(ExportReply {
        id,
        document: d.id(),
        revision: r,
        actor: a.clone(),
        result: ExportResult::Run(Ok(RunReceipt {
            actor: a,
            key,
            directory: "/private/tmp/verified".into(),
            files: vec![],
            reused: false,
        })),
    });
    frame(&mut app, &ctx);
    assert!(!app.projects[0].exchange.writing());
    assert_eq!(app.active, active);
    assert!(
        !app.shortcut_context(&ctx).viewport,
        "Parameters has no hidden camera pan"
    );
    app.invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
        .unwrap();
    assert!(
        !app.shortcut_context(&ctx).viewport,
        "Export keyboard input cannot move a hidden model camera"
    );
}
#[test]
fn accepted_drawing_pdf_guards_close_during_checking_until_cancel_is_acknowledged() {
    use multicad_core::drawings::{self, Page};
    let (mut app, state) = fixture();
    let p = app.current_mut();
    let page = Page::new("A1");
    let page_id = page.id;
    let (book, prepared) = drawings::prepare_create(
        &p.session,
        p.session.revision(),
        Actor::local(Channel::Ui),
        "Construction",
        Some(page),
    )
    .unwrap();
    p.session.commit(prepared).unwrap();
    p.drawings.sync(&p.session).unwrap();
    p.editor.reload(&p.session);
    let revision = p.session.revision();
    p.session.mark_saved(revision).unwrap();
    let before = p.session.document().clone();
    assert!(p.exchange.set_directory(&temp_dir()).is_none());
    p.exchange
        .open_drawing_pdf(
            &p.session,
            PageRef {
                book,
                page: page_id,
            },
        )
        .unwrap();
    p.exchange
        .start_drawing_pdf(&p.session, Channel::Ui)
        .unwrap();
    // Hold the native preview response so an actual close request arrives
    // during Checking, before the controller can automatically submit Run.
    let delayed = state.lock().unwrap().replies.pop_front().unwrap();
    assert!(app.current().exchange.pending());
    assert!(
        app.should_defer_close(),
        "Export PDF already accepted publication"
    );
    let ctx = egui::Context::default();
    assert!(app.confirm_close_without_saving(&ctx).is_err());
    app.mode = Mode::Drawings;
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(1400., 900.),
        )),
        ..Default::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    let output = ctx.run_ui(input, |ui| app.show(ui));
    assert!(output.viewport_output.values().any(|viewport| {
        viewport
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::CancelClose))
    }));
    assert!(!app.close_allowed);
    assert!(app.close_confirm);
    output.drop_without_applying_deltas();

    app.cancel_close();
    app.current_mut().exchange.cancel_drawing_pdf();
    assert!(
        app.should_defer_close(),
        "Cancellation still awaits its terminal reply"
    );
    state.lock().unwrap().replies.push_back(delayed);
    let p = app.current_mut();
    p.exchange.poll(&p.session);
    assert!(!p.exchange.pending());
    assert!(!p.exchange.writing());
    assert_eq!(p.session.document(), &before);
    assert_eq!(p.session.revision(), revision);
    assert!(
        state.lock().unwrap().run.is_none(),
        "Cancelled Checking must never submit Run"
    );
    assert!(!app.should_defer_close());
    assert!(app.confirm_close_without_saving(&ctx).is_ok());
}
fn finish_run(state: &Arc<Mutex<State>>) {
    let (id, d, r, key, a) = state.lock().unwrap().run.take().unwrap();
    state.lock().unwrap().replies.push_back(ExportReply {
        id,
        document: d.id(),
        revision: r,
        actor: a.clone(),
        result: ExportResult::Run(Ok(RunReceipt {
            actor: a,
            key,
            directory: "/private/tmp/verified".into(),
            files: vec![],
            reused: false,
        })),
    });
}
#[test]
fn export_receipts_stay_with_their_document_when_tabs_change() {
    let ctx = egui::Context::default();
    // A receipt shown in its own project is replaced when another project
    // becomes active, and comes back with that project.
    let (mut app, state) = fixture();
    app.current_mut()
        .session
        .apply(Request {
            expected_revision: 1,
            actor: Actor::local(Channel::Ui),
            label: "Name".into(),
            edits: vec![Mutation::RenameDocument("Room".into())],
        })
        .unwrap();
    ready(&mut app);
    let source_revision = app.current().session.revision();
    app.invoke(
        Command::Export(ExportTool::Run),
        &[temp_dir().as_str()],
        Channel::Mcp,
    )
    .unwrap();
    finish_run(&state);
    frame(&mut app, &ctx);
    assert!(
        app.message.contains(&format!(
            "from \u{201c}Room\u{201d} revision {source_revision}"
        )),
        "{}",
        app.message
    );
    let receipt = app.message.clone();
    app.invoke(Command::New, &[], Channel::Ui).unwrap();
    app.activate_project(0);
    assert_eq!(app.message, receipt, "the project keeps its own status");
    app.activate_project(1);
    assert!(
        !app.message.contains("Exported"),
        "another project's receipt is not shown: {}",
        app.message
    );
    assert!(
        !app.message.contains("Room") && app.message.contains("Untitled"),
        "the new project's own status: {}",
        app.message
    );
    // A receipt that arrives while another tab is active never reaches the
    // active project's status; it waits for its own project.
    app.activate_project(0);
    app.invoke(Command::Mode(Mode::Export), &[], Channel::Ui)
        .unwrap();
    ready(&mut app);
    app.invoke(
        Command::Export(ExportTool::Run),
        &[temp_dir().as_str()],
        Channel::Mcp,
    )
    .unwrap();
    app.activate_project(1);
    finish_run(&state);
    frame(&mut app, &ctx);
    assert!(!app.message.contains("Exported"), "{}", app.message);
    app.activate_project(0);
    assert!(
        app.message.contains("from \u{201c}Room\u{201d}"),
        "{}",
        app.message
    );
}
/// An existing folder on every CI platform (`/private/tmp` exists only on macOS).
fn temp_dir() -> String {
    std::env::temp_dir().display().to_string()
}

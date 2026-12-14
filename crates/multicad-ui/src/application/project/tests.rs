use super::*;
#[path = "../../../../multicad-app/examples/parameter_workflow_review.rs"]
#[allow(dead_code)]
mod workflow;
use multicad_model::Compiler;
mod materials;
struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("No file writes in Project shell tests".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
fn app() -> (Application, EntityId) {
    let fixture = workflow::seed().unwrap();
    let mut app =
        Application::with_document(Box::new(Storage), fixture.session.document().clone()).unwrap();
    app.pending_files.clear();
    app.tab = PARAMETERS_TAB;
    (app, fixture.output.body)
}
fn frame(
    ctx: &egui::Context,
    app: &mut Application,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| app.show(ui),
    )
}
fn button(output: &egui::FullOutput, label: &str) -> (egui::Rect, bool) {
    output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, node)| {
            let b = node.bounds()?;
            (node.label() == Some(label) && b.y1 - b.y0 >= 30.).then_some((
                egui::Rect::from_min_max(
                    egui::pos2(b.x0 as f32, b.y0 as f32),
                    egui::pos2(b.x1 as f32, b.y1 as f32),
                ),
                !node.is_disabled(),
            ))
        })
        .unwrap_or_else(|| panic!("Missing Project action {label}"))
}
fn click(ctx: &egui::Context, app: &mut Application, size: egui::Vec2, label: &str) {
    let out = frame(ctx, app, size, vec![]);
    let (rect, enabled) = button(&out, label);
    assert!(enabled, "{label} disabled");
    out.drop_without_applying_deltas();
    click_center(ctx, app, size, rect.center());
}
fn click_center(ctx: &egui::Context, app: &mut Application, size: egui::Vec2, pos: egui::Pos2) {
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            size,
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
fn project_and_model_share_full_width_workspace_tab_geometry() {
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let mut bars = Vec::new();
        for (mode, label) in [(Mode::Parameters, "Parameters"), (Mode::Model, "Common")] {
            app.mode = mode;
            let output = frame(&ctx, &mut app, size, vec![]);
            let (tab, enabled) = button(&output, label);
            assert!(enabled);
            let bar = output
                .shapes
                .iter()
                .find_map(|shape| {
                    let egui::Shape::Rect(rect) = &shape.shape else {
                        return None;
                    };
                    (rect.fill == mode.color() && rect.rect.width() >= size.x - 1.)
                        .then_some(rect.rect)
                })
                .expect("full-width mode accent");
            assert!(bar.contains_rect(tab));
            assert_eq!(tab.height(), 30.);
            bars.push(bar);
            output.drop_without_applying_deltas();
        }
        assert_eq!(bars[0], bars[1]);
    }
}
#[test]
fn model_loading_is_visible_without_inspector_and_reuses_the_current_receipt() {
    use crate::viewport::{Scene, SceneBackend, SceneReply, SceneStamp};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct State {
        requests: Vec<SceneStamp>,
        reply: Option<SceneReply>,
    }
    struct Backend(Arc<Mutex<State>>);
    impl SceneBackend for Backend {
        fn request(&mut self, _: &Document, stamp: SceneStamp) -> Result<(), String> {
            self.0.lock().unwrap().requests.push(stamp);
            Ok(())
        }
        fn poll(&mut self) -> Option<SceneReply> {
            self.0.lock().unwrap().reply.take()
        }
    }
    let mut app =
        Application::with_document(Box::new(Storage), Document::new("Delayed model").unwrap())
            .unwrap();
    let state = Arc::new(Mutex::new(State::default()));
    app.current_mut()
        .scene
        .set_backend(Box::new(Backend(state.clone())));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1024., 600.);
    for label in ["Settings", "Inspector"] {
        let out = frame(&ctx, &mut app, size, vec![]);
        let bounds = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap();
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        );
        out.drop_without_applying_deltas();
        click_center(&ctx, &mut app, size, pos);
    }
    let visible = |app: &mut Application, expected: &str| {
        let out = frame(&ctx, app, size, vec![]);
        let found = out.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == expected)
        });
        out.drop_without_applying_deltas();
        found
    };
    click(&ctx, &mut app, size, "Start Modeling");
    assert_eq!(app.mode, Mode::Model);
    assert!(app.current().scene.pending());
    assert!(visible(&mut app, "Loading model…"));
    let first = state.lock().unwrap().requests[0];
    state.lock().unwrap().reply = Some(SceneReply {
        stamp: first,
        result: Err("Restore the referenced project before rebuilding.".into()),
    });
    assert!(visible(&mut app, "Model could not load"));
    assert!(!visible(&mut app, "Loading model…"));
    click(&ctx, &mut app, size, "Retry model load");
    assert!(visible(&mut app, "Loading model…"));

    let second = state.lock().unwrap().requests[1];
    let current = Arc::new(Scene::new(second, vec![], vec![]).unwrap());
    state.lock().unwrap().reply = Some(SceneReply {
        stamp: second,
        result: Ok(current.clone()),
    });
    assert!(!visible(&mut app, "Loading model…"));
    click(&ctx, &mut app, size, "Project");
    assert_eq!(app.mode, Mode::Parameters);
    click(&ctx, &mut app, size, "Start Modeling");
    assert!(!visible(&mut app, "Loading model…"));
    assert!(Arc::ptr_eq(
        app.current().scene.visible().unwrap(),
        &current
    ));
    assert_eq!(state.lock().unwrap().requests.len(), 2);

    let project = app.current_mut();
    let primitive = multicad_core::model::PrimitiveRequest::new(
        "New geometry",
        multicad_core::model::PrimitiveParameters::Box {
            size: [10.; 3].map(multicad_core::model::length),
            frame: Default::default(),
        },
    );
    let prepared = multicad_core::model::prepare_primitive(
        &project.session,
        project.session.revision(),
        Actor::local(Channel::Ui),
        &primitive,
    )
    .unwrap();
    project.session.commit(prepared.prepared).unwrap();
    assert!(visible(&mut app, "Updating model…"));
    let changed = state.lock().unwrap().requests[2];
    assert_ne!(changed.revision, second.revision);
    state.lock().unwrap().reply = Some(SceneReply {
        stamp: second,
        result: Ok(current),
    });
    assert!(visible(&mut app, "Updating model…"));
    let latest = Arc::new(Scene::new(changed, vec![], vec![]).unwrap());
    state.lock().unwrap().reply = Some(SceneReply {
        stamp: changed,
        result: Ok(latest.clone()),
    });
    assert!(!visible(&mut app, "Updating model…"));
    assert!(Arc::ptr_eq(app.current().scene.visible().unwrap(), &latest));
}
#[test]
fn general_commits_details_without_an_apply_button_and_starts_modeling() {
    let (mut app, _) = app();
    app.tab = 0;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1024., 670.);
    let out = frame(&ctx, &mut app, size, vec![]);
    let metadata = egui::PanelState::load(&ctx, egui::Id::new("project-details"))
        .unwrap()
        .outer_rect;
    assert!(metadata.left().abs() < 1.);
    let (start, enabled) = button(&out, "Start Modeling");
    let header = egui::PanelState::load(&ctx, egui::Id::new("project-general-header"))
        .unwrap()
        .outer_rect;
    assert!(enabled && header.contains_rect(start));
    let (archive, available) = button(&out, "Export all");
    assert!(!available && header.contains_rect(archive));
    assert!(start.right() < archive.left());
    assert!(header.center().distance(start.union(archive).center()) <= 1.);
    assert!((metadata.top() - header.bottom()).abs() <= 1.);
    for label in ["Project Contents", "No saved poses", "No drawings yet."] {
        assert!(
            out.shapes.iter().any(|shape| {
                matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)
            }),
            "{label}"
        );
    }
    let access = out.platform_output.accesskit_update.as_ref().unwrap();
    assert!(
        !access
            .nodes
            .iter()
            .any(|(_, node)| matches!(node.label(), Some("Apply and Rebuild" | "Discard Edit")))
    );
    out.drop_without_applying_deltas();
    app.current_mut().editor.info.name = "Workshop cabinet".into();
    frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    assert!(!app.current().editor.info_dirty());
    assert_eq!(app.current().session.document().name(), "Workshop cabinet");
    assert!(app.current().session.can_undo());
    click(&ctx, &mut app, size, "Start Modeling");
    assert_eq!(app.mode, Mode::Model);
    assert_eq!(app.current().session.document().name(), "Workshop cabinet");
}

#[test]
fn empty_general_starts_the_same_model_from_the_keyboard() {
    let mut app =
        Application::with_document(Box::new(Storage), Document::new("Empty").unwrap()).unwrap();
    let document = app.current().session.document().id();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1360., 860.);
    let out = frame(&ctx, &mut app, size, vec![]);
    let (start, enabled) = button(&out, "Start Modeling");
    let header = egui::PanelState::load(&ctx, egui::Id::new("project-general-header"))
        .unwrap()
        .outer_rect;
    assert!(enabled && header.contains_rect(start));
    let (archive, available) = button(&out, "Export all");
    assert!(!available && header.contains_rect(archive));
    assert!(start.right() < archive.left());
    assert!(header.center().distance(start.union(archive).center()) <= 1.);
    let access = out.platform_output.accesskit_update.as_ref().unwrap();
    let start = access
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some("Start Modeling"))
        .unwrap()
        .0;
    let mut focus = access.focus;
    out.drop_without_applying_deltas();
    let key_events = |key| {
        [true, false]
            .into_iter()
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            })
            .collect()
    };
    for _ in 0..40 {
        if focus == start {
            break;
        }
        let out = frame(&ctx, &mut app, size, key_events(egui::Key::Tab));
        focus = out.platform_output.accesskit_update.as_ref().unwrap().focus;
        out.drop_without_applying_deltas();
    }
    assert_eq!(focus, start, "Tab reaches Start Modeling");
    frame(&ctx, &mut app, size, key_events(egui::Key::Enter)).drop_without_applying_deltas();
    assert_eq!(app.mode, Mode::Model);
    assert_eq!(app.current().session.document().id(), document);
}

#[test]
fn export_archive_action_chooses_a_zip_and_preserves_project_source() {
    use crate::file_picker::{FilePicker, Kind, Reply, Request as PickerRequest};
    use multicad_core::{
        drawings::{DrawingBook, Page},
        exchange::{ArchiveReceipt, ExportError, ExportReply, ExportResult, PreviewKey},
    };
    use std::{
        path::Path,
        sync::{Arc, Mutex},
    };

    #[derive(Default)]
    struct ArchiveService {
        accepted: Option<ExportReply>,
        reply: Option<ExportReply>,
    }
    struct Backend(Arc<Mutex<ArchiveService>>);
    impl crate::exchange::ExportBackend for Backend {
        fn preview(
            &mut self,
            _: &Document,
            _: u64,
            _: EntityId,
            _: Actor,
        ) -> Result<EntityId, ExportError> {
            panic!("Export all must use the archive worker");
        }
        fn run(
            &mut self,
            _: &Document,
            _: u64,
            _: &PreviewKey,
            _: &Path,
            _: Actor,
        ) -> Result<EntityId, ExportError> {
            panic!("Export all must use the archive worker");
        }
        fn archive(
            &mut self,
            document: &Document,
            revision: u64,
            path: &Path,
            actor: Actor,
        ) -> Result<EntityId, ExportError> {
            let id = EntityId::new();
            self.0.lock().unwrap().accepted = Some(ExportReply {
                id,
                document: document.id(),
                revision,
                actor,
                result: ExportResult::Archive(Ok(ArchiveReceipt {
                    path: path.into(),
                    files: 1,
                })),
            });
            Ok(id)
        }
        fn cancel(&mut self, _: EntityId) -> bool {
            false
        }
        fn poll(&mut self) -> Option<ExportReply> {
            self.0.lock().unwrap().reply.take()
        }
        fn pending(&self) -> bool {
            false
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

    let document = Document::new("Cabinet")
        .unwrap()
        .edited(&[Mutation::Insert(
            DrawingBook {
                pages: vec![Page::new("A-1"), Page::new("A-2")],
            }
            .entity("Cabinet drawing")
            .unwrap(),
        )])
        .unwrap();
    let mut app = Application::with_document(Box::new(Storage), document.clone()).unwrap();
    app.pending_files.clear();
    let service = Arc::new(Mutex::new(ArchiveService::default()));
    let provider = service.clone();
    app.set_export_backends(Arc::new(move || Box::new(Backend(provider.clone()))))
        .unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    app.set_file_picker(Box::new(Picker(requests.clone())));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1024., 600.);
    click(&ctx, &mut app, size, "Export all");
    frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    let request = requests.lock().unwrap()[0].clone();
    assert_eq!(request.kind, Kind::SaveExportArchive);
    assert_eq!(request.suggested_name.as_deref(), Some("Cabinet.zip"));
    let chosen = std::env::temp_dir().join("archive");
    app.accept_picker_reply(Reply {
        id: request.id,
        result: Ok(Some(chosen.clone())),
    });
    assert!(app.file_action.is_none());
    assert!(app.current().exchange.writing());
    assert!(app.should_defer_close());
    {
        let mut service = service.lock().unwrap();
        let accepted = service.accepted.take().unwrap();
        assert_eq!(
            accepted.result,
            ExportResult::Archive(Ok(ArchiveReceipt {
                path: chosen.with_extension("zip"),
                files: 1,
            }))
        );
        service.reply = Some(accepted);
    }
    frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    assert!(!app.current().exchange.writing());
    assert!(app.message.contains("Exported 1 file") && !app.message_error);
    assert_eq!(app.current().session.document(), &document);
    assert_eq!(app.current().session.revision(), 0);
}
#[test]
fn parameters_put_actions_in_a_ribbon_and_keep_the_table_below_it() {
    for (size, density) in [
        (egui::vec2(1024., 600.), 1.),
        (egui::vec2(1024., 600.), 2.),
        (egui::vec2(1360., 860.), 1.),
        (egui::vec2(1360., 860.), 2.),
    ] {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_pixels_per_point(density);
        crate::theme::configure(&ctx);
        for _ in 0..3 {
            frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
        }
        let out = frame(&ctx, &mut app, size, vec![]);
        let header = egui::PanelState::load(&ctx, egui::Id::new("project-tabs"))
            .unwrap()
            .outer_rect;
        let ribbon = egui::PanelState::load(&ctx, egui::Id::new("project-parameter-ribbon"))
            .unwrap()
            .outer_rect;
        assert!(egui::PanelState::load(&ctx, egui::Id::new("project-actions")).is_none());
        assert!(egui::PanelState::load(&ctx, egui::Id::new("parameters-metadata")).is_none());
        assert!((ribbon.top() - header.bottom()).abs() <= 1.);
        let mut previous = 0.;
        for label in [
            "Apply and Rebuild",
            "Discard Edit",
            "Preview",
            "Undo",
            "Redo",
        ] {
            let (rect, enabled) = button(&out, label);
            assert!(!enabled, "clean baseline has no {label} action");
            assert!(
                ribbon.contains_rect(rect),
                "{label}: {rect:?} outside {ribbon:?}"
            );
            assert!(
                rect.left() >= previous,
                "{label} follows the preceding tool"
            );
            previous = rect.right();
        }
        assert!(out.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == "Parameters" && text.pos.y >= ribbon.bottom())
        }));
        fn search_x(shape: &egui::Shape) -> Option<f32> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == "Search parameters…" => {
                    Some(text.pos.x)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(search_x),
                _ => None,
            }
        }
        let x = out
            .shapes
            .iter()
            .find_map(|shape| search_x(&shape.shape))
            .expect("search text is visible");
        assert!(x >= size.x - 260., "search text at {x} in {size:?}");
        out.drop_without_applying_deltas();
    }
}
#[test]
fn parameters_search_recovers_by_keyboard_and_keeps_shipped_project_drafts() {
    use super::super::ui_harness::Harness;
    use multicad_core::project_file;

    let bytes = include_bytes!("../../../../../examples/front-panel.tcd");
    let fixture = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let empty = Document::new("First parameter").unwrap();
        let mut h = Harness::with_size(empty, size);
        h.app.invoke(Command::Parameter, &[], Channel::Ui).unwrap();
        let texts = h.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "No parameters yet. Add one in the blank row.")
        );
        assert!(texts.iter().any(|text| text == "New parameter"));

        let mut h = Harness::with_size(fixture.document.clone(), size);
        h.app.invoke(Command::Parameter, &[], Channel::Ui).unwrap();
        let parameter = h.app.current().editor.rows[0].name.clone();
        let draft_id = h.app.current().editor.rows.last().unwrap().id;
        let p = h.app.current_mut();
        let draft = p.editor.rows.last_mut().unwrap();
        draft.name = "unfinished_parameter_draft".into();
        draft.expression = "127".into();
        p.editor.refresh_preview(&p.session);
        assert!(p.editor.preview.is_some());

        h.click_label("Search parameters");
        h.frame(vec![egui::Event::Text(parameter.clone())]);
        let texts = h.texts();
        assert!(texts.contains(&parameter));
        assert!(
            !texts
                .iter()
                .any(|text| text == "No parameters match your search.")
        );

        h.frame(vec![
            egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            },
            egui::Event::Text("ux_no_such_parameter".into()),
        ]);
        let texts = h.texts();
        assert!(!texts.contains(&parameter));
        assert!(
            texts
                .iter()
                .any(|text| text == "No parameters match your search.")
        );
        assert!(
            texts
                .iter()
                .any(|text| text == "unfinished_parameter_draft")
        );
        assert!(texts.iter().any(|text| text == "New parameter"));
        let search = h.ctx.memory(|memory| memory.focused()).unwrap();
        h.key(egui::Key::Tab);
        assert!(!h.ctx.memory(|memory| memory.has_focus(search)));
        for pressed in [true, false] {
            h.frame(vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            }]);
        }
        assert_eq!(h.app.tab, PARAMETERS_TAB);
        assert!(h.ctx.memory(|memory| memory.has_focus(search)));
        h.key(egui::Key::Tab);
        h.key(egui::Key::Enter);
        assert!(h.ctx.memory(|memory| memory.has_focus(search)));
        let texts = h.texts();
        assert!(texts.contains(&parameter));
        assert!(
            !texts
                .iter()
                .any(|text| text == "No parameters match your search.")
        );

        let p = h.app.current();
        assert!(p.editor.search.is_empty());
        assert!(p.editor.preview.is_some() && p.editor.rows_dirty());
        let draft = p.editor.rows.iter().find(|row| row.id == draft_id).unwrap();
        assert_eq!(draft.name, "unfinished_parameter_draft");
        assert_eq!(draft.expression, "127");
        assert_eq!(p.session.document(), &fixture.document);
        assert_eq!(p.session.revision(), 0);
        assert!(!p.session.can_undo());
    }
}

#[test]
fn project_buttons_keep_preview_apply_discard_and_history_transactions_on_the_real_panel() {
    let (mut app, body) = app();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1024., 600.);
    for _ in 0..3 {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    }
    let before = app.current().session.document().clone();
    let preview = app.current().editor.info.preview.clone();
    app.current_mut()
        .editor
        .rows
        .iter_mut()
        .find(|row| row.name == "width")
        .unwrap()
        .expression = "160".into();
    app.current_mut().editor.info.name = "Project action review".into();
    for _ in 0..2 {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    }
    let out = frame(&ctx, &mut app, size, vec![]);
    assert!(button(&out, "Apply and Rebuild").1);
    assert!(button(&out, "Discard Edit").1);
    assert!(button(&out, "Preview").1);
    assert!(!button(&out, "Undo").1);
    out.drop_without_applying_deltas();
    click(&ctx, &mut app, size, "Preview");
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().editor.info.preview, preview);
    click(&ctx, &mut app, size, "Apply and Rebuild");
    let changed = app.current().session.document().clone();
    assert_ne!(changed, before);
    assert_eq!(app.current().session.revision(), 1);
    let model = Compiler::default().compile(&changed, 1).unwrap();
    assert!((model.solid(body).unwrap().volume_mm3().unwrap() - 160. * 80. * 8.).abs() < 0.01);
    assert_eq!(
        multicad_core::project_file::info::read(&changed)
            .unwrap()
            .name,
        "Project action review"
    );
    click(&ctx, &mut app, size, "Undo");
    assert_eq!(app.current().session.document(), &before);
    click(&ctx, &mut app, size, "Redo");
    assert_eq!(app.current().session.document(), &changed);
    app.current_mut()
        .editor
        .rows
        .iter_mut()
        .find(|row| row.name == "width")
        .unwrap()
        .expression = "=$missing_driver".into();
    for _ in 0..2 {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    }
    let out = frame(&ctx, &mut app, size, vec![]);
    assert!(!button(&out, "Apply and Rebuild").1);
    assert!(button(&out, "Discard Edit").1);
    let mut diagnostic_found = false;
    for shape in &out.shapes {
        if let egui::Shape::Text(text) = &shape.shape
            && text.galley.text().contains("missing_driver")
            && text.galley.text() != "=$missing_driver"
        {
            let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
            assert!(shape.clip_rect.contains_rect(rect));
            assert!(rect.bottom() < 350.);
            diagnostic_found = true;
        }
    }
    assert!(
        diagnostic_found,
        "the compact table keeps invalid formula diagnostics visible"
    );
    out.drop_without_applying_deltas();
    click(&ctx, &mut app, size, "Discard Edit");
    assert_eq!(app.current().session.document(), &changed);
    assert!(!app.current().editor.dirty());
}

#[test]
fn export_and_quick_3mf_use_one_project_tab_at_both_window_sizes() {
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        click(&ctx, &mut app, size, "Export");
        assert_eq!(app.mode.top_level(), Mode::Parameters);
        assert_eq!(app.project_tab_index(), PROJECT_EXPORT_TAB);
        let output = frame(&ctx, &mut app, size, vec![]);
        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        let has = |label| nodes.iter().any(|(_, node)| node.label() == Some(label));
        for label in [
            "General",
            "Parameters",
            "Materials",
            "Add export",
            "Add 3D print plate",
            "Quick 3MF package",
        ] {
            assert!(has(label), "Missing {label}");
        }
        assert_eq!(
            nodes
                .iter()
                .filter(|(_, node)| node.label() == Some("Export"))
                .count(),
            1
        );
        assert_eq!(
            nodes
                .iter()
                .filter(|(_, node)| node.label() == Some("Render"))
                .count(),
            1
        );
        for label in [
            "Sketch",
            "Measure",
            "Library",
            "Print",
            "Common",
            "Save set",
            "Discard edits",
        ] {
            assert!(!has(label), "Unexpected {label}");
        }
        output.drop_without_applying_deltas();

        app.invoke(
            Command::Export(crate::exchange::ExportTool::NewSet),
            &[],
            Channel::Ui,
        )
        .unwrap();
        let output = frame(&ctx, &mut app, size, vec![]);
        let ribbon = egui::PanelState::load(&ctx, egui::Id::new("project-export-ribbon"))
            .unwrap()
            .outer_rect;
        for label in ["Save set", "Discard edits"] {
            let (bounds, enabled) = button(&output, label);
            assert!(
                enabled && bounds.top() > ribbon.bottom(),
                "{label} belongs to the inspector"
            );
            assert_eq!(
                output
                    .platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .filter(|(_, node)| node.label() == Some(label))
                    .count(),
                1
            );
        }
        output.drop_without_applying_deltas();
        app.invoke(
            Command::Export(crate::exchange::ExportTool::Discard),
            &[],
            Channel::Ui,
        )
        .unwrap();

        app.invoke(
            Command::Print(crate::print::PrintTool::Cancel),
            &[],
            Channel::Ui,
        )
        .unwrap();
        assert!(app.print_tab());
        assert_eq!(app.project_tab_index(), PROJECT_EXPORT_TAB);
        click(&ctx, &mut app, size, "General");
        assert_eq!(app.mode, Mode::Parameters);
        assert_eq!(app.project_tab_index(), 0);
    }
}
#[test]
fn project_and_export_sidebars_share_one_width() {
    for (size, expected) in [
        (egui::vec2(1600., 900.), crate::theme::SIDEBAR_WIDTH),
        (egui::vec2(1024., 600.), 1024. * 0.3),
    ] {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let mut widths: Vec<(&'static str, f32)> = Vec::new();
        let mut measure = |ctx: &egui::Context, app: &mut Application, ids: &[&'static str]| {
            frame(ctx, app, size, vec![]).drop_without_applying_deltas();
            for id in ids {
                let rect = egui::PanelState::load(ctx, egui::Id::new(*id))
                    .unwrap_or_else(|| panic!("{id} not shown"))
                    .outer_rect;
                widths.push((*id, rect.width()));
            }
        };
        click(&ctx, &mut app, size, "General");
        measure(&ctx, &mut app, &["project-details"]);
        click(&ctx, &mut app, size, "Materials");
        measure(
            &ctx,
            &mut app,
            &["project-material-tree", "project-material-preview"],
        );
        click(&ctx, &mut app, size, "Export");
        app.invoke(
            Command::Export(crate::exchange::ExportTool::NewSet),
            &[],
            Channel::Ui,
        )
        .unwrap();
        measure(
            &ctx,
            &mut app,
            &["saved-export-sets", "export-set-inspector"],
        );
        app.invoke(
            Command::Export(crate::exchange::ExportTool::Discard),
            &[],
            Channel::Ui,
        )
        .unwrap();
        app.invoke(
            Command::Print(crate::print::PrintTool::Cancel),
            &[],
            Channel::Ui,
        )
        .unwrap();
        measure(&ctx, &mut app, &["quick-3mf-inspector"]);
        app.invoke(Command::Extension("print-plate"), &[], Channel::Ui)
            .unwrap();
        measure(&ctx, &mut app, &["print-plate-inspector"]);
        for (id, width) in widths {
            assert!(
                (width - expected).abs() < 0.5,
                "{id} at {size:?}: {width} != {expected}"
            );
        }
    }
}

#[test]
fn project_export_rows_align_types_and_keep_the_original_saved_hit_targets() {
    use multicad_core::{
        exchange::{PrintPlateDefinition, prepare_print_plate},
        project_file,
    };

    const PLATE: &str =
        "Assembly brackets and all of the spare fasteners for the complete installation";
    const PAPERWORK: &str = "Front panel drawings";

    #[derive(Debug, PartialEq)]
    struct Row {
        hit: egui::Rect,
        name: egui::Rect,
        kind: egui::Rect,
        left: f32,
        right: f32,
        elided: bool,
    }

    fn row(output: &egui::FullOutput, name: &str, kind: &str, muted: egui::Color32) -> Row {
        let hit = output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                let bounds = node.bounds()?;
                (node.label() == Some(name)
                    && node.description() == Some(kind)
                    && bounds.x0 < 100.
                    && !node.is_disabled())
                .then_some(egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                ))
            })
            .unwrap_or_else(|| panic!("Missing accessible export row {name}"));
        let text_in_row = |matches: &dyn Fn(&str) -> bool| {
            output
                .shapes
                .iter()
                .find_map(|clipped| {
                    let egui::Shape::Text(text) = &clipped.shape else {
                        return None;
                    };
                    let bounds = text.visual_bounding_rect();
                    (matches(text.galley.text())
                        && hit.contains(bounds.center())
                        && clipped.clip_rect.contains(bounds.center()))
                    .then_some((text, bounds))
                })
                .unwrap_or_else(|| panic!("Missing painted export text in {name}"))
        };
        let (entry, name_bounds) = text_in_row(&|text| text.starts_with(name));
        let (type_label, type_bounds) = text_in_row(&|text| text == kind);
        let color = type_label.override_text_color.unwrap_or_else(|| {
            let color = type_label.galley.job.sections[0].format.color;
            if color == egui::Color32::PLACEHOLDER {
                type_label.fallback_color
            } else {
                color
            }
        });
        assert_eq!(color, muted, "{kind} should use the muted text color");
        assert!(
            name_bounds.right() + 2. <= type_bounds.left(),
            "name and type overlap in {name}: {name_bounds:?}, {type_bounds:?}"
        );
        assert!(
            (name_bounds.center().y - type_bounds.center().y).abs() <= 2.,
            "{name} and {kind} should share a row"
        );
        assert!(
            !type_label.galley.elided,
            "the type of {name} must stay readable"
        );
        Row {
            hit,
            name: name_bounds,
            kind: type_bounds,
            left: entry.pos.x,
            right: type_label.pos.x + type_label.galley.size().x,
            elided: entry.galley.elided,
        }
    }

    fn selected(output: &egui::FullOutput, name: &str) -> bool {
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| {
                node.label() == Some(name) && node.toggled() == Some(egui::accesskit::Toggled::True)
            })
    }

    let bytes = include_bytes!("../../../../../examples/front-panel.tcd");
    let fixture = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let mut session = Session::new(fixture.document).unwrap();
    let plate = EntityId::new();
    let prepared = prepare_print_plate(
        &session,
        0,
        Actor::local(Channel::Ui),
        plate,
        PLATE,
        &PrintPlateDefinition::default(),
    )
    .unwrap();
    session.commit(prepared).unwrap();

    for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
        let mut app =
            Application::with_document(Box::new(Storage), session.document().clone()).unwrap();
        app.current_mut().resources = fixture.resources.clone();
        app.mode = Mode::Parameters;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        ctx.all_styles_mut(|style| style.animation_time = 0.);
        click(&ctx, &mut app, size, "Export");
        let muted = ctx.style_of(ctx.theme()).visuals.weak_text_color();
        let rows = |output: &egui::FullOutput| {
            [
                row(output, PLATE, "Print plate", muted),
                row(output, PAPERWORK, "Paperwork", muted),
            ]
        };
        let output = frame(&ctx, &mut app, size, vec![]);
        let initial = rows(&output);
        output.drop_without_applying_deltas();
        assert!(
            (initial[0].left - initial[1].left).abs() <= 0.5,
            "entry names share the left alignment at {size:?}"
        );
        assert!(
            (initial[0].right - initial[1].right).abs() <= 0.5,
            "type labels share the right alignment at {size:?}"
        );
        assert!(
            initial[0].hit.bottom() <= initial[1].hit.top(),
            "the saved rows have distinct hit targets"
        );
        if size.x < 1100. {
            assert!(
                initial[0].elided,
                "the name yields space to the type at compact width"
            );
        }

        let output = frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::PointerMoved(initial[0].kind.center())],
        );
        assert_eq!(rows(&output), initial, "hover must preserve both rows");
        output.drop_without_applying_deltas();
        click_center(&ctx, &mut app, size, initial[0].kind.center());
        assert!(app.current().plate_active);
        assert_eq!(app.current().plate.selected(), Some(plate));
        let output = frame(&ctx, &mut app, size, vec![]);
        assert_eq!(
            rows(&output),
            initial,
            "selecting the original plate must preserve row geometry"
        );
        assert!(selected(&output, PLATE));
        assert!(!selected(&output, PAPERWORK));
        output.drop_without_applying_deltas();

        click_center(&ctx, &mut app, size, initial[1].name.center());
        let output = frame(&ctx, &mut app, size, vec![]);
        assert_eq!(
            rows(&output),
            initial,
            "selecting the paperwork must preserve row geometry"
        );
        assert!(!selected(&output, PLATE));
        assert!(selected(&output, PAPERWORK));
        assert!(
            output
                .shapes
                .iter()
                .any(|entry| matches!(&entry.shape, egui::Shape::Text(text)
            if text.galley.text() == PAPERWORK && text.pos.x > initial[1].hit.right()))
        );
        output.drop_without_applying_deltas();
        assert!(!app.current().plate_active);
        assert_eq!(app.current().session.document(), session.document());
        assert_eq!(app.current().session.revision(), 0);
    }
}
#[test]
fn project_tab_content_starts_at_the_same_position() {
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let (mut app, _) = app();
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let mut origins = vec![];
        for (tab, label, top_panel) in [
            ("General", "Project Details", "project-general-header"),
            ("Parameters", "Parameters", "project-parameter-ribbon"),
            (
                "Materials",
                "Materials and stock",
                "project-material-ribbon",
            ),
        ] {
            click(&ctx, &mut app, size, tab);
            let out = frame(&ctx, &mut app, size, vec![]);
            let content_top = egui::PanelState::load(&ctx, egui::Id::new(top_panel))
                .unwrap()
                .outer_rect
                .bottom();
            let heading = out
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == label && text.pos.y >= content_top =>
                    {
                        assert!(clipped.clip_rect.contains_rect(text.visual_bounding_rect()));
                        Some(text.pos)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing heading {label} at {size:?}"));
            origins.push((tab, heading));
            out.drop_without_applying_deltas();
        }
        for (tab, origin) in &origins[1..] {
            assert!(
                origin.distance(origins[0].1) <= 0.5,
                "{tab} heading at {size:?}: {origin:?} vs {:?}",
                origins[0].1
            );
        }
    }
}

#[test]
fn project_tabs_share_ribbon_geometry_and_headline_typography() {
    let size = egui::vec2(1360., 860.);
    let (mut app, _) = app();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let heading = |out: &egui::FullOutput, label: &str| {
        out.shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => Some((
                    text.galley.job.sections[0].format.font_id.clone(),
                    text.fallback_color,
                )),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing headline {label}"))
    };
    let mut headings = vec![];
    let mut ribbons = vec![];
    for (tab, ribbon, label, tile) in [
        ("General", None, "Project Details", None),
        (
            "Parameters",
            Some("project-parameter-ribbon"),
            "Project Details",
            None,
        ),
        (
            "Materials",
            Some("project-material-ribbon"),
            "Materials and stock",
            Some("New material"),
        ),
        (
            "Export",
            Some("project-export-ribbon"),
            "Exports",
            Some("Add export"),
        ),
    ] {
        click(&ctx, &mut app, size, tab);
        let out = frame(&ctx, &mut app, size, vec![]);
        if tab != "Parameters" {
            headings.push((tab, heading(&out, label)));
        }
        if let Some(id) = ribbon {
            let rect = egui::PanelState::load(&ctx, egui::Id::new(id))
                .unwrap()
                .outer_rect;
            let tile = tile.map(|label| button(&out, label).0);
            ribbons.push((tab, rect, tile));
        }
        out.drop_without_applying_deltas();
    }
    let (_, first) = &headings[0];
    for (tab, style) in &headings {
        assert_eq!(style, first, "{tab} headline typography");
    }
    let (_, rect, _) = ribbons[0];
    for (tab, other, _) in &ribbons {
        assert_eq!(*other, rect, "{tab} ribbon geometry");
    }
    let tiles: Vec<_> = ribbons
        .iter()
        .filter_map(|(tab, _, t)| t.map(|t| (tab, t)))
        .collect();
    for (tab, tile) in &tiles {
        assert!(
            (tile.height() - tiles[0].1.height()).abs() < 0.5
                && (tile.top() - tiles[0].1.top()).abs() < 0.5,
            "{tab} ribbon tile {tile:?} vs {:?}",
            tiles[0].1
        );
    }
}

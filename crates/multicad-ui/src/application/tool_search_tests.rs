//! CAD-157: the tool finder discovers export workflows by output format,
//! shows where each result lives and keeps the pending-draft guards.
use super::*;
use multicad_core::exchange::{ExportError, PrintKey, PrintReply, PrintRequest};
use std::sync::Arc;
struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Ok(())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
struct Backend;
impl crate::print::PrintBackend for Backend {
    fn preview(
        &mut self,
        _: &Document,
        _: u64,
        _: &PrintRequest,
        _: Actor,
    ) -> Result<EntityId, ExportError> {
        Ok(EntityId::new())
    }
    fn write(
        &mut self,
        _: &Document,
        _: u64,
        _: &PrintRequest,
        _: &PrintKey,
        _: &std::path::Path,
        _: Actor,
    ) -> Result<EntityId, ExportError> {
        Ok(EntityId::new())
    }
    fn cancel(&mut self, _: EntityId) -> bool {
        true
    }
    fn poll(&mut self) -> Option<PrintReply> {
        None
    }
    fn pending(&self) -> bool {
        false
    }
}
fn app() -> Application {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    app.set_print_backends(Arc::new(|| Box::new(Backend)))
        .unwrap();
    app
}
fn frame(ctx: &egui::Context, app: &mut Application, events: Vec<egui::Event>) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1360., 860.),
            )),
            events,
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    output.textures_delta.clear();
    output
}
fn enter() -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        })
        .to_vec()
}
fn search(ctx: &egui::Context, app: &mut Application, query: &str) -> Vec<String> {
    frame(ctx, app, vec![]).drop_without_applying_deltas();
    app.focus_search = true;
    app.find.clear();
    frame(ctx, app, vec![]).drop_without_applying_deltas();
    frame(ctx, app, vec![egui::Event::Text(query.into())]).drop_without_applying_deltas();
    let output = frame(ctx, app, vec![]);
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text().to_string()),
            _ => None,
        })
        .collect();
    output.drop_without_applying_deltas();
    texts
}
#[test]
fn drawing_search_opens_annotations_in_common_and_geometry_in_drafting() {
    use crate::drawings::{DrawingTool, Placement};
    let ctx = egui::Context::default();
    let mut app = app();
    app.invoke(Command::Drawing(DrawingTool::NewDocument), &[], Channel::Ui)
        .unwrap();
    app.tab = 1;
    let shown = search(&ctx, &mut app, "Text note");
    assert!(shown.iter().any(|text| text == "Drawings › Common"));
    frame(&ctx, &mut app, enter()).drop_without_applying_deltas();
    assert_eq!((app.mode, app.tab), (Mode::Drawings, 0));
    assert!(app.current_mut().drawings.pending_note_text().is_some());
    app.invoke(Command::Drawing(DrawingTool::Discard), &[], Channel::Ui)
        .unwrap();

    let shown = search(&ctx, &mut app, "Sheet line");
    assert!(shown.iter().any(|text| text == "Drawings › Drafting"));
    frame(&ctx, &mut app, enter()).drop_without_applying_deltas();
    assert_eq!((app.mode, app.tab), (Mode::Drawings, 1));
    assert!(matches!(
        app.current().drawings.placement(),
        Some(Placement::Draft {
            tool: DrawingTool::DraftLine,
            ..
        })
    ));
}

#[test]
fn missing_drawing_pdf_explains_the_disabled_result() {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = app();
    let shown = search(&ctx, &mut app, "Export as PDF");
    assert!(shown.iter().any(|text| text == "Export as PDF"));
    let output = frame(&ctx, &mut app, vec![]);
    let pdf_results = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            let label = node.label()?;
            label
                .contains("Export as PDF")
                .then(|| (label, node.is_disabled(), node.description()))
        })
        .collect::<Vec<_>>();
    assert!(
        pdf_results
            .iter()
            .any(|(_, disabled, description)| *disabled
                && *description == Some("Create a drawing before exporting PDF.")),
        "{pdf_results:?}"
    );
    output.drop_without_applying_deltas();
}

#[test]
fn stl_and_3mf_find_print_packaging_and_enter_opens_quick_3mf() {
    for query in ["STL", "3mf"] {
        let ctx = egui::Context::default();
        let mut app = app();
        app.mode = Mode::Model;
        let shown = search(&ctx, &mut app, query);
        assert!(!shown.iter().any(|t| t == "No matching tools"), "{query}");
        assert!(
            shown.iter().any(|t| t == "Preview package"),
            "{query}: {shown:?}"
        );
        assert!(
            shown.iter().any(|t| t == "Project › Export"),
            "{query} context"
        );
        frame(&ctx, &mut app, enter()).drop_without_applying_deltas();
        assert_eq!(app.mode, Mode::Export, "{query}");
        assert!(app.print_tab(), "{query} opens Project Export → Quick 3MF");
        assert!(!app.message_error, "{}", app.message);
        assert!(!app.find_open);
    }
}
#[test]
fn format_search_keeps_pending_draft_guards() {
    let ctx = egui::Context::default();
    let mut app = app();
    app.mode = Mode::Model;
    app.current_mut().editor.rows[0].name = "width".into();
    let shown = search(&ctx, &mut app, "stl");
    assert!(shown.iter().any(|t| t == "Preview package"));
    frame(&ctx, &mut app, enter()).drop_without_applying_deltas();
    assert_eq!(app.mode, Mode::Model, "disabled results do not run");
    assert_eq!(app.current().editor.rows[0].name, "width");
    assert_eq!(app.current().session.revision(), 0);
}
#[test]
fn finder_mesh_import_opens_the_place_from_file_picker() {
    struct Picker(Arc<std::sync::atomic::AtomicBool>);
    impl crate::file_picker::FilePicker for Picker {
        fn start(&mut self, request: crate::file_picker::Request) -> Result<(), String> {
            assert_eq!(request.kind, crate::file_picker::Kind::PlaceMesh);
            self.0.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }

        fn poll(&mut self) -> Option<crate::file_picker::Reply> {
            None
        }
    }

    let ctx = egui::Context::default();
    let mut app = app();
    app.mode = Mode::Model;
    app.set_model_backends(Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    let picker_started = Arc::new(std::sync::atomic::AtomicBool::new(false));
    app.set_file_picker(Box::new(Picker(picker_started.clone())));
    assert!(app.enabled(Command::Extension("place-from-file")));
    let shown = search(&ctx, &mut app, "Place from file");
    assert!(shown.iter().any(|label| label == "Place from file"));
    frame(&ctx, &mut app, enter()).drop_without_applying_deltas();
    assert!(matches!(app.file_action, Some(FileAction::PlaceMesh)));
    assert!(picker_started.load(std::sync::atomic::Ordering::Relaxed));
    assert_eq!(app.current().session.revision(), 0);
    assert!(!app.message_error, "{}", app.message);
}

#[test]
fn every_named_format_routes_to_an_implemented_export_workflow_with_context() {
    let app = app();
    for format in [
        "STL", "3MF", "STEP", "stp", "OBJ", "PDF", "DXF", "GLB", "gltf",
    ] {
        let results = app.registry.search(format);
        assert!(
            results.iter().any(|tool| tool.id == "export-set"),
            "{format} reaches export sets"
        );
        if matches!(format, "STEP" | "stp") {
            assert!(results.iter().any(|tool| tool.id == "export-sheet-step"));
        }
        if matches!(format, "STL" | "3MF") {
            assert!(
                results
                    .iter()
                    .any(|tool| { tool.action == Command::Extension("place-from-file") }),
                "{format} reaches mesh import"
            );
        }
        for tool in &results {
            assert!(
                !matches!(tool.action, Command::Extension(_))
                    || tool.id.starts_with("import-")
                    || matches!(
                        tool.action,
                        Command::Extension("drawing-pdf" | "place-from-file")
                    ),
                "{format} offers placeholder {}",
                tool.id
            );
        }
        let note = crate::tool_search::note(format, "export-set").unwrap();
        assert!(
            note.starts_with(&format!("{}:", format.to_uppercase()))
                || matches!(format, "stp" | "gltf")
        );
    }
    assert_eq!(app.registry.search("PDF")[0].id, "export-set");
    assert_eq!(app.registry.search("Export as PDF")[0].id, "drawing-pdf");
    assert_eq!(
        app.registry.location(Command::Extension("drawing-pdf")),
        Some((Mode::Drawings, "Common"))
    );
    assert_eq!(
        app.registry
            .location(Command::Export(crate::exchange::ExportTool::NewSet)),
        Some((Mode::Parameters, "Export"))
    );
    assert_eq!(
        app.registry
            .location(Command::Print(crate::print::PrintTool::Preview)),
        Some((Mode::Parameters, "Export"))
    );
    assert!(
        app.registry
            .search("export")
            .iter()
            .any(|tool| tool.id == "print-preview"),
        "searching export surfaces print packaging"
    );
    assert!(
        crate::tool_search::note("stl", "print-preview")
            .unwrap()
            .contains("STL per Part")
    );
    // The retired placeholders no longer appear as disabled STEP/OBJ, DXF/PDF.
    assert!(app.registry.tool("export-3d").is_none());
    assert!(app.registry.tool("export-2d").is_none());
}
#[test]
fn choosing_an_export_set_route_opens_project_export() {
    let mut app = app();
    app.mode = Mode::Model;
    let tool = *app
        .registry
        .search("step")
        .into_iter()
        .find(|tool| tool.id == "export-set")
        .unwrap();
    assert!(app.enabled(tool.action));
    app.execute(tool.action, &[], Channel::Ui);
    assert!(!app.message_error, "{}", app.message);
    assert_eq!((app.mode, app.tab), (Mode::Export, 0));
}

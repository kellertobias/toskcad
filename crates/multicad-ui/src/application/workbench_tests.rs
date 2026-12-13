//! CAD-162: starting a specialized tool keeps its originating workbench
//! through configuration, Apply and Cancel; intentional top-level
//! transitions such as Finish Sketch → Model stay intact.
use super::*;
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
impl crate::viewport::SceneBackend for Backend {
    fn request(&mut self, _: &Document, _: crate::viewport::SceneStamp) -> Result<(), String> {
        Ok(())
    }
    fn poll(&mut self) -> Option<crate::viewport::SceneReply> {
        None
    }
}
fn app() -> Application {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(Backend)));
    app
}
fn tab_index(app: &Application, mode: Mode, title: &str) -> usize {
    app.registry
        .workspace(mode)
        .tabs
        .iter()
        .position(|tab| tab.title == title)
        .unwrap()
}
fn action(app: &Application, id: &str) -> Command {
    app.registry.tool(id).unwrap().action
}
#[test]
fn placement_keeps_mechanical_while_motion_tools_route_to_motion_without_edits() {
    for id in [
        "place-component",
        "relationship",
        "joint-motion",
        "interference",
        "motion-range",
    ] {
        let mut app = app();
        app.mode = Mode::Model;
        let mechanical = tab_index(&app, Mode::Model, "Mechanical");
        app.tab = mechanical;
        let before = app.current().session.document().clone();
        app.invoke(action(&app, id), &[], Channel::Ui).unwrap();
        let destination = if id == "place-component" {
            (Mode::Model, mechanical)
        } else {
            (Mode::Motion, 0)
        };
        assert_eq!((app.mode, app.tab), destination, "{id}");
        if id == "joint-motion" {
            assert!(!app.current().sketch.model_active());
            assert!(!app.enabled(Command::Apply));
        } else {
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        assert_eq!(app.current().session.document(), &before, "{id}");
        assert_eq!(app.current().session.revision(), 0, "{id}");
        assert_eq!((app.mode, app.tab), destination, "{id}");
    }
}
/// Window/Door additionally need an applied wall; they share this path.
const SPECIALIZED: [(&str, &str); 12] = [
    ("Architecture", "wall"),
    ("Architecture", "level"),
    ("Architecture", "plant"),
    ("Architecture", "equipment"),
    ("Wood", "panel"),
    ("Wood", "drill"),
    ("Metal", "sheet"),
    ("Metal", "tube"),
    ("Mechanical", "thread"),
    ("Mechanical", "gear"),
    ("Other", "fdm-bridge"),
    ("Other", "fdm-support"),
];
#[test]
fn specialized_model_tools_keep_their_workbench_through_cancel_and_restart() {
    for (title, id) in SPECIALIZED {
        let mut app = app();
        app.mode = Mode::Model;
        let tab = tab_index(&app, Mode::Model, title);
        app.tab = tab;
        let command = match id {
            "equipment" => Command::EquipmentPreset(multicad_core::equipment::Kind::Refrigerator),
            "plant" => Command::PlantPreset(multicad_core::plants::PlantKind::Tree),
            _ => action(&app, id),
        };
        app.invoke(command, &[], Channel::Ui)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!((app.mode, app.tab), (Mode::Model, tab), "{id} on open");
        assert!(app.current().sketch.model_active(), "{id} form open");
        assert!(
            app.tool_active(command),
            "{id} highlighted while configured"
        );
        // Another tool on the same tab is not highlighted.
        for (_, other) in SPECIALIZED.iter().filter(|(t, o)| *t == title && *o != id) {
            assert!(!app.tool_active(action(&app, other)), "{other} vs {id}");
        }
        app.invoke(Command::Discard, &[], Channel::Ui)
            .unwrap_or_else(|e| panic!("{id} cancel: {e}"));
        assert!(!app.current().sketch.model_active(), "{id} cancelled");
        assert_eq!((app.mode, app.tab), (Mode::Model, tab), "{id} after Cancel");
        assert!(!app.tool_active(command), "no stale highlight after Cancel");
        // A repeated operation starts on the same workbench without navigation.
        app.invoke(command, &[], Channel::Ui).unwrap();
        assert_eq!((app.mode, app.tab), (Mode::Model, tab), "{id} repeated");
        // Apply keeps the workbench whether it commits or reports invalid input.
        let _ = app.invoke(Command::Apply, &[], Channel::Ui);
        assert_eq!((app.mode, app.tab), (Mode::Model, tab), "{id} after Apply");
    }
}
#[test]
fn search_or_command_entry_opens_the_tools_workbench_instead_of_common() {
    let mut app = app();
    app.mode = Mode::Model;
    app.tab = 0;
    app.invoke(action(&app, "panel"), &[], Channel::CommandLine)
        .unwrap();
    assert_eq!(app.tab, tab_index(&app, Mode::Model, "Wood"));
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    // Sketch → Room offers Wall too; the Model workbench offering it opens.
    app.mode = Mode::Sketch;
    app.tab = tab_index(&app, Mode::Sketch, "Room");
    app.invoke(action(&app, "wall"), &[], Channel::Ui).unwrap();
    assert_eq!(
        (app.mode, app.tab),
        (Mode::Model, tab_index(&app, Mode::Model, "Architecture"))
    );
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    // Common tools still open on Common.
    app.tab = tab_index(&app, Mode::Model, "Wood");
    app.invoke(action(&app, "box"), &[], Channel::Ui).unwrap();
    assert_eq!(app.tab, 0);
}
#[test]
fn wood_and_hardware_presets_route_and_cancel_without_replacing_pending_inputs() {
    use crate::wood_navigation::Preset;
    for preset in Preset::ALL {
        let mut app = app();
        app.mode = Mode::Model;
        let before = app.current().session.document().clone();
        let command = app.registry.resolve(preset.id()).unwrap().action;
        app.invoke(command, &[], Channel::CommandLine).unwrap();
        let title = if preset == Preset::Hardware {
            "Mechanical"
        } else {
            "Wood"
        };
        assert_eq!(app.tab, tab_index(&app, Mode::Model, title));
        assert!(app.tool_active(command));
        assert!(app.invoke(action(&app, "panel"), &[], Channel::Ui).is_err());
        assert!(app.tool_active(command));
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(!app.tool_active(command));
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
    }
}
#[test]
fn wood_machining_inspectors_show_only_variants_of_the_active_family() {
    use crate::wood_navigation::Preset;
    fn frame(
        app: &mut Application,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut output = ctx.run_ui(
            egui::RawInput {
                focused: true,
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
    let mut app = app();
    app.mode = Mode::Model;
    let before = app.current().session.document().clone();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let known = [
        "Round hole",
        "System 32",
        "Elongated hole",
        "Groove",
        "Stopped groove",
        "Rabbet",
        "Pocket",
    ];
    for (preset, variants) in [
        (
            Preset::Drill,
            &["Round hole", "System 32", "Elongated hole"][..],
        ),
        (Preset::Groove, &["Groove", "Stopped groove", "Rabbet"][..]),
        (Preset::Pocket, &[][..]),
    ] {
        let command = Command::WoodPreset(preset);
        app.invoke(command, &[], Channel::Ui).unwrap();
        frame(&mut app, &ctx, vec![]).drop_without_applying_deltas();
        let out = frame(&mut app, &ctx, vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let radios: Vec<_> = nodes
            .iter()
            .filter_map(|(_, node)| {
                let label = node.label()?;
                (node.role() == egui::accesskit::Role::RadioButton && known.contains(&label))
                    .then_some(label)
            })
            .map(str::to_owned)
            .collect();
        out.drop_without_applying_deltas();
        assert_eq!(radios.len(), variants.len(), "{preset:?}: {radios:?}");
        assert!(
            variants
                .iter()
                .all(|variant| radios.iter().any(|found| found == variant))
        );
        assert!(app.tool_active(command));
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(!app.tool_active(command));
        assert_eq!(app.current().session.document(), &before);
    }
}
#[test]
fn drawing_common_and_drafting_tools_keep_their_workbench() {
    let mut app = app();
    app.invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
        .unwrap();
    app.invoke(action(&app, "drawing-new"), &[], Channel::Ui)
        .unwrap();
    assert_eq!(app.tab, 0);
    for (title, id) in [("Common", "drawing-note"), ("Drafting", "draft-line")] {
        let tab = tab_index(&app, Mode::Drawings, title);
        app.tab = tab;
        let command = action(&app, id);
        app.invoke(command, &[], Channel::Ui)
            .unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!((app.mode, app.tab), (Mode::Drawings, tab), "{id} on open");
        assert!(app.tool_active(command), "{id} highlighted");
        app.invoke(action(&app, "page-discard"), &[], Channel::Ui)
            .unwrap();
        assert_eq!(app.tab, tab, "{id} after page Discard");
        assert!(!app.tool_active(command));
        app.invoke(command, &[], Channel::Ui).unwrap();
        // Text note and Sheet line first wait for placement on the paper.
        let drawings = &mut app.current_mut().drawings;
        if let Some(text) = drawings.pending_note_text() {
            *text = "Note".into();
            drawings.finish_placement().unwrap();
        } else {
            drawings.placement_click([60., 60.], false).unwrap();
            drawings.placement_click([90., 60.], false).unwrap();
        }
        assert!(app.current().drawings.dirty(), "{id} placed");
        let place_hardware = action(&app, "place-hardware");
        assert!(
            app.invoke(place_hardware, &[], Channel::CommandLine)
                .is_err()
        );
        assert_eq!((app.mode, app.tab), (Mode::Drawings, tab));
        assert!(app.current().drawings.dirty());
        assert!(!app.current().sketch.symbol_active());
        app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
        assert_eq!(
            (app.mode, app.tab),
            (Mode::Drawings, tab),
            "{id} after Apply"
        );
        app.invoke(command, &[], Channel::Ui).unwrap();
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert_eq!(app.tab, tab, "{id} after Cancel");
    }
}
#[test]
fn finish_sketch_still_moves_to_model_common_and_drafts_still_guard_tools() {
    let mut app = app();
    app.mode = Mode::Sketch;
    app.invoke(Command::NewSketch, &["xy"], Channel::Ui)
        .unwrap();
    app.tab = tab_index(&app, Mode::Sketch, "Edit");
    app.invoke(Command::FinishSketch, &[], Channel::Ui).unwrap();
    assert_eq!((app.mode, app.tab), (Mode::Model, 0));
    // A pending parameter draft still blocks specialized tools.
    app.mode = Mode::Model;
    app.tab = tab_index(&app, Mode::Model, "Wood");
    let p = app.current_mut();
    p.editor.rows.last_mut().unwrap().name = "width".into();
    assert!(app.current().editor.dirty());
    assert!(app.invoke(action(&app, "panel"), &[], Channel::Ui).is_err());
    assert_eq!(app.tab, tab_index(&app, Mode::Model, "Wood"));
}

#[test]
fn legacy_fdm_recall_and_type_specific_aliases_route_to_other_without_source_edits() {
    for title in ["FDM", "FDM aids", "Other"] {
        let mut app = app();
        let before = app.current().session.document().clone();
        app.current_mut().view = crate::recent_projects::RecentView {
            mode: Mode::Model,
            workspace: title.into(),
            ..Default::default()
        };
        app.restore_current_view();
        assert_eq!(app.tab, tab_index(&app, Mode::Model, "Other"));
        assert_eq!(app.current().session.document(), &before);
    }
    let registry = app().registry;
    for retired in ["fdm-aid", "breakaway-tab", "fdm-tab", "tab", "fdm"] {
        assert!(registry.resolve(retired).is_none(), "{retired}");
    }
    assert!(registry.search("breakaway tab").is_empty());
    for (alias, kind) in [
        ("bridge", multicad_core::model::AidKind::Bridge),
        ("support", multicad_core::model::AidKind::Support),
    ] {
        let mut app = app();
        app.mode = Mode::Model;
        let before = app.current().session.document().clone();
        let command = app.registry.resolve(alias).unwrap().action;
        app.invoke(command, &[], Channel::CommandLine).unwrap();
        assert_eq!(app.tab, tab_index(&app, Mode::Model, "Other"));
        assert_eq!(app.current().sketch.fdm_aid_kind(), Some(kind));
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert_eq!(app.current().session.document(), &before);
    }
}

#[test]
fn compatibility_placement_uses_global_library_on_each_model_workbench_without_edits() {
    for title in ["Common", "Wood", "Mechanical"] {
        let mut app = app();
        app.mode = Mode::Model;
        let tab = tab_index(&app, Mode::Model, title);
        app.tab = tab;
        let before = app.current().session.document().clone();
        app.invoke(action(&app, "place-component"), &[], Channel::CommandLine)
            .unwrap();
        assert!(app.current().sketch.symbol_library_active(), "{title}");
        assert!(!app.current().sketch.hierarchy_tool_active());
        assert!(
            !app.current().sketch.has_pending_edits(),
            "Library is source neutral"
        );
        assert_eq!((app.mode, app.tab), (Mode::Model, tab));
        assert_eq!(app.current().session.document(), &before);
        assert!(app.enabled(Command::Discard));
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(!app.current().sketch.symbol_active());
        assert_eq!((app.mode, app.tab), (Mode::Model, tab));
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
        assert!(!app.current().session.can_undo());
    }
}
#[test]
fn compatibility_create_assembly_uses_same_tree_inspector_and_global_discard_on_each_workbench() {
    for title in ["Common", "Wood", "Mechanical"] {
        let mut app = app();
        app.mode = Mode::Model;
        let tab = tab_index(&app, Mode::Model, title);
        app.tab = tab;
        let before = app.current().session.document().clone();
        app.invoke(action(&app, "create-assembly"), &[], Channel::CommandLine)
            .unwrap();
        assert!(app.current().sketch.hierarchy_tool_active(), "{title}");
        assert!(
            !app.current().sketch.model_active(),
            "no parallel AssemblyController form"
        );
        assert!(app.current().sketch.has_pending_edits());
        assert!(!app.enabled(Command::Parameter));
        assert!(app.invoke(Command::Parameter, &[], Channel::Ui).is_err());
        assert!(app.enabled(Command::Discard));
        assert_eq!((app.mode, app.tab), (Mode::Model, tab));
        assert_eq!(app.current().session.document(), &before);
        app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        assert!(!app.current().sketch.hierarchy_tool_active());
        assert!(!app.current().sketch.has_pending_edits());
        assert_eq!((app.mode, app.tab), (Mode::Model, tab));
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
        assert!(!app.current().session.can_undo());
    }
}

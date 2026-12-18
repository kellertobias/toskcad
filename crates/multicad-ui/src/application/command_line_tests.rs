use super::{ui_harness::Harness, *};

fn sketch() -> Harness {
    let mut h = Harness::new(Document::new("Command line sketch").unwrap());
    h.app
        .invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
        .unwrap();
    h.frame(vec![]);
    h
}

fn type_in_command(h: &mut Harness, input: &str) {
    h.key(egui::Key::Backtick);
    assert!(h.ctx.text_edit_focused());
    h.frame(vec![egui::Event::Text(input.to_owned())]);
}

#[test]
fn command_line_paints_only_the_suffix_at_the_real_caret_and_tab_accepts() {
    for (prefix, suffix) in [("rec", "tangle"), ("rect", "angle")] {
        let mut h = sketch();
        let before = h.revision();
        type_in_command(&mut h, prefix);
        let field = h.ctx.memory(|m| m.focused()).unwrap();
        let output = h.render(vec![]);
        let text = |value| {
            output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(text) if text.galley.text() == value => Some(text),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing painted text {value}"))
        };
        let typed = text(prefix);
        let ghost = text(suffix);
        let caret_x = typed.pos.x + typed.galley.pos_from_cursor(typed.galley.end()).left();
        assert!((ghost.pos.x - caret_x - 1.).abs() < 1.5);
        assert!((ghost.pos.y - typed.pos.y).abs() < 1.5);
        assert_eq!(ghost.fallback_color, Color32::from_gray(128));
        assert_eq!(h.app.command, prefix);
        assert!(h.app.command_log.is_empty());
        output.drop_without_applying_deltas();

        h.key(egui::Key::Tab);
        assert_eq!(h.app.command, "rectangle");
        assert_eq!(h.ctx.memory(|m| m.focused()), Some(field));
        let cursor = egui::TextEdit::load_state(&h.ctx, field)
            .unwrap()
            .cursor
            .char_range()
            .unwrap();
        assert_eq!(
            cursor.primary.index,
            egui::text::CharIndex("rectangle".len())
        );
        assert_eq!(h.app.current().sketch.tool, None);
        assert!(h.app.command_log.is_empty());
        assert_eq!(h.revision(), before);

        h.key(egui::Key::Enter);
        assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Rectangle));
        assert!(h.app.command.is_empty());
        assert_eq!(h.app.command_log.len(), 1);
        assert_eq!(h.app.command_log.back().unwrap().input, "rectangle");
        assert_eq!(h.revision(), before);
    }
}

#[test]
fn command_line_echoes_ribbon_and_actual_rectangle_shortcut_without_overwriting_input() {
    let mut h = sketch();
    type_in_command(&mut h, "unfinished");
    h.click_label("Line");
    assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Line));
    assert_eq!(h.app.command, "unfinished");
    assert_eq!(h.app.command_log.back().unwrap().input, "line");
    assert!(h.texts().iter().any(|text| text.starts_with("> line ·")));

    h.key(egui::Key::R);
    assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Rectangle));
    assert_eq!(h.app.command, "unfinished");
    assert_eq!(h.app.command_log.len(), 2);
    assert_eq!(h.app.command_log.back().unwrap().input, "rectangle");
    assert!(
        h.texts()
            .iter()
            .any(|text| text.starts_with("> rectangle ·"))
    );

    h.click_label("File");
    h.click_label("Examples…");
    assert_eq!(h.app.command, "unfinished");
    assert_eq!(h.app.command_log.len(), 3);
    assert_eq!(h.app.command_log.back().unwrap().input, "examples");
}

#[test]
fn command_line_completes_and_launches_a_native_model_tool_in_context() {
    let mut h = Harness::new(Document::new("Command line model").unwrap());
    h.app.command = "rect".into();
    assert_eq!(
        h.app.command_completion(),
        None,
        "there is no active sketch"
    );
    h.app.command.clear();

    type_in_command(&mut h, "ext");
    assert!(h.texts().iter().any(|text| text == "rude"));
    h.key(egui::Key::Tab);
    assert_eq!(h.app.command, "extrude");
    assert!(h.ctx.text_edit_focused());
    assert!(!h.app.current().sketch.model_active());
    h.key(egui::Key::Enter);
    assert!(h.app.current().sketch.model_active());
    let record = h.app.command_log.back().unwrap();
    assert_eq!(record.input, "extrude");
    assert!(!record.error, "{}", record.result);
}

#[test]
fn command_line_suppresses_completion_when_the_caret_is_inside_the_name() {
    let mut h = sketch();
    type_in_command(&mut h, "rec");
    h.key(egui::Key::ArrowLeft);
    assert!(!h.texts().iter().any(|text| text == "tangle"));
    h.key(egui::Key::Tab);
    assert_eq!(h.app.command, "rec");
    assert!(h.app.command_log.is_empty());
}

#[test]
fn command_line_replays_the_simulation_tab_without_starting_joint_motion() {
    let mut h = Harness::new(Document::new("Command line simulation").unwrap());
    h.click_label("Simulation");
    let echo = h.app.command_log.back().unwrap().input.clone();
    assert_eq!(echo, "Simulation");
    h.click_label("Model");
    assert_eq!(h.app.mode, Mode::Model);
    h.app.submit_line(echo);
    assert_eq!(h.app.mode, Mode::Motion);
    assert!(!h.app.command_log.back().unwrap().error);
}

#[test]
fn command_discovery_is_read_only_and_reports_unknown_names() {
    let mut h = Harness::new(Document::new("Commands").unwrap());
    let revision = h.revision();
    for (line, expected) in [
        ("commands box", "box · "),
        ("help box", "box"),
        ("help rectangle", "rect <x1>"),
    ] {
        h.app.submit_line(line.into());
        let record = h.app.command_log.back().unwrap();
        assert!(
            !record.error && record.result.to_lowercase().contains(expected),
            "{line} => {}",
            record.result
        );
        assert!(h.app.command_history_open);
    }
    h.app.submit_line("help never-a-command".into());
    assert!(h.app.command_log.back().unwrap().error);
    assert_eq!(h.revision(), revision);
}

fn run(h: &mut Harness, input: &str) {
    h.app.submit_line(input.into());
    let record = h.app.command_log.back().unwrap();
    assert!(!record.error, "{input} => {}", record.result);
}

fn wait_for_preview(h: &mut Harness) -> [[f64; 3]; 2] {
    h.until("native command preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_preview_scene(&p.session, &p.resources)
        .unwrap()
        .world_bounds()
        .unwrap()
}

#[test]
fn command_box_rotates_in_its_plane_applies_once_and_undo_restores_the_document() {
    let mut h = Harness::new(Document::new("Box").unwrap());
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    type_in_command(&mut h, "box 1 2 3 4 5 6 xy 90deg cm");
    h.key(egui::Key::Enter);
    let record = h.app.command_log.back().unwrap();
    assert!(!record.error, "{}", record.result);
    let bounds = wait_for_preview(&mut h);
    for (actual, expected) in bounds
        .into_iter()
        .flatten()
        .zip([-40., 20., 30., 10., 60., 90.])
    {
        assert!((actual - expected).abs() < 1e-6, "{bounds:?}");
    }
    assert_eq!(h.revision(), revision);
    h.frame(vec![egui::Event::Text("apply".into())]);
    h.key(egui::Key::Enter);
    assert_eq!(h.revision(), revision + 1);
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
    let after = h.app.current().session.document().clone();
    run(&mut h, "undo");
    assert_eq!(h.app.current().session.document(), &before);
    run(&mut h, "redo");
    assert_eq!(h.app.current().session.document(), &after);
}

#[test]
fn command_cylinder_and_sphere_preview_with_units_and_discard_without_edits() {
    let mut h = Harness::new(Document::new("Round").unwrap());
    let revision = h.revision();
    for (line, axis, minimum, maximum) in [
        ("cylinder 10mm 0 0 1 2 yz in", 0, 10., 60.8),
        ("cylinder 0 10 0 2 5 xz 1rad", 1, 5., 10.),
        ("sphere 1 2 3 0.5 cm", 2, 25., 35.),
    ] {
        run(&mut h, line);
        let bounds = wait_for_preview(&mut h);
        assert!(
            (bounds[0][axis] - minimum).abs() < 0.01 && (bounds[1][axis] - maximum).abs() < 0.01,
            "{bounds:?}"
        );
        run(&mut h, "discard");
        assert!(!h.app.current().sketch.model_active());
        assert_eq!(h.revision(), revision);
    }
}

#[test]
fn command_invalid_primitives_leave_active_sketch_and_document_intact() {
    let mut h = sketch();
    let revision = h.revision();
    for line in [
        "box 0 0",
        "sphere 0 0 0 -1",
        "cylinder 0 0 0 2 0",
        "box 0 0 0 1 2 3 xy yz",
        "box 0 0 0 1 2 3 in cm",
        "sphere 0 0 0 =missing",
        "box 0 0 0 1 2 3 NaN",
    ] {
        h.app.submit_line(line.into());
        assert!(h.app.command_log.back().unwrap().error, "{line}");
        assert_eq!(h.app.mode, Mode::Sketch);
        assert!(!h.app.current().sketch.model_active());
        assert_eq!(h.revision(), revision);
    }
}

#[test]
fn command_project_selection_rejects_duplicate_names_and_accepts_explicit_ids() {
    let mut h = Harness::new(Document::new("Tool room").unwrap());
    h.app
        .projects
        .push(Project::new(Document::new("Tool room").unwrap()).unwrap());
    run(&mut h, "list projects");
    let id = h.app.projects[1].local_id;
    assert!(h.app.message.contains(&id.to_string()));
    h.app.submit_line("use-project Tool room".into());
    assert!(h.app.command_log.back().unwrap().error && h.app.message.contains("Ambiguous"));
    assert_eq!(h.app.active, 0);
    run(&mut h, &format!("use-project {id}"));
    assert_eq!(h.app.active, 1);
    run(&mut h, "use-project #1");
    assert_eq!(h.app.active, 0);
}

#[test]
fn command_reopens_a_named_sketch_and_edits_constraints_without_pointer_input() {
    let mut h = sketch();
    run(&mut h, "line 0 0 25 0");
    let id = h.app.current().sketch.selected.unwrap();
    let name = h
        .app
        .current()
        .session
        .document()
        .get(id)
        .unwrap()
        .name
        .clone();
    run(&mut h, "finish-sketch");
    run(&mut h, "list sketches");
    assert!(h.app.message.contains(&name));
    run(&mut h, &format!("open-sketch {name}"));
    run(&mut h, &format!("pick sketch {name}"));
    assert_eq!(h.app.mode, Mode::Model);
    assert!(!h.app.current().sketch.editing);
    h.app.submit_line("pick curve 1".into());
    assert!(h.app.command_log.back().unwrap().error);
    run(&mut h, &format!("open-sketch {id}"));
    run(&mut h, "list entities");
    assert!(h.app.message.contains("curve 1 · Line"));
    run(&mut h, "pick point 1,2");
    run(&mut h, "pick curve 1");
    h.frame(vec![]);
    let revision = h.revision();
    run(&mut h, "constrain length 45 mm");
    run(&mut h, "preview");
    assert_eq!(h.revision(), revision);
    run(&mut h, "apply");
    assert_eq!(h.revision(), revision + 1);
    let constraint = h
        .app
        .current()
        .sketch
        .canonical_source(h.app.current().session.document(), id)
        .sketch
        .constraints
        .last()
        .unwrap()
        .id;
    run(&mut h, "list constraints");
    assert!(h.app.message.contains(&constraint.to_string()));
    run(&mut h, &format!("pick constraint {constraint}"));
    h.frame(vec![]);
    h.app.submit_line("delete".into());
    assert!(h.app.command_log.back().unwrap().error);
    assert_eq!(h.revision(), revision + 1);
    run(&mut h, "constrain value 31");
    run(&mut h, "discard");
    assert_eq!(h.revision(), revision + 1);
    run(&mut h, &format!("pick constraint {constraint}"));
    run(&mut h, "constrain remove");
    run(&mut h, "apply");
    run(&mut h, "list constraints");
    assert!(!h.app.message.contains(&constraint.to_string()));
    run(&mut h, "undo");
    run(&mut h, "list constraints");
    assert!(h.app.message.contains(&constraint.to_string()));
}

#[test]
fn command_topology_uses_current_native_references_and_rejects_missing_ordinals() {
    let mut h = Harness::new(Document::new("Selections").unwrap());
    run(&mut h, "box 0 0 0 100 60 20");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    h.until("applied native box", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let owner = h.app.current().scene.visible().unwrap().instances()[0].id;
    run(&mut h, &format!("pick part {owner}"));
    for kind in ["edges", "vertices", "faces"] {
        run(&mut h, &format!("list {kind} {owner}"));
        let command = h
            .app
            .message
            .lines()
            .next()
            .unwrap()
            .split(" · ")
            .next()
            .unwrap()
            .to_string();
        run(&mut h, &command);
        assert_eq!(h.app.current().sketch.selected_solid(), Some(owner));
        h.app.submit_line(format!("pick face {owner} 4294967295"));
        assert!(h.app.command_log.back().unwrap().error);
    }
    run(&mut h, "place");
    assert!(h.app.current().sketch.topology_move_active());
    run(&mut h, "discard");
}

#[test]
fn command_manual_constraint_examples_preview_and_apply_in_one_transaction() {
    for (setup, selection, command) in [
        ("line 0 0 25 0", "pick point 1", "constrain fix"),
        (
            "line 0 0 25 0;line 26 1 36 10",
            "pick point 2,3",
            "constrain coincident",
        ),
        ("line 0 0 25 1", "pick curve 1", "constrain horizontal"),
        ("line 0 0 1 25", "pick curve 1", "constrain vertical"),
        (
            "line 0 0 25 0;line 0 10 20 11",
            "pick curve 1,2",
            "constrain parallel",
        ),
        (
            "line 0 0 25 0;line 5 5 6 25",
            "pick curve 1,2",
            "constrain perpendicular",
        ),
        (
            "line 0 0 25 0;circle 12 6 5",
            "pick curve 1,2",
            "constrain tangent",
        ),
        (
            "line 0 0 25 0;line 0 10 20 10",
            "pick curve 1,2",
            "constrain equal",
        ),
        (
            "line -5 1 6 1;line 0 -10 0 10",
            "pick mixed point:1,point:2,curve:2",
            "constrain symmetry",
        ),
        (
            "line 0 0 25 0",
            "pick point 1,2",
            "constrain distance 30 mm",
        ),
        ("line 0 0 25 0", "pick curve 1", "constrain length 45 mm"),
        ("circle 0 0 10", "pick curve 1", "constrain radius 12 mm"),
        ("circle 0 0 10", "pick curve 1", "constrain diameter 24 mm"),
        (
            "line 0 0 25 0;line 5 5 6 25",
            "pick curve 1,2",
            "constrain angle 75 deg",
        ),
    ] {
        let mut h = sketch();
        for line in setup.split(';') {
            run(&mut h, line);
        }
        h.until("sketch solution", |app| {
            let sketch = &app.current().sketch;
            sketch.solved_for_tests(sketch.selected.unwrap()).is_some()
        });
        run(&mut h, selection);
        h.frame(vec![]);
        let before = h.revision();
        run(&mut h, command);
        assert_eq!(h.revision(), before);
        run(&mut h, "apply");
        assert_eq!(h.revision(), before + 1);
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
}

#[test]
fn command_selections_cannot_interrupt_measurement() {
    let mut h = Harness::new(Document::new("Measure").unwrap());
    run(&mut h, "measure");
    run(&mut h, "list sketches");
    for line in [
        "open-sketch S",
        "pick part A",
        "edit-feature A",
        "constrain length 10",
    ] {
        h.app.submit_line(line.into());
        assert!(
            h.app.command_log.back().unwrap().error && h.app.message.contains("Close Measure"),
            "{}",
            h.app.message
        );
        assert!(h.app.current().sketch.measurement.active());
    }
}

fn control(h: &mut Harness, input: &str) -> Result<String, String> {
    run(h, input);
    h.until("local control command", |app| app.control_command.is_none());
    let record = h
        .app
        .command_log
        .iter()
        .rev()
        .find(|r| r.input == input)
        .unwrap();
    if record.error {
        Err(record.result.clone())
    } else {
        Ok(record.result.clone())
    }
}

#[test]
fn command_sets_native_fields_and_rejects_missing_or_foreign_targets() {
    let mut h = Harness::new(Document::new("Control").unwrap());
    run(&mut h, "box");
    wait_for_preview(&mut h);
    let list = control(&mut h, "controls Width along U").unwrap();
    assert!(list.contains("Width along U"), "{list}");
    assert!(control(&mut h, "set Not an input = 90").is_err());
    control(&mut h, "set Width along U = 135").unwrap();
    let bounds = wait_for_preview(&mut h);
    assert!((bounds[1][0] - 135.).abs() < 1e-6, "{bounds:?}");
    assert!(
        h.app
            .invoke(Command::Extension("press"), &["Apply"], Channel::Mcp)
            .is_err()
    );
    let revision = h.revision();
    run(&mut h, "apply");
    assert_eq!(h.revision(), revision + 1);
}

#[test]
fn command_activates_a_named_control_without_pointer_input() {
    let mut h = Harness::new(Document::new("Control").unwrap());
    run(&mut h, "box");
    wait_for_preview(&mut h);
    let revision = h.revision();
    control(&mut h, "press Cancel").unwrap();
    h.frame(vec![]);
    assert!(!h.app.current().sketch.model_active());
    assert_eq!(h.revision(), revision);
}

#[test]
fn command_changes_menu_values_and_aborts_on_workspace_change() {
    let mut h = Harness::new(Document::new("Menus").unwrap());
    run(&mut h, "box");
    wait_for_preview(&mut h);
    control(&mut h, "choose Orientation plane = YZ").unwrap();
    let bounds = wait_for_preview(&mut h);
    assert!(
        (bounds[1][0] - 20.).abs() < 1e-6 && (bounds[1][1] - 100.).abs() < 1e-6,
        "{bounds:?}"
    );
    run(&mut h, "discard");
    run(&mut h, "controls");
    h.app.mode = Mode::Parameters;
    h.frame(vec![]);
    let record = h.app.command_log.back().unwrap();
    assert!(record.error && record.result.contains("Workspace changed"));
}

#[test]
fn command_selects_export_formats_using_the_native_recipe_menu() {
    let mut h = Harness::new(Document::new("Export").unwrap());
    run(&mut h, "export-set");
    for format in [
        "OBJ",
        "STL",
        "3MF",
        "GLB",
        "Planar DXF",
        "Drawing DXF",
        "Multi-page PDF",
        "Schedule CSV",
        "STEP",
    ] {
        control(&mut h, &format!("choose Output format = {format}")).unwrap();
        let value = control(&mut h, "controls Output format").unwrap();
        assert!(value.contains(format), "{value}");
    }
    run(&mut h, "discard");
}

#[test]
fn command_paths_preview_real_walls_and_reject_invalid_geometry_before_replacing_a_draft() {
    let mut h = Harness::new(Document::new("Plan").unwrap());
    run(&mut h, "wall");
    let revision = h.revision();
    run(&mut h, "path 0 0 4000 0 4000 3000 0 3000 closed");
    let before = wait_for_preview(&mut h);
    assert!(before[1][0] >= 4000. && before[1][1] >= 3000.);
    for invalid in [
        "path 0 0 NaN 0",
        "path 0 0 4000",
        "path 0 0 1000 1000 0 1000 1000 0 closed",
    ] {
        h.app.submit_line(invalid.into());
        assert!(h.app.command_log.back().unwrap().error, "{invalid}");
        assert_eq!(wait_for_preview(&mut h), before);
    }
    run(&mut h, "apply");
    assert_eq!(h.revision(), revision + 1);
    run(&mut h, "undo");
}

#[test]
fn command_paper_places_native_view_and_note_then_reopens_the_page() {
    use crate::drawings::guided_tests::{box_factory, boxed_document};
    let (doc, _, boxes) = boxed_document(&[[120., 40., 60.]]);
    let mut h = Harness::new(doc);
    h.app.set_drawing_backends(box_factory(boxes));
    run(&mut h, "drawings");
    run(&mut h, "drawing-new");
    run(&mut h, "drawing-add-view");
    h.until("fitted view", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|s| s.starts_with("Click the sheet to place"))
    });
    run(&mut h, "paper 110 85");
    h.until("view commit", |app| {
        !app.current().drawings.view_placement_active()
    });
    run(&mut h, "draft-line");
    run(&mut h, "paper 20 20");
    run(&mut h, "paper 70 20");
    run(&mut h, "drawing-note");
    run(&mut h, "paper 30 25 Deburr all edges");
    run(&mut h, "apply");
    let document = h.app.current().session.document();
    let book = multicad_core::drawings::books(document).next().unwrap();
    let page = &multicad_core::drawings::read(document, book).unwrap().pages[0];
    assert_eq!(page.views.len(), 1);
    assert_eq!(page.notes[0].text, "Deburr all edges");
    assert_eq!(page.notes[0].position_mm, [30., 25.]);
}

#[test]
fn command_camera_navigation_is_presentation_only() {
    let mut h = Harness::new(Document::new("Camera").unwrap());
    let revision = h.revision();
    run(&mut h, "camera top");
    let before = h.app.current().sketch.camera;
    run(&mut h, "camera orbit 15 10");
    run(&mut h, "camera pan 20 10");
    run(&mut h, "camera zoom 1.5");
    let after = h.app.current().sketch.camera;
    assert_ne!(before.yaw, after.yaw);
    assert_ne!(before.target, after.target);
    assert!((after.scale / before.scale - 1.5).abs() < 0.001);
    assert_eq!(h.revision(), revision);
}

#[test]
fn command_paper_drafting_examples_persist_real_annotations() {
    for (tool, steps) in [
        ("draft-line", "20 20;70 20"),
        ("draft-circle", "40 40;50 40"),
        ("draft-arc", "70 70;80 70;70 80"),
        ("draft-hatch", "20 20;70 20;70 40;20 40;finish"),
        ("draft-dimension", "20 20;70 20;20 35"),
    ] {
        let mut h = Harness::new(Document::new("Drafting").unwrap());
        run(&mut h, "drawing-new");
        run(&mut h, tool);
        for point in steps.split(';') {
            run(&mut h, &format!("paper {point}"));
        }
        if tool != "draft-dimension" {
            run(&mut h, "apply");
        }
        let doc = h.app.current().session.document();
        let book = multicad_core::drawings::books(doc).next().unwrap();
        let page = &multicad_core::drawings::read(doc, book).unwrap().pages[0];
        assert_eq!(page.annotations.len(), 1, "{tool}");
    }
}

fn native_box() -> (Harness, EntityId) {
    let mut h = Harness::new(Document::new("Picking").unwrap());
    run(&mut h, "box 0 0 0 80 50 20");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    h.until("canonical box", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let owner = h.app.current().scene.visible().unwrap().instances()[0].id;
    (h, owner)
}

#[test]
fn command_multiple_edge_picks_keep_the_active_treatment_and_commit_once() {
    let (mut h, owner) = native_box();
    let revision = h.revision();
    run(&mut h, &format!("pick part {owner}"));
    run(&mut h, "edge-treatment");
    run(&mut h, &format!("list edges {owner}"));
    let edges: Vec<_> = h
        .app
        .message
        .lines()
        .filter_map(|line| line.split_whitespace().nth(3))
        .map(str::to_owned)
        .collect();
    assert_eq!(edges.len(), 12);
    let command = format!("pick edge {owner} {},{}", edges[0], edges[1]);
    run(&mut h, &command);
    let model = h.app.current().sketch.model_for_tests();
    assert_eq!(model.edge_treatment_pick_captures().unwrap().len(), 2);
    for pick in [
        format!("{},{}", edges[0], edges[0]),
        format!("{},4294967295", edges[0]),
    ] {
        h.app.submit_line(format!("pick edge {owner} {pick}"));
        assert!(h.app.command_log.back().unwrap().error);
        assert_eq!(
            h.app
                .current()
                .sketch
                .model_for_tests()
                .edge_treatment_pick_captures()
                .unwrap()
                .len(),
            2
        );
    }
    run(&mut h, &format!("pick edge {owner} {}", edges[0]));
    run(&mut h, "preview");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    assert_eq!(h.revision(), revision + 1);
    run(&mut h, "undo");
}

#[test]
fn command_selects_a_face_after_extrude_is_already_open() {
    let (mut h, owner) = native_box();
    let revision = h.revision();
    run(&mut h, "extrude");
    run(&mut h, &format!("list faces {owner}"));
    let face = h
        .app
        .message
        .lines()
        .next()
        .unwrap()
        .split(" · ")
        .next()
        .unwrap()
        .to_string();
    run(&mut h, &face);
    run(&mut h, "preview");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    assert_eq!(h.revision(), revision + 1);
}

#[test]
fn command_transforms_and_patterns_use_selected_curves_and_preview() {
    for operation in [
        "smove 2 3",
        "srotate 0 0 45",
        "smirror 0 0 vertical",
        "offset -3",
        "expand 3",
        "array 20 0 3",
        "polar-array 0 0 90 4",
    ] {
        let mut h = sketch();
        run(&mut h, "line 5 5 15 5");
        wait_for_command_sketch(&mut h);
        run(&mut h, "pick curve 1");
        let before = h.revision();
        run(&mut h, operation);
        run(&mut h, "preview");
        assert_eq!(h.revision(), before);
        run(&mut h, "apply");
        assert_eq!(h.revision(), before + 1);
        run(&mut h, "undo");
    }
}

fn wait_for_command_sketch(h: &mut Harness) {
    h.until("sketch solution", |app| {
        let sketch = &app.current().sketch;
        sketch.solved_for_tests(sketch.selected.unwrap()).is_some()
    });
    h.frame(vec![]);
}

#[test]
fn command_trim_extend_preserve_boundary_order() {
    for (x, operation) in [(5, "trim 8 0"), (15, "extend end")] {
        let mut h = sketch();
        run(&mut h, "line 0 0 10 0");
        run(&mut h, &format!("line {x} -5 {x} 5"));
        wait_for_command_sketch(&mut h);
        run(&mut h, "pick curve 1,2");
        let before = h.revision();
        run(&mut h, operation);
        run(&mut h, "preview");
        run(&mut h, "apply");
        assert_eq!(h.revision(), before + 1);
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
}

#[test]
fn command_corner_and_text_edits_commit_with_actor_and_undo() {
    for tool in ["sketch-fillet", "sketch-chamfer"] {
        let mut h = sketch();
        run(&mut h, "rect 0 0 40 20");
        wait_for_command_sketch(&mut h);
        let before = h.revision();
        run(&mut h, "pick point 2");
        h.app.submit_line(format!("{tool} 300"));
        assert!(h.app.message_error);
        assert_eq!(h.revision(), before);
        run(&mut h, &format!("{tool} 3"));
        assert_eq!(h.revision(), before + 1);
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
        run(&mut h, "undo");
    }
    let mut h = Harness::new(Document::new("Label").unwrap());
    run(&mut h, "new-sketch xz 8 30");
    for line in [
        "text 12 20 5 Machine base",
        "text edit 1 10 5 4 font=hack angle=90 anchor=top-left align=left Rev A",
        "text remove 1",
    ] {
        wait_for_command_sketch(&mut h);
        let before = h.revision();
        run(&mut h, line);
        assert_eq!(h.revision(), before + 1);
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
}

#[test]
fn command_metadata_fields_have_distinct_names() {
    let mut h = Harness::new(Document::new("Sample").unwrap());
    run(&mut h, "project-mode");
    control(&mut h, "set Project Name = New workbench").unwrap();
    control(&mut h, "set Project Description = A small table").unwrap();
    let rows = control(&mut h, "controls Project").unwrap();
    assert!(
        rows.contains("New workbench") && rows.contains("A small table"),
        "{rows}"
    );
}

#[test]
fn command_move_by_vertex_to_world_origin_uses_current_snap_candidates() {
    let (mut h, id) = native_box();
    run(&mut h, &format!("pick part {id}"));
    run(&mut h, "move");
    control(&mut h, "press Choose Points").unwrap();
    run(&mut h, "list snaps");
    assert!(h.app.message.contains("pick snap 2"), "{}", h.app.message);
    h.app.submit_line("pick snap 99999".into());
    assert!(h.app.message_error);
    run(&mut h, "pick snap 2");
    run(&mut h, "list snaps");
    assert!(h.app.message.contains("World origin"), "{}", h.app.message);
    run(&mut h, "pick snap 1");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
}

#[test]
fn command_in_library_is_keyboard_accessible_without_enabling_background_edits() {
    let mut h = Harness::new(Document::new("Keyboard").unwrap());
    type_in_command(&mut h, "library");
    h.key(egui::Key::Enter);
    h.frame(vec![]);
    let before = h.revision();
    for line in [
        "box 0 0 0 1 2 3",
        "set Search Library = M3",
        "controls Search Library",
    ] {
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Backtick,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }]);
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Backtick,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::CTRL,
        }]);
        assert!(h.app.dialog_command.is_some());
        h.frame(vec![egui::Event::Text(line.into())]);
        h.key(egui::Key::Enter);
        h.until("dialog command", |app| app.control_command.is_none());
        assert_eq!(h.revision(), before);
        if line.starts_with("controls") {
            assert!(
                h.app.message.contains("Search Library · M3"),
                "{}",
                h.app.message
            );
        } else if line.starts_with("set") {
            assert!(!h.app.message_error, "{}", h.app.message);
        } else {
            assert!(h.app.message_error, "{}", h.app.message);
        }
    }
}

#[test]
fn command_measure_selects_two_references_without_changing_model() {
    let (mut h, id) = native_box();
    let before = h.revision();
    run(&mut h, "measure");
    run(&mut h, &format!("list faces {id}"));
    let picks = h
        .app
        .message
        .lines()
        .take(2)
        .map(|row| row.split(" · ").next().unwrap().to_string())
        .collect::<Vec<_>>();
    assert_eq!(picks.len(), 2);
    for pick in picks {
        run(&mut h, &pick);
    }
    assert!(h.app.current().sketch.measurement.has_command_query());
    assert_eq!(h.revision(), before);
}

#[test]
fn command_native_panel_pick_and_drilling_bounds() {
    use multicad_core::model::PanelPlane;
    let (source, [bottom, side]) = super::frame_tests::wood_joint_panels(
        6.,
        [
            ("Bottom", PanelPlane::Xy, [2.; 3], 341., 231.),
            ("Side", PanelPlane::Yz, [2.; 3], 231., 300.),
        ],
    );
    let mut h = Harness::with_size(source.document().clone(), egui::vec2(1440., 1200.));
    h.until("panels", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let mut picks = vec![];
    for id in [bottom, side] {
        run(&mut h, &format!("list faces {id}"));
        let face = h
            .app
            .message
            .lines()
            .find(|line| line.to_lowercase().contains("top"))
            .unwrap_or_else(|| h.app.message.lines().next().unwrap());
        picks.push(face.split(" · ").next().unwrap().to_string());
    }
    run(&mut h, "wood-joint");
    control(&mut h, "press Fingers").unwrap();
    for pick in &picks {
        run(&mut h, pick);
    }
    run(&mut h, "preview");
    wait_for_preview(&mut h);
    run(&mut h, "discard");
    run(&mut h, &format!("pick part {bottom}"));
    run(&mut h, "drill");
    h.app.submit_line(format!("{} at -1 20", picks[0]));
    assert!(h.app.message_error);
    run(&mut h, &format!("{} at 40 20", picks[0]));
    h.app.submit_line("preview".into());
    assert!(
        h.app.message_error && h.app.message.contains("cut through"),
        "{}",
        h.app.message
    );
    control(&mut h, "set Depth = 4").unwrap();
    run(&mut h, "preview");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    assert_eq!(h.revision(), 1);
}

#[test]
fn command_places_equipment_on_floor_without_a_viewport_click() {
    use multicad_core::model::{self, LevelDefinition, length};
    let mut session = Session::new(Document::new("Laundry").unwrap()).unwrap();
    let (_, level) = model::prepare_level(
        &session,
        0,
        Actor::local(Channel::Ui),
        "Floor",
        &LevelDefinition {
            elevation: length(100.),
            height: length(2800.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(level).unwrap();
    let mut h = Harness::new(session.document().clone());
    h.until("level", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    run(&mut h, "equipment-washing-machine");
    h.app.submit_line("at wall 1 400".into());
    assert!(h.app.message_error);
    run(&mut h, "at 1000 2000");
    wait_for_preview(&mut h);
    run(&mut h, "apply");
    assert_eq!(h.revision(), 1);
}

#[test]
fn command_sets_panel_force_positions_and_load_without_using_the_diagram() {
    use multicad_core::model::PanelPlane;
    let (source, _) = super::frame_tests::wood_joint_panels(
        18.,
        [
            ("Shelf", PanelPlane::Xy, [2.; 3], 341., 231.),
            ("Side", PanelPlane::Yz, [2.; 3], 231., 300.),
        ],
    );
    let mut h = Harness::with_size(source.document().clone(), egui::vec2(1440., 1600.));
    run(&mut h, "simulation");
    control(&mut h, "press Forces").unwrap();
    assert!(h.app.force_workspace_active());
    control(&mut h, "choose Body loads = Panel bending").unwrap();
    control(&mut h, "choose Choose a horizontal panel = Shelf").unwrap();
    for field in [
        "Force position = 35",
        "Point load = 150",
        "Density = 650",
        "Elastic modulus = 7000",
        "Bending strength = 30",
        "Shear strength = 2",
    ] {
        control(&mut h, &format!("set {field}")).unwrap();
    }
    let before = h.revision();
    control(&mut h, "press Save force study").unwrap();
    assert_eq!(h.revision(), before + 1);
    let study = h
        .app
        .current()
        .session
        .document()
        .entities()
        .find_map(multicad_core::simulation::panel_study)
        .unwrap();
    assert!((study.load_position - 0.35).abs() < 1e-6);
    assert_eq!(study.load_n, 150.);
}

fn architecture_slider_center(h: &mut Harness) -> egui::Pos2 {
    h.frame(vec![]);
    let out = h.render(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let track = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == egui::accesskit::Role::Slider)
        .filter_map(|(_, n)| n.bounds())
        .find(|b| b.y1 - b.y0 > b.x1 - b.x0)
        .expect("vertical section slider");
    let center = egui::pos2(
        ((track.x0 + track.x1) * 0.5) as f32,
        ((track.y0 + track.y1) * 0.5) as f32,
    );
    assert!(viewport.contains(center) && center.x > viewport.right() - 100.);
    out.drop_without_applying_deltas();
    center
}

#[test]
fn architecture_height_slider_cuts_down_reverses_and_restores_the_model_section() {
    let (mut h, part) = native_box();
    run(&mut h, "cutaway new 40 0 0 1 0 0 Right half");
    let revision = h.revision();
    h.click_label("Architecture");
    let center = architecture_slider_center(&mut h);
    let hits = |h: &mut Harness, x, z| {
        h.frame(vec![]);
        let ray = crate::viewport::Ray::new([x, -10., z], [0., 1., 0.]).unwrap();
        crate::viewport::painted_scene(&h.ctx)
            .unwrap()
            .pick_face(ray)
            .map(|p| p.instance)
    };
    assert_eq!(hits(&mut h, 5., 18.), Some(part));
    h.click_at(center);
    assert_eq!(hits(&mut h, 5., 18.), None);
    assert_eq!(hits(&mut h, 5., 2.), Some(part));
    h.click_label("Cut height");
    assert_eq!(hits(&mut h, 5., 18.), Some(part));
    h.click_at(center);
    run(&mut h, "cutaway reverse");
    assert_eq!(hits(&mut h, 5., 18.), Some(part));
    assert_eq!(hits(&mut h, 5., 2.), None);
    h.click_label("3D");
    assert!(!h.texts().iter().any(|t| t == "Cut height"));
    h.click_label("2D");
    assert_eq!(hits(&mut h, 5., 2.), None);
    h.click_label("Wood");
    assert_eq!(hits(&mut h, 5., 18.), None);
    assert_eq!(hits(&mut h, 65., 2.), Some(part));
    assert_eq!(h.revision(), revision);
}

#[test]
fn architecture_slider_switches_axes_at_the_same_fraction_and_resets_either_side() {
    let (mut h, part) = native_box();
    let revision = h.revision();
    h.click_label("Architecture");
    let center = architecture_slider_center(&mut h);
    // Probe downwards on both sides of X = 40 and Y = 25 in the 80 × 50 box.
    let visible = |h: &mut Harness| {
        h.frame(vec![]);
        let scene = crate::viewport::painted_scene(&h.ctx).unwrap();
        [[35., 20.], [45., 20.], [35., 30.], [45., 30.]].map(|[x, y]| {
            let ray = crate::viewport::Ray::new([x, y, 30.], [0., 0., -1.]).unwrap();
            scene.pick_face(ray).is_some_and(|p| p.instance == part)
        })
    };
    h.click_label("X");
    assert_eq!(visible(&mut h), [true; 4]);
    h.click_at(center);
    assert_eq!(visible(&mut h), [true, false, true, false]);
    h.click_label("Y");
    assert_eq!(visible(&mut h), [true, true, false, false]);
    h.click_label("Cut Y");
    assert_eq!(visible(&mut h), [true; 4]);
    h.click_at(center);
    run(&mut h, "cutaway reverse");
    assert_eq!(visible(&mut h), [false, false, true, true]);
    h.click_label("X");
    assert_eq!(visible(&mut h), [false, true, false, true]);
    h.click_label("Cut X");
    assert_eq!(visible(&mut h), [true; 4]);
    h.click_label("Z");
    assert!(h.texts().iter().any(|t| t == "Cut height"));
    assert_eq!(visible(&mut h), [true; 4]);
    assert_eq!(h.revision(), revision);
}

#[test]
fn section_menu_creates_a_plane_and_retains_a_selected_scope() {
    let (mut h, part) = native_box();
    h.ctx.all_styles_mut(|s| s.animation_time = 0.);
    run(&mut h, &format!("pick part {part}"));
    let revision = h.revision();
    control(&mut h, "press Section view").unwrap();
    h.click_label("Center in model");
    h.click_label("Use selection");
    h.click_label("New reference plane");
    h.click_label("Save plane");
    assert_eq!(h.revision(), revision + 1);
    h.until("rebuild with datum", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    h.frame(vec![]);
    let scene = crate::viewport::painted_scene(&h.ctx).unwrap();
    let from_left = crate::viewport::Ray::new([-10., 20., 10.], [1., 0., 0.]).unwrap();
    let from_right = crate::viewport::Ray::new([100., 20., 10.], [-1., 0., 0.]).unwrap();
    assert!(scene.pick_face(from_left).is_none());
    assert_eq!(scene.pick_face(from_right).unwrap().instance, part);
    h.click_label("Reverse visible side");
    h.frame(vec![]);
    let other = crate::viewport::painted_scene(&h.ctx).unwrap();
    assert!(other.pick_face(from_right).is_none());
    assert_eq!(other.pick_face(from_left).unwrap().instance, part);
    assert_eq!(h.revision(), revision + 1);
}

#[test]
fn command_cutaway_creates_edits_and_reuses_a_named_section() {
    let (mut h, part) = native_box();
    let before = h.revision();
    h.app.submit_line("cutaway new 0 0 10 0 0 0 Invalid".into());
    assert!(h.app.command_log.back().unwrap().error);
    assert_eq!(h.revision(), before);
    for command in [
        "cutaway new 0 0 10 0 0 -1 Plan height",
        "cutaway edit 0 0 12 0 0 -1 Plan height",
    ] {
        run(&mut h, command);
        h.until("plane", |app| {
            let p = app.current();
            p.scene
                .is_current(p.session.document().id(), p.session.revision())
        });
    }
    run(&mut h, "cutaway off");
    let ray = crate::viewport::Ray::new([20., 20., 80.], [0., 0., -1.]).unwrap();
    let pick = |h: &mut Harness| {
        h.frame(vec![]);
        crate::viewport::painted_scene(&h.ctx)
            .unwrap()
            .pick_face(ray)
    };
    assert_eq!(pick(&mut h).unwrap().instance, part);
    run(&mut h, "cutaway use Plan height");
    run(&mut h, &format!("cutaway only {part}"));
    assert!(pick(&mut h).is_none());
    h.app.submit_line("cutaway only Missing".into());
    assert!(h.app.command_log.back().unwrap().error);
    assert!(pick(&mut h).is_none());
    run(&mut h, "cutaway all");
    run(&mut h, "cutaway reverse");
    assert_eq!(pick(&mut h).unwrap().instance, part);
    assert_eq!(h.revision(), before + 2);
}

#[test]
fn command_guide_panel_fields_change_the_native_preview() {
    let mut h = Harness::new(Document::new("Command guide panel").unwrap());
    for line in ["materials", "new-panel-stock", "apply", "model", "panel"] {
        run(&mut h, line);
    }
    wait_for_preview(&mut h);
    control(&mut h, "set Length = 610").unwrap();
    control(&mut h, "set Width = 350").unwrap();
    let bounds = wait_for_preview(&mut h);
    for (axis, expected) in [610., 350., 18.].into_iter().enumerate() {
        assert!(
            (bounds[1][axis] - bounds[0][axis] - expected).abs() < 1e-6,
            "{bounds:?}"
        );
    }
}

#[test]
fn command_guide_symbol_uses_the_current_menu_id_and_full_caption() {
    let (mut h, owner) = native_box();
    run(&mut h, &format!("pick part {owner}"));
    run(&mut h, "symbol");
    let list = control(&mut h, "controls Box 1").unwrap();
    let (id, caption) = list
        .lines()
        .find_map(|line| line.split_once(" · choice · Box 1 · "))
        .unwrap();
    let suffix = caption.split_whitespace().next().unwrap();
    assert_eq!(suffix.len(), 6);
    assert!(
        control(&mut h, "choose None = None")
            .unwrap_err()
            .contains("Ambiguous")
    );
    let result = control(&mut h, &format!("choose {id} = Box 1 · {suffix}")).unwrap();
    assert!(result.contains("Already selected"), "{result}");
}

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
    run(&mut h, "apply");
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

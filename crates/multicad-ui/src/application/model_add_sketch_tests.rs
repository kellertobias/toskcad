//! The global Sketch command opens a picked datum plane in one Undo step.
use super::ui_harness::Harness;
use super::*;

fn sketches(document: &Document) -> usize {
    document
        .entities()
        .filter(|e| matches!(e.data, EntityData::Sketch { .. }))
        .count()
}

#[test]
fn global_sketch_picks_a_plane_and_opens_the_sketch() {
    let mut h = Harness::new(Document::new("Add sketch").unwrap());
    let before = h.app.current().session.document().clone();
    assert_eq!(h.app.mode, Mode::Model);
    assert_eq!(h.app.effective_ribbon_tab(), 0, "Common");
    h.click_label("Selection · Auto");
    h.click_label("Edges");
    assert!(h.texts().iter().any(|label| label == "Selection · Edges"));
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Pick · Planar surface or datum plane"),
        "{labels:?}"
    );
    assert_eq!(h.app.mode.top_level(), Mode::Model);
    assert!(!h.app.current().sketch.editing);
    assert_eq!(h.app.current().session.document(), &before, "nothing yet");
    // Look straight down and click the XY datum plane in the viewport.
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h
        .app
        .current()
        .sketch
        .viewport_rect
        .expect("viewport drawn");
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    assert!(!h.app.current().sketch.picking);
    assert_eq!(h.app.mode, Mode::Sketch);
    assert_eq!(sketches(h.app.current().session.document()), 1);
    assert_eq!(h.revision(), 1);
    h.click_label("Finish sketch");
    assert!(h.texts().iter().any(|label| label == "Selection · Edges"));
    // One transaction: a single Undo restores the document before Add Sketch.
    let session = &mut h.app.current_mut().session;
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(session.document(), &before, "one Undo step");
    assert!(!session.can_undo());
}

#[test]
fn empty_model_uses_the_global_sketch_action_without_duplicates() {
    let registry = crate::registry::Registry::default();
    let common = &registry.workspace(Mode::Model).tabs[0];
    assert_eq!(common.title, "Common");
    let tool = registry.tool("new-sketch").unwrap();
    assert!(!common.tools.contains(&tool.id));
    let mut h = Harness::new(Document::new("Shared").unwrap());
    assert_eq!(tool.action, Command::NewSketch);
    assert!(h.app.enabled(Command::NewSketch));
    assert_eq!(
        h.texts().iter().filter(|label| *label == "Sketch").count(),
        1
    );
    assert!(
        !h.texts()
            .iter()
            .any(|label| matches!(label.as_str(), "Add Sketch" | "Start a sketch"))
    );
}

/// With no draw tool active, the sketch canvas keeps the ordinary arrow
/// pointer everywhere: over empty space, over a line and at its endpoint.
#[test]
fn sketch_canvas_keeps_the_arrow_pointer_without_a_tool() {
    let mut h = Harness::new(Document::new("Cursor").unwrap());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    h.click_label("Line");
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let camera = h.app.current().sketch.camera;
    let frame = multicad_core::sketch::Datum::Xy.frame();
    let screen = |x: f64, y: f64| {
        let q = camera.project(frame.point([x, y]).map(|v| v as f32), rect);
        egui::pos2(q[0], q[1])
    };
    h.click_at(screen(0., 0.));
    h.click_at(screen(40., 0.));
    h.key(egui::Key::Escape);
    assert_eq!(h.app.current().sketch.tool, None);
    let mut points = vec![screen(20., 0.), screen(40., 0.), screen(20., 20.)];
    for fx in [0.1, 0.5, 0.9] {
        for fy in [0.1, 0.5, 0.9] {
            points.push(rect.lerp_inside(egui::vec2(fx, fy)));
        }
    }
    for at in points {
        let out = h.render(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::Default,
            "{at:?}"
        );
        out.drop_without_applying_deltas();
    }
}

/// CAD-456: Trim in the real window. A click on a crossed line removes the
/// span in one commit, Trim stays open, and Cmd/Ctrl+Z undoes it.
#[test]
fn trim_click_commits_once_and_the_undo_shortcut_restores_the_line() {
    let mut h = Harness::new(Document::new("Trim").unwrap());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    for (a, b) in [
        ([-30., 0.], [30., 0.]),
        ([-10., -20.], [-10., 20.]),
        ([10., -20.], [10., 20.]),
    ] {
        let project = h.app.current_mut();
        project
            .sketch
            .add(
                &mut project.session,
                crate::sketch_editor::DrawTool::Line,
                a,
                b,
                Channel::Ui,
            )
            .unwrap();
    }
    h.frame(vec![]);
    h.app
        .invoke(
            Command::SketchOperation(crate::sketch_operations::OperationTool::Trim),
            &[],
            Channel::Ui,
        )
        .unwrap();
    let ready = |app: &Application| {
        let project = app.current();
        project.sketch.quick_trim_ready(&project.session)
    };
    h.until("quick trim", ready);
    // The active tool owns the Inspector: only its settings are shown.
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "Done"), "{texts:?}");
    for unrelated in ["External references", "Delete selected element"] {
        assert!(
            !texts.iter().any(|t| t == unrelated),
            "{unrelated}: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|t| t.starts_with("Profiles ·")),
        "{texts:?}"
    );
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([0., 0., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the trim", |app| {
        app.current().session.revision() == revision + 1
    });
    assert_ne!(h.app.current().session.document(), &before);
    h.until("quick trim again", ready);
    for pressed in [true, false] {
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
    }
    h.until("the undo", |app| {
        app.current().session.document() == &before
    });
}

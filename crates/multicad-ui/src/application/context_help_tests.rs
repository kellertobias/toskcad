//! CAD-710: exercise Help with ordinary pointer and keyboard events in the full application.
use super::{ui_harness::Harness, *};
use crate::{
    drawings::guided_tests::{box_factory, boxed_document},
    modeling::ModelingTool,
};

fn app() -> Harness {
    let h = Harness::new(Document::new("Interaction test").unwrap());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h
}

fn assert_topic(h: &mut Harness, title: &str) {
    // Let the modal finish its sizing pass. Ignore the ribbon and labels
    // behind it, which may contain the same title as the help topic.
    h.frame(vec![]);
    let texts = h.texts();
    let heading = texts
        .iter()
        .rposition(|s| s == "Tool help")
        .unwrap_or_else(|| panic!("Missing help for {title} in {texts:?}"));
    let modal = &texts[heading + 1..];
    let topic = modal
        .iter()
        .position(|s| s == title)
        .unwrap_or_else(|| panic!("Missing topic {title} in {modal:?}"));
    assert!(
        modal[topic + 1..]
            .iter()
            .any(|s| s.split_whitespace().count() >= 4),
        "Missing instructions for {title} in {modal:?}"
    );
}

#[test]
fn help_next_to_settings_explains_a_sketch_tool_and_escape_preserves_active_work() {
    let mut h = app();
    h.app
        .invoke(Command::NewSketch, &["xy"], Channel::CommandLine)
        .unwrap();
    h.frame(vec![]);
    let out = h.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let button = |label| {
        nodes
            .iter()
            .find(|(_, n)| n.label() == Some(label))
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("Missing {label} button"))
    };
    let help = button("Help");
    let settings = button("Settings");
    assert!((help.y0 - settings.y0).abs() <= 1.);
    assert!((0. ..=16.).contains(&(settings.x0 - help.x1)));
    out.drop_without_applying_deltas();

    let revision = h.revision();
    let logged = h.app.command_log.len();
    h.click_label("Help");
    h.click_label("Line");
    assert_topic(&mut h, "Line");
    assert_eq!(h.app.current().sketch.tool, None);
    assert_eq!(h.app.command_log.len(), logged);
    h.click_label("Close help");
    h.click_label("Line");
    assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Line));

    h.click_label("Help");
    h.key(egui::Key::Escape);
    assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Line));
    h.click_label("Rectangle");
    assert_eq!(h.app.current().sketch.tool, Some(DrawTool::Rectangle));
    assert_eq!(h.revision(), revision);
}

#[test]
fn drawing_help_leaves_the_sheet_idle_and_the_next_click_starts_placement() {
    let (document, _, boxes) = boxed_document(&[[120., 40., 60.]]);
    let mut h = Harness::new(document);
    h.app.set_drawing_backends(box_factory(boxes));
    h.app
        .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    h.click_label("New drawing");
    let revision = h.revision();
    h.click_label("Help");
    h.click_label("Add model view");
    assert_topic(&mut h, "Add model view");
    assert!(!h.app.current().drawings.view_placement_active());
    h.key(egui::Key::Escape);
    assert!(!h.app.current().drawings.view_placement_active());
    h.click_label("Add model view");
    h.until("normal model view placement", |app| {
        app.current().drawings.view_placement_active()
    });
    assert_eq!(h.revision(), revision);
}

#[test]
fn help_allows_menu_navigation_and_intercepts_the_chosen_entry() {
    for (menu, entry) in [("File", "Examples…"), ("Settings", "Preferences…")] {
        let mut h = app();
        let logged = h.app.command_log.len();
        h.click_label("Help");
        h.click_label(menu);
        h.click_label(entry);
        assert_topic(&mut h, entry);
        assert!(!h.app.settings_open && !h.app.examples.open);
        assert_eq!(h.app.command_log.len(), logged);
        h.key(egui::Key::Escape);
        assert!(!h.texts().iter().any(|s| s == "Tool help"));
    }
}

#[test]
fn help_explains_a_numeric_inspector_input_without_focusing_or_changing_it() {
    let mut h = app();
    h.app
        .invoke(Command::Modeling(ModelingTool::Box), &[], Channel::Ui)
        .unwrap();
    let ready = |app: &Application| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    };
    h.until("Box preview", ready);
    let revision = h.revision();
    let label = "Width along U";
    let field = |h: &mut Harness| {
        let out = h.render(vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let (_, input) = nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::TextInput
                    && node.labelled_by().iter().any(|id| {
                        nodes
                            .iter()
                            .any(|(key, n)| key == id && n.label().or(n.value()) == Some(label))
                    })
            })
            .expect("Width input");
        let b = input.bounds().unwrap();
        let value = input.value().unwrap().to_owned();
        out.drop_without_applying_deltas();
        (
            egui::pos2(b.x0.midpoint(b.x1) as f32, b.y0.midpoint(b.y1) as f32),
            value,
        )
    };
    h.click_label("Help");
    let (point, before) = field(&mut h);
    // A native window need not have an accessibility client attached.
    h.ctx.disable_accesskit();
    h.frame(vec![]);
    h.click_at(point);
    assert_topic(&mut h, label);
    let output = h.render(vec![]);
    assert!(output.platform_output.accesskit_update.is_none());
    output.drop_without_applying_deltas();
    h.ctx.enable_accesskit();
    assert!(!h.ctx.text_edit_focused());
    h.click_label("Close help");
    assert_eq!(field(&mut h).1, before);
    assert!(ready(&h.app));
    assert_eq!(h.revision(), revision);
}

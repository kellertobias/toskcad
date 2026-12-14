use super::{ui_harness::Harness, *};

fn run(h: &mut Harness) {
    h.click_label("Run script");
    h.until("script and native evaluation", |app| {
        app.current()
            .sketch
            .generator
            .as_ref()
            .is_some_and(|editor| !editor.pending())
    });
    h.frame(vec![]);
    assert!(h.app.enabled(Command::Apply), "{:?}", h.texts());
}

#[test]
fn script_generator_previews_named_inputs_and_updates_one_existing_plate() {
    let source = Document::new("Script generator").unwrap();
    let mut h = Harness::new(source.clone());
    h.click_label("Script");
    assert!(!h.app.enabled(Command::Apply));
    run(&mut h);
    assert_eq!(h.app.current().session.document(), &source);
    assert!(h.texts().iter().any(|t| t == "Four mounting holes"));
    h.type_into_field("Width", "148");
    assert!(!h.app.enabled(Command::Apply));
    assert!(h.app.invoke(Command::Apply, &[], Channel::Ui).is_err());
    run(&mut h);
    h.click_label("Apply");
    assert_eq!(h.revision(), 1);
    let doc = h.app.current().session.document().clone();
    let generators = multicad_script::generators(&doc);
    assert_eq!(generators.len(), 1);
    assert_eq!(generators[0].script.inputs["Width"], 148.);

    h.click_label("Script");
    assert!(!h.app.enabled(Command::Apply));
    h.type_into_field("Thickness", "8");
    run(&mut h);
    let p = h.app.current();
    let scene = p
        .sketch
        .model_preview_scene(&p.session, &p.resources)
        .unwrap();
    let bounds = scene.native_instance_bounds(generators[0].body).unwrap();
    assert!((bounds[1][2] - bounds[0][2] - 8.).abs() < 1e-6);
    assert_eq!(h.revision(), 1);
    h.click_label("Apply");
    let edited = multicad_script::generators(h.app.current().session.document());
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].id, generators[0].id);
    assert_eq!(edited[0].script.inputs["Thickness"], 8.);
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &doc);
}

#[test]
fn script_generator_script_edits_and_discard_revoke_uncommitted_geometry() {
    let source = Document::new("Script cancellation").unwrap();
    let mut h = Harness::new(source.clone());
    h.click_label("Script");
    h.click_label("JavaScript");
    run(&mut h);
    h.type_into_field("Source code", "while (true) {}");
    assert!(!h.app.enabled(Command::Apply));
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    assert!(h.app.current().sketch.generator.as_ref().unwrap().pending());
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert!(h.app.current().sketch.generator.is_none());
    h.click_label("Script");
    assert!(!h.app.enabled(Command::Apply));
    run(&mut h);
    h.click_label("Discard");
    assert_eq!(h.app.current().session.document(), &source);
    assert_eq!(h.revision(), 0);
}

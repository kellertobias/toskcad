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
    h.app
        .invoke(Command::Extension("script-generator"), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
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

    h.app
        .invoke(Command::Extension("script-generator"), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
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
    h.app
        .invoke(Command::Extension("script-generator"), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    h.click_label("JavaScript");
    run(&mut h);
    h.type_into_field("Source code", "while (true) {}");
    assert!(!h.app.enabled(Command::Apply));
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    assert!(h.app.current().sketch.generator.as_ref().unwrap().pending());
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert!(h.app.current().sketch.generator.is_none());
    h.app
        .invoke(Command::Extension("script-generator"), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    assert!(!h.app.enabled(Command::Apply));
    run(&mut h);
    h.click_label("Discard");
    assert_eq!(h.app.current().session.document(), &source);
    assert_eq!(h.revision(), 0);
}

#[test]
fn project_generator_scripts_selects_one_saved_source_and_run_requires_a_new_preview_after_a_save()
{
    let mut h = Harness::new(Document::new("Scripts").unwrap());
    assert!(!h.texts().iter().any(|s| s == "Script"));
    h.click_label("Project");
    h.click_label("Scripts");
    h.click_label("Add script");
    h.type_into_field("Script name", "Bottom plate");
    run(&mut h);
    h.click_label("Apply");
    assert_eq!(h.app.mode, Mode::Parameters);
    h.click_label("Add script");
    h.type_into_field("Script name", "Top plate");
    run(&mut h);
    h.click_label("Apply");
    let p = h.app.current();
    let list = multicad_script::generators(p.session.document());
    assert_eq!(list.len(), 2);
    let first = list
        .iter()
        .find(|g| p.session.document().get(g.id).unwrap().name == "Bottom plate")
        .unwrap();
    let root = tempfile::tempdir().unwrap();
    let dir = EntityId::new();
    let path = root.path().join(dir.to_string());
    std::fs::create_dir(&path).unwrap();
    let source = path.join("generator.ts");
    std::fs::write(&source, "cad.rectangle(64,50); cad.extrude(6);").unwrap();
    std::fs::write(
        root.path()
            .join(format!("{}-{}.link", p.session.document().id(), first.id)),
        format!(
            "{dir}\n{}",
            multicad_core::project_file::ContentHash::of(first.script.source.as_bytes())
        ),
    )
    .unwrap();
    h.app.set_script_root(root.path().into());
    h.click_label("Bottom plate");
    run(&mut h);
    std::fs::write(&source, "cad.rectangle(99,50); cad.extrude(6);").unwrap();
    assert!(h.app.invoke(Command::Apply, &[], Channel::Ui).is_err());
    run(&mut h);
    h.click_label("Apply");
    let list = multicad_script::generators(h.app.current().session.document());
    assert_eq!(list.len(), 2);
    assert!(
        list.iter()
            .find(|g| g.id == first.id)
            .unwrap()
            .script
            .source
            .contains("99,50")
    );
    assert_eq!(h.revision(), 3);
}

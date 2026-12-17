use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::source::Source,
    document::{Document, EntityData, Mutation},
    model::{self, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, length},
    project_file::{self, ProjectFile},
};
use multicad_model::{Compiler, GeometryBackend};
use multicad_script::{EXAMPLE, Generator, Language, Script, generators, prepare};
use std::{
    f64::consts::PI,
    sync::{Arc, atomic::AtomicBool},
};

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn session() -> Session {
    Session::new(Document::new("Script test").unwrap()).unwrap()
}

fn save_reopen(session: &Session) -> Session {
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let file = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    Session::new(file.project.document).unwrap()
}

fn assert_plate(doc: &Document, g: &Generator, width: f64, count: usize) {
    let (source, _, _) = Source::read(doc, g.sketch).unwrap();
    assert_eq!(source.sketch.curves.len(), 4 + count);
    assert_eq!(source.sketch.shapes.len(), 1 + count);
    let extrusion = model::read_extrude(doc, g.feature).unwrap();
    assert_eq!(extrusion.profile.sketch_id(), Some(g.sketch));
    assert_eq!(extrusion.output.body, g.body);
    let compiled = Compiler::default()
        .compile_with_backend(doc, 0, GeometryBackend::Rust, None)
        .unwrap();
    let solid = compiled.solid(g.feature).unwrap();
    assert_eq!(solid.solid_count().unwrap(), 1);
    let expected = (width * 80. - count as f64 * PI * 2.5 * 2.5) * 6.;
    let volume = solid.volume_mm3().unwrap();
    assert!((volume - expected).abs() < 1e-6, "{volume} != {expected}");
}

#[test]
fn preview_and_commit_native_plate_once_in_both_languages() {
    for script in [
        Script::default(),
        Script {
            language: Language::JavaScript,
            source: EXAMPLE.replace(": number", ""),
            ..Script::default()
        },
    ] {
        let mut s = session();
        let before = s.document().clone();
        let preview = prepare(&s, actor(), None, script, Arc::default()).unwrap();
        assert_eq!(s.document(), &before);
        assert!(!s.can_undo());
        assert_plate(preview.prepared.document(), &preview.generator, 120., 4);
        s.commit(preview.prepared).unwrap();
        assert_eq!(generators(s.document()), vec![preview.generator]);
        s.undo(s.revision(), actor()).unwrap();
        assert_eq!(s.document(), &before);
        assert!(!s.can_undo());
    }
}

#[test]
fn explicit_regeneration_keeps_part_and_hole_ids_across_reopen() {
    let mut s = session();
    let part = PrimitiveRequest::new(
        "Unrelated",
        PrimitiveParameters::Box {
            size: [length(10.), length(20.), length(30.)],
            frame: PrimitiveFrame {
                origin: [length(-50.), length(0.), length(0.)],
                ..Default::default()
            },
        },
    );
    let other = model::prepare_primitive(&s, s.revision(), actor(), &part).unwrap();
    s.commit(other.prepared).unwrap();
    let before = s.document().clone();
    let preview = prepare(&s, actor(), None, Script::default(), Arc::default()).unwrap();
    let g = preview.generator;
    s.commit(preview.prepared).unwrap();
    let mut s = save_reopen(&s);
    let mut loaded = generators(s.document()).pop().unwrap();
    assert_eq!(loaded, g);
    let initial = s.document().clone();
    let old = Source::read(&initial, g.sketch).unwrap().0;
    loaded.script.inputs.insert("Width".into(), 155.);
    loaded.script.source = loaded.script.source.replace(", 2, 2,", ", 3, 2,");
    let changed = prepare(
        &s,
        actor(),
        Some(g.id),
        loaded.script.clone(),
        Arc::default(),
    )
    .unwrap();
    assert_eq!(s.document(), &initial);
    assert_eq!(changed.generator, loaded);
    s.commit(changed.prepared).unwrap();
    let reopened = save_reopen(&s);
    let updated = reopened.document();
    assert_eq!(generators(updated), vec![loaded.clone()]);
    assert_plate(updated, &loaded, 155., 6);
    let new = Source::read(updated, g.sketch).unwrap().0;
    assert_eq!(new.sketch.curves[7].id, old.sketch.curves[6].id);
    for id in [part.feature, part.body] {
        assert_eq!(updated.get(id), before.get(id));
    }
    let mut rerun = loaded.script;
    rerun.inputs.insert("Width".into(), 200.);
    let again = prepare(&reopened, actor(), Some(g.id), rerun, Arc::default()).unwrap();
    assert_plate(again.prepared.document(), &g, 200., 6);
    s.undo(s.revision(), actor()).unwrap();
    assert_eq!(s.document(), &initial);
}

#[test]
fn stale_preview_and_manual_sketch_edit_are_protected() {
    let mut s = session();
    let preview = prepare(&s, actor(), None, Script::default(), Arc::default()).unwrap();
    let g = preview.generator;
    s.commit(preview.prepared).unwrap();
    let stale = prepare(&s, actor(), Some(g.id), g.script.clone(), Arc::default()).unwrap();
    let mut source = Source::read(s.document(), g.sketch).unwrap().0;
    source.sketch.points[4].position_mm = [20., 20.];
    s.apply(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Edit hole".into(),
        edits: source.replace(s.document(), g.sketch).unwrap(),
    })
    .unwrap();
    let before = s.document().clone();
    assert!(s.commit(stale.prepared).is_err());
    let err = prepare(&s, actor(), Some(g.id), g.script, Arc::default()).unwrap_err();
    assert!(err.contains("edited manually"), "{err}");
    assert_eq!(s.document(), &before);
}

#[test]
fn no_automatic_execution_or_partial_writes_on_failure() {
    let mut s = session();
    let preview = prepare(&s, actor(), None, Script::default(), Arc::default()).unwrap();
    let g = preview.generator;
    s.commit(preview.prepared).unwrap();
    let mut entity = s.document().get(g.id).unwrap().clone();
    let EntityData::Extension { definition, .. } = &mut entity.data else {
        panic!()
    };
    definition.data["script"]["source"] = "throw new Error('do not run on open')".into();
    s.apply(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Stored script".into(),
        edits: vec![Mutation::Replace(entity)],
    })
    .unwrap();
    let s = save_reopen(&s);
    let before = s.document().clone();
    assert_plate(&before, &g, 120., 4);
    let stored = generators(&before).pop().unwrap().script;
    for (source, cancel, reason) in [
        (stored.source.as_str(), false, "do not run on open"),
        ("while(true){}", false, "timed out"),
        (EXAMPLE, true, "cancelled"),
        ("cad.rectangle(-1, 2)", false, "positive"),
        ("cad.rectangle(2, 3);", false, "extrude"),
    ] {
        let err = prepare(
            &s,
            actor(),
            Some(g.id),
            Script {
                source: source.into(),
                ..Script::default()
            },
            Arc::new(AtomicBool::new(cancel)),
        )
        .unwrap_err();
        assert!(err.contains(reason), "{err}");
        assert_eq!(s.document(), &before);
        assert_eq!(s.revision(), 0);
        assert!(!s.can_undo());
    }
}

#[test]
fn two_named_generators_reopen_and_regenerate_independently() {
    let mut s = session();
    let mut ids = vec![];
    for (name, language, width) in [
        ("Cover", Language::TypeScript, 120),
        ("Base", Language::JavaScript, 160),
    ] {
        let script = Script {
            language,
            source: format!(
                "const w=cad.input('Width',{width}); cad.rectangle(w,80);cad.extrude(6);"
            ),
            inputs: Default::default(),
        };
        let result =
            multicad_script::prepare_named(&s, actor(), None, script, Arc::default(), Some(name))
                .unwrap();
        ids.push(result.generator.id);
        s.commit(result.prepared).unwrap();
    }
    let mut s = save_reopen(&s);
    let list = generators(s.document());
    assert_eq!(list.len(), 2);
    let cover = list.iter().find(|g| g.id == ids[0]).unwrap();
    let base = list.iter().find(|g| g.id == ids[1]).unwrap();
    assert_eq!(s.document().get(cover.id).unwrap().name, "Cover");
    assert_eq!(s.document().get(base.id).unwrap().name, "Base");
    assert_eq!(cover.script.inputs["Width"], 120.);
    assert_eq!(base.script.inputs["Width"], 160.);
    let mut script = cover.script.clone();
    script.inputs.insert("Width".into(), 170.);
    let changed = multicad_script::prepare_named(
        &s,
        actor(),
        Some(cover.id),
        script,
        Arc::default(),
        Some("Top"),
    )
    .unwrap();
    assert_eq!(changed.generator.body, cover.body);
    assert_eq!(changed.generator.sketch, cover.sketch);
    assert_eq!(changed.generator.feature, cover.feature);
    s.commit(changed.prepared).unwrap();
    let s = save_reopen(&s);
    let list = generators(s.document());
    assert_eq!(s.document().get(cover.id).unwrap().name, "Top");
    assert_eq!(
        list.iter()
            .find(|g| g.id == cover.id)
            .unwrap()
            .script
            .inputs["Width"],
        170.
    );
    assert_eq!(
        list.iter().find(|g| g.id == base.id).unwrap().script,
        base.script
    );
}

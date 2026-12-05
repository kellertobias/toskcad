use super::ui_harness::Harness;
use super::*;
use crate::{camera::Camera, modeling::ModelingTool};
use multicad_core::{model, project_file, symbols};

const WIDTH: f64 = 20.;

fn clipboard_text(h: &mut Harness) -> String {
    let result = h.render(vec![egui::Event::Copy]);
    let value = result
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        })
        .expect("Copy produced the system clipboard text");
    result.drop_without_applying_deltas();
    value
}

#[test]
fn platform_paste_uses_captured_parts_and_moves_only_the_selected_copies() {
    let (mut session, original) = stock();
    let actor = || Actor::local(Channel::Ui);
    let rotated = model::TransformRequest::new(
        model::BodyInput {
            body: original.body,
            producer: original.feature,
        },
        model::NumericTransform {
            translation: [40., 17., 5.].map(model::length),
            angle: multicad_core::constraint_sketch::Dimension::Literal {
                value: 37.,
                unit: "deg".into(),
            },
            ..Default::default()
        },
    );
    let prepared =
        model::prepare_transform(&session, session.revision(), actor(), &rotated).unwrap();
    session.commit(prepared.prepared).unwrap();
    let second = model::PrimitiveRequest::new(
        "Second",
        model::PrimitiveParameters::Box {
            size: [13., 7., 8.].map(model::length),
            frame: Default::default(),
        },
    );
    let prepared =
        model::prepare_primitive(&session, session.revision(), actor(), &second).unwrap();
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    let bounds = |h: &Harness, part| {
        h.app
            .current()
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(part)
            .unwrap()
    };
    let close_bounds = |actual: [[f64; 3]; 2], expected: [[f64; 3]; 2]| {
        for (a, b) in actual.iter().flatten().zip(expected.iter().flatten()) {
            assert!(
                (a - b).abs() < 1e-6,
                "expected {expected:?}, found {actual:?}"
            );
        }
    };
    let paste = |h: &mut Harness, value: &str| {
        let revision = h.revision();
        h.frame(vec![egui::Event::Paste(value.into())]);
        h.until("a committed paste and current native geometry", |app| {
            assert!(
                app.current().sketch.model_error().is_none(),
                "{:?}",
                app.current().sketch.model_error()
            );
            settled(app, revision + 1)
        });
        assert!(!h.modeling());
    };
    let undo = |h: &mut Harness| {
        let revision = h.revision();
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        h.until("Undo restored the native model", |app| {
            settled(app, revision + 1)
        });
    };

    h.click_label("Original");
    let original_bounds = bounds(&h, original.body);
    let marker = clipboard_text(&mut h);
    assert!(marker.starts_with("ToskCAD model parts"));
    h.frame(vec![egui::Event::Paste(
        "unrelated text from the clipboard".into(),
    )]);
    assert_eq!(h.revision(), 0);
    assert!(!h.modeling());
    edit_width(&mut h, original.body, "30 mm");
    let changed = h.app.current().session.document().clone();
    let changed_bounds = bounds(&h, original.body);
    assert_ne!(changed_bounds, original_bounds);
    paste(&mut h, &marker);
    let duplicate = new_part(&h, &changed);
    close_bounds(bounds(&h, duplicate), original_bounds);
    assert_eq!(
        h.app.current().sketch.tree_selection_for_tests(),
        &[duplicate].into_iter().collect()
    );
    assert_ne!(
        editable_box(h.app.current().session.document(), duplicate),
        editable_box(h.app.current().session.document(), original.body),
    );
    edit_width(&mut h, duplicate, "11 mm");
    assert_ne!(bounds(&h, duplicate), original_bounds);
    close_bounds(bounds(&h, original.body), changed_bounds);
    undo(&mut h);
    undo(&mut h);
    assert_eq!(h.app.current().session.document(), &changed);

    let second_bounds = bounds(&h, second.body);
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([original.body, second.body].into_iter().collect());
    h.frame(vec![]);
    let marker = clipboard_text(&mut h);
    paste(&mut h, &marker);
    let new = h.app.current().sketch.tree_selection_for_tests().clone();
    assert_eq!(new.len(), 2);
    let mut pasted = BTreeMap::new();
    for &id in &new {
        let entity = h.app.current().session.document().get(id).unwrap();
        let expected = match entity.name.as_str() {
            "Original copy" => changed_bounds,
            "Second copy" => second_bounds,
            unexpected => panic!("unexpected pasted Part {unexpected}"),
        };
        assert!(changed.get(id).is_none());
        close_bounds(bounds(&h, id), expected);
        pasted.insert(id, expected);
    }
    h.app
        .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    h.type_into_field("X", "5 mm");
    let revision = h.revision();
    apply(&mut h, revision);
    for (id, mut expected) in pasted {
        expected[0][0] += 5.;
        expected[1][0] += 5.;
        close_bounds(bounds(&h, id), expected);
    }
    close_bounds(bounds(&h, original.body), changed_bounds);
    close_bounds(bounds(&h, second.body), second_bounds);
    undo(&mut h);
    undo(&mut h);
    assert_eq!(h.app.current().session.document(), &changed);
}

#[test]
fn platform_clipboard_keeps_inline_text_entry_in_control() {
    let (source, original) = stock();
    let mut h = Harness::new(source.document().clone());
    h.click_label("Original");
    let model_clipboard = clipboard_text(&mut h);
    assert_ne!(model_clipboard, "Original");
    h.right_click_label("Original");
    h.click_label("Rename");
    h.frame(vec![]);
    assert!(h.ctx.text_edit_focused());
    assert_eq!(clipboard_text(&mut h), "Original");
    h.frame(vec![egui::Event::Paste("Pasted title".into())]);
    assert!(h.texts().iter().any(|label| label == "Pasted title"));
    assert!(!h.modeling());
    assert_eq!(h.revision(), 0);
    h.key(egui::Key::Escape);
    assert_eq!(
        h.app
            .current()
            .session
            .document()
            .get(original.body)
            .unwrap()
            .name,
        "Original"
    );
}

fn stock() -> (Session, model::PrimitiveRequest) {
    let mut session = Session::new(Document::new("Move and copy").unwrap()).unwrap();
    let request = model::PrimitiveRequest::new(
        "Original",
        model::PrimitiveParameters::Box {
            size: [WIDTH, 12., 10.].map(model::length),
            frame: Default::default(),
        },
    );
    let prepared = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &request)
        .unwrap()
        .prepared;
    session.commit(prepared).unwrap();
    (session, request)
}

fn settled(app: &Application, revision: u64) -> bool {
    let p = app.current();
    p.session.revision() == revision && p.scene.is_current(p.session.document().id(), revision)
}

fn select(h: &mut Harness, id: EntityId) {
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([id].into_iter().collect());
    h.frame(vec![]);
}

fn move_copy(h: &mut Harness, id: EntityId) {
    select(h, id);
    h.app
        .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
}

fn ready(app: &Application) -> bool {
    let p = app.current();
    p.sketch.model_can_apply(&p.session, &p.resources)
}

fn apply(h: &mut Harness, starting_revision: u64) {
    h.until(
        "the checked native result or a committed viewport gesture",
        |app| {
            ready(app)
                || app.current().session.revision() > starting_revision
                || app.current().sketch.model_for_tests().error().is_some()
        },
    );
    if h.revision() == starting_revision {
        assert!(
            ready(&h.app),
            "native preview failed: {:?}",
            h.app.current().sketch.model_for_tests().error()
        );
        h.click_label("Apply");
    }
    h.until("one applied transaction and native model refresh", |app| {
        settled(app, starting_revision + 1)
    });
    if h.modeling() {
        h.key(egui::Key::Escape);
    }
}

fn new_part(h: &Harness, before: &Document) -> EntityId {
    let added: Vec<_> = h
        .app
        .current()
        .session
        .document()
        .entities()
        .filter(|entity| {
            matches!(entity.data, EntityData::Part { .. }) && before.get(entity.id).is_none()
        })
        .map(|entity| entity.id)
        .collect();
    let [id] = added.as_slice() else {
        panic!("expected one new editable Part, found {added:?}")
    };
    *id
}

fn x_bounds(h: &Harness, object: EntityId, left: f64, width: f64) {
    let scene = h.app.current().scene.visible().unwrap();
    let bounds = scene
        .native_instance_bounds(object)
        .unwrap_or_else(|| panic!("missing native bounds for {object}"));
    let actual = [bounds[0][0], bounds[1][0]];
    let expected = [left, left + width];
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-4),
        "{object}: expected {expected:?}, found {actual:?}"
    );
}

fn editable_box(document: &Document, part: EntityId) -> EntityId {
    let Some(EntityData::Part { features, .. }) = document.get(part).map(|part| &part.data) else {
        panic!("expected editable definition for {part}");
    };
    features
        .iter()
        .copied()
        .find(|&id| model::read_primitive(document, id).is_ok())
        .expect("editable Box history")
}

fn edit_width(h: &mut Harness, part: EntityId, width: &str) {
    let feature = editable_box(h.app.current().session.document(), part);
    select(h, feature);
    let operation =
        crate::model_tree::feature_operation(h.app.current().session.document(), feature);
    h.click_label(&format!("Edit {operation}"));
    assert!(h.modeling());
    h.type_into_field("Width along U", width);
    apply(h, h.revision());
}

fn reopen(document: &Document) -> Document {
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document
}

fn typed_copy(h: &mut Harness, source: EntityId, displacement: &str, linked: bool) {
    move_copy(h, source);
    h.click_label("Create copy");
    if linked {
        h.click_label("Linked copy");
    }
    h.type_into_field("X", displacement);
    apply(h, h.revision());
}

fn alt_drag(h: &mut Harness, source: EntityId, displacement: f32) {
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: 0.6,
        scale: 3.,
        target: [45., 0., 0.],
        ..Default::default()
    };
    move_copy(h, source);
    let view = h.app.current().sketch.viewport_rect.unwrap();
    let out = h.render(vec![]);
    let [base, tip] = out
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == Color32::from_rgb(194, 55, 61)
                    && points[0].distance(points[1]) > 25.
                    && view.contains(points[0]) =>
            {
                Some(*points)
            }
            _ => None,
        })
        .expect("rendered world X translation handle");
    out.drop_without_applying_deltas();
    let start = base.lerp(tip, 0.88);
    let delta = egui::vec2(displacement * h.app.current().sketch.camera.scale, 0.);
    assert!(view.contains(start + delta));
    let alt = egui::Modifiers {
        alt: true,
        ..egui::Modifiers::NONE
    };
    let primary = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: alt,
    };
    let start_revision = h.revision();
    h.frame(vec![
        egui::Event::ModifiersChanged(alt),
        egui::Event::PointerMoved(start),
    ]);
    h.frame(vec![
        egui::Event::ModifiersChanged(alt),
        primary(start, true),
    ]);
    for step in 1..=5 {
        h.frame(vec![
            egui::Event::ModifiersChanged(alt),
            egui::Event::PointerMoved(start + delta * (step as f32 / 5.)),
        ]);
        assert_eq!(h.revision(), start_revision);
    }
    h.frame(vec![
        egui::Event::ModifiersChanged(alt),
        primary(start + delta, false),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    apply(h, start_revision);
}

#[test]
fn move_copy_control_and_alt_drag_create_independent_editable_histories() {
    let (session, original) = stock();
    let first = session.document().clone();
    let mut h = Harness::new(first.clone());
    typed_copy(&mut h, original.body, "45", false);
    let typed = new_part(&h, &first);
    let after_typed = h.app.current().session.document().clone();
    alt_drag(&mut h, original.body, 90.);
    let dragged = new_part(&h, &after_typed);
    assert_ne!(
        editable_box(h.app.current().session.document(), typed),
        original.feature
    );
    assert_ne!(
        editable_box(h.app.current().session.document(), dragged),
        original.feature
    );

    edit_width(&mut h, original.body, "24");
    x_bounds(&h, original.body, 0., 24.);
    x_bounds(&h, typed, 45., WIDTH);
    x_bounds(&h, dragged, 90., WIDTH);
    edit_width(&mut h, typed, "27");
    edit_width(&mut h, dragged, "29");
    let opened = Harness::new(reopen(h.app.current().session.document()));
    x_bounds(&opened, original.body, 0., 24.);
    x_bounds(&opened, typed, 45., 27.);
    x_bounds(&opened, dragged, 90., 29.);
}

#[test]
fn default_copy_of_an_existing_symbol_is_editable_without_updating_its_definition() {
    let (mut session, original) = stock();
    let author = symbols::SymbolAuthorRequest::new(
        "Stock symbol",
        original.body,
        symbols::SymbolKind::Dynamic,
        vec![],
        None,
    );
    let prepared = symbols::prepare_author(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &author,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let [source, other] = [("Stock A", 40.), ("Stock B", 90.)].map(|(name, x)| {
        let request = symbols::SymbolPlaceRequest::new(
            session.document(),
            author.definition,
            name,
            Default::default(),
            multicad_core::document::Placement {
                translation_mm: [x, 0., 0.],
                ..Default::default()
            },
        )
        .unwrap();
        let prepared = symbols::prepare_place(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &request,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        request.instance
    });
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    x_bounds(&h, source, 40., WIDTH);
    x_bounds(&h, other, 90., WIDTH);
    typed_copy(&mut h, source, "95", false);
    let detached = new_part(&h, &before);
    edit_width(&mut h, detached, "32");
    let after = h.app.current().session.document();
    assert_eq!(
        symbols::read_definition(after, author.definition).unwrap(),
        symbols::read_definition(&before, author.definition).unwrap()
    );
    assert_eq!(
        symbols::instances(after, author.definition).unwrap(),
        symbols::instances(&before, author.definition).unwrap()
    );
    let opened = Harness::new(reopen(after));
    x_bounds(&opened, original.body, 0., WIDTH);
    x_bounds(&opened, source, 40., WIDTH);
    x_bounds(&opened, other, 90., WIDTH);
    x_bounds(&opened, detached, 135., 32.);
}

fn linked_occurrences(h: &Harness) -> (EntityId, Vec<EntityId>) {
    let document = h.app.current().session.document();
    let definitions = symbols::definitions(document).unwrap();
    let [(definition, _)] = definitions.as_slice() else {
        panic!("expected one reusable definition")
    };
    let mut ids: Vec<_> = symbols::instances(document, *definition)
        .unwrap()
        .into_iter()
        .map(|(_, record)| record.instance)
        .collect();
    let scene = h.app.current().scene.visible().unwrap();
    let left = |id| scene.native_instance_bounds(id).unwrap()[0][0];
    ids.sort_by(|&a, &b| left(a).total_cmp(&left(b)));
    (*definition, ids)
}

#[test]
fn explicit_linked_copies_share_the_editable_geometry_and_keep_individual_poses() {
    let (session, original) = stock();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    typed_copy(&mut h, original.body, "45", true);
    let first_promotion = h.app.current().session.document().clone();
    let (definition, two) = linked_occurrences(&h);
    let &[base, first] = two.as_slice() else {
        panic!("promotion did not place both occurrences")
    };
    x_bounds(&h, base, 0., WIDTH);
    x_bounds(&h, first, 45., WIDTH);
    assert_eq!(
        h.app.current().scene.visible().unwrap().instances().len(),
        2
    );

    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    h.until("the one-step Undo of linked capture", |app| settled(app, 2));
    assert_eq!(h.app.current().session.document(), &before);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    h.until("the original linked identities restored by Redo", |app| {
        settled(app, 3)
    });
    assert_eq!(h.app.current().session.document(), &first_promotion);

    typed_copy(&mut h, first, "45", true);
    let (reused, three) = linked_occurrences(&h);
    assert_eq!(reused, definition);
    let &[original_link, first_link, second_link] = three.as_slice() else {
        panic!("expected three linked occurrences")
    };
    assert_eq!([original_link, first_link], [base, first]);
    for (id, x) in [(original_link, 0.), (first_link, 45.), (second_link, 90.)] {
        x_bounds(&h, id, x, WIDTH);
    }

    let before_detaching = h.app.current().session.document().clone();
    typed_copy(&mut h, first_link, "90", false);
    let independent = new_part(&h, &before_detaching);
    x_bounds(&h, independent, 135., WIDTH);

    select(&mut h, first_link);
    let parent = h.app.current().local_id;
    let original_definition =
        symbols::read_definition(h.app.current().session.document(), definition).unwrap();
    let revision = h.revision();
    h.click_label("Edit shared geometry…");
    h.until("the embedded shared symbol opened in native Model", |app| {
        app.current().local_id != parent && settled(app, 0)
    });
    let draft = h.app.current().local_id;
    assert!(!h.app.enabled(Command::SaveAs));
    edit_width(&mut h, original_definition.root, "31");
    h.click_label("Review changes for linked copies");
    h.until(
        "the native linked definition change is ready for Apply",
        |app| app.current().local_id == parent && app.enabled(Command::Apply),
    );
    assert_eq!(h.revision(), revision);
    h.key(egui::Key::Escape);
    assert_eq!(h.revision(), revision);
    assert!(!h.app.can_close_project());
    select(&mut h, first_link);
    h.click_label("Edit shared geometry…");
    h.until(
        "reopening the same edited draft after cancelling review",
        |app| app.current().local_id == draft && settled(app, 1),
    );
    x_bounds(&h, original_definition.root, 0., 31.);
    h.click_label("Review changes for linked copies");
    h.until("the shared draft is ready again", |app| {
        app.current().local_id == parent && app.enabled(Command::Apply)
    });
    h.click_label("Apply");
    h.until("one committed shared definition edit", |app| {
        settled(app, revision + 1) && app.projects.iter().all(|project| project.local_id != draft)
    });
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    h.until("one-step Undo of the shared geometry edit", |app| {
        settled(app, revision + 2)
    });
    for (id, x) in [(original_link, 0.), (first_link, 45.), (second_link, 90.)] {
        x_bounds(&h, id, x, WIDTH);
    }
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    h.until("Redo restores the edited shared geometry", |app| {
        settled(app, revision + 3)
    });

    move_copy(&mut h, first_link);
    h.type_into_field("X", "15");
    let revision = h.revision();
    apply(&mut h, revision);
    let opened = Harness::new(reopen(h.app.current().session.document()));
    assert_eq!(linked_occurrences(&opened), (definition, three));
    x_bounds(&opened, original_link, 0., 31.);
    x_bounds(&opened, first_link, 60., 31.);
    x_bounds(&opened, second_link, 90., 31.);
    x_bounds(&opened, independent, 135., WIDTH);
}

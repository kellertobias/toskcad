use super::{ui_harness::Harness, *};
use multicad_core::{
    document::{Entity, EntityData},
    model::{self, length},
};
use std::collections::BTreeSet;

fn parts() -> (Document, [EntityId; 3], EntityId) {
    let mut session =
        Session::new(Document::new("Delete selected model entries").unwrap()).unwrap();
    let parts = [("Bracket", 0.), ("Retainer", 40.), ("Witness", 80.)].map(|(name, x)| {
        let request = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: [22., 14., 10.].map(length),
                frame: model::PrimitiveFrame {
                    origin: [x, 0., 0.].map(length),
                    ..Default::default()
                },
            },
        );
        session
            .commit(
                model::prepare_primitive(
                    &session,
                    session.revision(),
                    Actor::local(Channel::Ui),
                    &request,
                )
                .unwrap()
                .prepared,
            )
            .unwrap();
        request.body
    });
    let mut document = session.document().clone();
    let dependent = Entity::new(
        "Bracket placement",
        EntityData::Instance {
            component: parts[0],
            placement: multicad_core::document::Placement {
                translation_mm: [0., 40., 0.],
                ..Default::default()
            },
            placement_source: None,
        },
    );
    let occurrence = dependent.id;
    document.insert(dependent).unwrap();
    (document, parts, occurrence)
}

#[test]
fn keyboard_delete_names_dependents_and_undo_restores_the_model() {
    let (source, [bracket, retainer, witness], occurrence) = parts();
    let mut h = Harness::new(source.clone());
    h.click_label("Bracket");
    h.key(egui::Key::Backspace);
    assert!(
        h.texts()
            .iter()
            .any(|label| label.contains("Delete Bracket and 1 dependent item (Bracket placement)"))
    );
    h.key(egui::Key::Delete);
    assert_eq!(h.revision(), 0, "another Delete cannot confirm");
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &source);

    h.click_label("Settings");
    h.click_label("Model Tree");
    h.click_label("Inspector");
    h.key(egui::Key::Escape);
    h.key(egui::Key::Delete);
    h.click_label("Delete all");
    assert_eq!(h.revision(), 1);
    let document = h.app.current().session.document();
    assert!(document.get(bracket).is_none());
    assert!(document.get(occurrence).is_none());
    assert_eq!(document.get(retainer), source.get(retainer));
    assert_eq!(document.get(witness), source.get(witness));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &source);

    // Both chosen entries are removed together in a single transaction.
    h.app
        .invoke(Command::Mode(Mode::Motion), &[], Channel::Ui)
        .unwrap();
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([retainer, witness]));
    let revision = h.revision();
    h.key(egui::Key::Delete);
    assert_eq!(h.revision(), revision + 1);
    let document = h.app.current().session.document();
    assert!(document.get(retainer).is_none() && document.get(witness).is_none());
    assert_eq!(document.get(bracket), source.get(bracket));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &source);
}

#[test]
fn keyboard_delete_never_treats_a_face_as_the_whole_model_part() {
    let (source, [bracket, ..], _) = parts();
    let mut h = Harness::new(source.clone());
    h.click_label("Selection · Auto");
    h.click_label("Faces (surfaces)");
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [11., 7., 10.];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    h.frame(vec![]);
    let pos = h.app.current().sketch.viewport_rect.unwrap().center();
    h.click_at(pos);
    assert!(
        h.app
            .current()
            .sketch
            .tree_selection_for_tests()
            .contains(&bracket)
    );
    h.key(egui::Key::Delete);
    assert_eq!(h.app.current().session.document(), &source);
    assert!(
        h.app
            .message
            .contains("Select a whole Part or a model tree entry"),
        "{}",
        h.app.message
    );
    assert!(!h.app.current().sketch.model_deletion_pending());
}

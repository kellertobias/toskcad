use super::{ui_harness::Harness, *};
use multicad_core::{materials, model};

#[test]
fn first_wall_paneling_creates_stock_inline_and_applies_one_undoable_layout() {
    let mut h = Harness::new(Document::new("First wall").unwrap());
    h.click_label("Wood");
    h.click_label("Paneling");
    assert!(h.app.current().sketch.model_active());
    assert!(h.texts().iter().any(|label| label == "Wall width"));
    h.type_into_field_and_enter("Wall width", "1200");
    h.click_label("Create your first panel stock");
    h.click_label("Apply");
    h.until("the stock form to save and return", |app| {
        app.current().session.revision() == 1
    });
    h.click_label("Split every second row");
    h.until("a valid native wall preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert!(
        model::paneling_pieces(h.app.current().session.document())
            .unwrap()
            .is_empty()
    );
    h.click_label("Apply");
    h.until("an applied wall layout", |app| {
        app.current().session.revision() == 2
    });
    let project = h.app.current();
    assert!(!project.sketch.model_active());
    let panels = model::paneling_pieces(project.session.document()).unwrap();
    let first: Vec<_> = panels.values().filter(|piece| piece.course == 1).collect();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].cover_length_mm, 1200.);
    let second: Vec<_> = panels.values().filter(|piece| piece.course == 2).collect();
    assert_eq!(second.len(), 2);
    assert!(second.iter().all(|piece| piece.cover_length_mm == 600.));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    let document = h.app.current().session.document();
    assert!(model::paneling_pieces(document).unwrap().is_empty());
    assert!(document.entities().any(|entity| matches!(
        materials::read(entity),
        Ok(Some(materials::LibraryDefinition::Stock(_)))
    )));
}

use super::{ui_harness::Harness, *};
use multicad_core::{materials, model};

#[test]
fn manual_wall_editor_places_trims_applies_and_reopens_a_profiled_seam() {
    use multicad_core::{
        document::{Entity, EntityData, Mutation},
        materials::{
            Grain, LibraryDefinition,
            PanelEdgeProfile::{Groove, Tongue},
            PanelStockLayout, Stock, StockKind,
        },
    };
    let material = Entity::new(
        "OSB",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [175, 140, 90, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: material.id,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2200.,
            width_mm: 750.,
            grain: Grain::AlongLength,
        },
        paneling: Some(PanelStockLayout {
            cover_length_mm: 2190.,
            cover_width_mm: 745.,
            edges: [Groove, Tongue, Groove, Tongue],
        }),
    })
    .entity(EntityId::new(), "OSB tongued stock")
    .unwrap();
    let baseline = Document::new("Manual wall")
        .unwrap()
        .edited(&[Mutation::Insert(material), Mutation::Insert(stock)])
        .unwrap();
    let mut h = Harness::new(baseline.clone());
    h.click_label("Wood");
    h.click_label("Paneling");
    h.type_into_field("Wall height", "1490");
    h.click_label("Start empty");
    assert!(h.texts().iter().any(|label| label == "2D paneling layout"));
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Use Add piece to begin laying out the wall")
    );
    for (u, v) in [("0", "0"), ("-1440", "745"), ("750", "745")] {
        h.click_label("Add piece");
        h.click_at(egui::pos2(610., 482.));
        h.type_into_field("From left", u);
        h.type_into_field("From bottom", v);
        h.click_label("Trim to wall");
    }
    let can_apply = |app: &Application| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    };
    h.until("a complete manual wall preview", can_apply);
    assert_eq!(h.app.current().session.document(), &baseline);
    h.click_label("Apply");
    h.until("the manual layout commit", |app| {
        app.current().session.revision() == 1
    });
    let committed = h.app.current().session.document().clone();
    let pieces = model::paneling_pieces(&committed).unwrap();
    assert_eq!(pieces.len(), 3);
    assert!(
        pieces
            .values()
            .any(|piece| piece.u_mm == 750. && piece.v_mm == 745.)
    );
    let model = multicad_model::Compiler::default()
        .compile(&committed, 1)
        .unwrap();
    let volume: f64 = model
        .snapshot()
        .bodies
        .values()
        .map(|id| model.snapshot().shapes[id].volume_mm3)
        .sum();
    assert!((volume - 40_230_000.).abs() < 1e-3);

    let wall = committed
        .entities()
        .find(|entity| matches!(entity.data, EntityData::Assembly { .. }))
        .unwrap()
        .id;
    let mut bytes = vec![];
    multicad_core::project_file::write(
        &multicad_core::project_file::ProjectFile::new(committed.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let reopened = multicad_core::project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    h = Harness::new(reopened.document);
    h.click_label("Wood");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([*pieces.first_key_value().unwrap().0].into());
    assert!(
        !h.texts()
            .iter()
            .any(|label| label == "Edit panel placement")
    );
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([wall].into());
    h.click_label("Paneling");
    assert!(h.texts().iter().any(|label| label == "2D paneling layout"));
    let saved = model::paneling_layout_for(&committed, wall)
        .unwrap()
        .unwrap();
    assert_eq!(saved.layout.tiles.len(), 3);
    h.click_label("Choose a piece");
    h.click_label("Row 2, piece 2");
    h.type_into_field("From left", "749");
    let messages = h.texts();
    assert!(
        messages.iter().any(|label| label.contains("overlaps")),
        "{messages:?}"
    );
    assert!(!can_apply(&h.app));
    h.key(egui::Key::Enter);
    assert!(h.modeling());
    h.type_into_field("From left", "750");
    h.click_label("Rotate 90°");
    h.click_label("Rotate 90°");
    assert!(h.texts().iter().any(|label| label.contains("cannot join")));
    h.click_label("Rotate 90°");
    h.click_label("Rotate 90°");
    h.type_into_field("Cover width", "740");
    h.type_into_field("From left", "760");
    h.click_label("Row 2, piece 2");
    h.click_label("Row 2, piece 1");
    h.type_into_field("Cover width", "760");
    h.type_into_field("From left", "0");
    h.until("a preview of the seam at 760 mm", can_apply);
    h.click_label("Apply");
    h.until("the edited layout commit", |app| {
        app.current().session.revision() == 1
    });
    let edited = model::paneling_pieces(h.app.current().session.document()).unwrap();
    assert!(pieces.keys().eq(edited.keys()));
    assert!(
        edited
            .values()
            .any(|piece| piece.u_mm == 760. && piece.v_mm == 745.)
    );
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &committed);
}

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

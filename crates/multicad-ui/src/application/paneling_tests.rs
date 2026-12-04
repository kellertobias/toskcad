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
    h.click_label("Assistance");
    h.click_label("Wall paneling");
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
    let labels = h.texts();
    for action in [
        "Move or rotate panel",
        "Resize, move or rotate panel",
        "Edit 2D piece layout",
    ] {
        assert!(!labels.iter().any(|label| label == action), "{labels:?}");
    }
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([wall].into());
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Edit 2D piece layout")
    );
    h.click_label("Assistance");
    h.click_label("Wall paneling");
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
    h.click_label("Assistance");
    h.click_label("Wall paneling");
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

#[test]
fn optional_paneling_uses_an_existing_oversized_panel_and_preserves_its_native_machining() {
    use multicad_core::{
        commands::Actor,
        document::Mutation,
        materials::{
            Grain, LibraryDefinition,
            PanelEdgeProfile::{Groove, Tongue},
            PanelStockLayout, Stock, StockKind,
        },
        project_file::{self, FileLimits, ProjectFile},
    };

    const PANEL: &str = "Oversized OSB panel";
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
            length_mm: 1800.,
            width_mm: 750.,
            grain: Grain::AlongLength,
        },
        paneling: Some(PanelStockLayout {
            cover_length_mm: 1790.,
            cover_width_mm: 745.,
            edges: [Groove, Tongue, Groove, Tongue],
        }),
    })
    .entity(EntityId::new(), "1800 × 750 tongued OSB")
    .unwrap();
    let stock_id = stock.id;
    let stock_only = Document::new("Optional paneling")
        .unwrap()
        .edited(&[Mutation::Insert(material), Mutation::Insert(stock)])
        .unwrap();
    let latest_scene = |h: &mut Harness| {
        h.until("the canonical native panel scene", |app| {
            let p = app.current();
            p.scene
                .is_current(p.session.document().id(), p.session.revision())
        });
        h.app.current().scene.visible().unwrap().clone()
    };
    let checked = |h: &mut Harness| {
        h.until("the native checked draft", |app| {
            let p = app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        let p = h.app.current();
        p.sketch
            .model_for_tests()
            .display_scene(&p.session, &p.resources)
            .unwrap()
    };
    let apply = |h: &mut Harness, name| {
        let next = h.revision() + 1;
        h.click_label("Apply");
        h.until(name, |app| app.current().session.revision() == next);
    };
    let roundtrip = |document: &Document| {
        let mut bytes = vec![];
        project_file::write(
            &ProjectFile::new(document.clone()).unwrap(),
            &mut bytes,
            FileLimits::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            FileLimits::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(&reopened, document);
        reopened
    };

    let mut h = Harness::new(stock_only.clone());
    h.click_label("Wood");
    h.click_label("Panel");
    h.click_label("Done");
    h.type_into_field("Name", PANEL);
    h.type_into_field("Length", "3000");
    h.type_into_field("Width", "2000");
    assert_eq!(h.app.current().session.document(), &stock_only);
    let solid_bounds = Some([[0., 0., 0.], [3000., 2000., 18.]]);
    let preview = checked(&mut h);
    let [draft] = preview.instances() else {
        panic!("Expected one ordinary panel preview before defining paneling");
    };
    assert_eq!(preview.native_instance_bounds(draft.id), solid_bounds);
    apply(&mut h, "the ordinary 3000 × 2000 panel");
    let ordinary = h.app.current().session.document().clone();
    let feature = model::panels(&ordinary).next().unwrap().id;
    let panel = model::read_panel(&ordinary, feature).unwrap();
    let part = panel.output.body;
    assert_eq!((part, feature), (draft.id, draft.geometry));
    assert!(matches!(
        panel.source,
        model::PanelSource::Rectangle { stock, length, width, plane: model::PanelPlane::Xy, .. }
            if stock == stock_id && length == model::length(3000.) && width == model::length(2000.)
    ));
    assert!(
        model::attached_paneling_for(&ordinary, part)
            .unwrap()
            .is_none()
    );
    let scene = latest_scene(&mut h);
    assert_eq!(scene.instances().len(), 1);
    assert_eq!(scene.native_instance_bounds(part), solid_bounds);
    assert_eq!(scene.source_producer(part), Some(feature));

    let mut session = Session::new(ordinary).unwrap();
    let drill = model::prepare_machining(
        &session,
        0,
        Actor::local(Channel::Ui),
        "Blind bore before layout",
        &model::MachiningDefinition {
            generated_by: None,
            kind: model::MachiningKind::Drill {
                holes: vec![[450., 300.].map(model::length)],
                diameter: model::length(12.),
                depth: Some(model::length(8.)),
            },
            face: model::MachiningFace::Top,
            targets: vec![part],
            suppressed: false,
        },
    )
    .unwrap();
    let operation = drill.operation;
    let cut = drill.model.outputs[0].feature;
    session.commit(drill.model.prepared).unwrap();
    let baseline = session.document().clone();
    let verify_native = |scene: &crate::viewport::Scene| {
        assert_eq!(scene.instances().len(), 1);
        assert_eq!(scene.native_instance_bounds(part), solid_bounds);
        assert_eq!(scene.source_producer(part), Some(cut));
        for (x, y, expected) in [(450., 300., 10.), (480., 300., 18.)] {
            let hit = scene
                .pick_face(crate::viewport::Ray::new([x, y, 50.], [0., 0., -1.]).unwrap())
                .unwrap();
            assert_eq!(hit.instance, part);
            assert_eq!(hit.geometry, cut);
            assert!((hit.point_mm[2] - expected).abs() < 1e-5);
        }
    };

    let mut h = Harness::new(baseline.clone());
    verify_native(&latest_scene(&mut h));
    h.click_label("Wood");
    h.click_label("Assistance");
    h.click_label("Paneling");
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Select an existing panel")
    );
    h.click_label(PANEL);
    let assert_2d = |h: &mut Harness| {
        assert!(h.texts().iter().any(|label| label == "2D paneling layout"));
    };
    assert_2d(&mut h);
    assert_eq!(h.app.current().session.document(), &baseline);
    h.click_label("Cancel");

    if h.app.current().sketch.tree_selection_for_tests().is_empty() {
        h.click_label(PANEL);
    }
    h.click_label("Define Paneling");
    assert_2d(&mut h);
    assert_eq!(h.app.current().session.document(), &baseline);
    verify_native(&checked(&mut h));
    apply(&mut h, "the optional paneling layout");
    let with_layout = h.app.current().session.document().clone();
    for id in [part, feature, operation, cut] {
        assert_eq!(with_layout.get(id), baseline.get(id));
    }
    assert_eq!(model::panels(&with_layout).count(), 1);
    verify_native(&latest_scene(&mut h));

    let saved = model::attached_paneling_for(&with_layout, part)
        .unwrap()
        .expect("layout attached to the original panel");
    assert_eq!(
        (saved.layout.input.width_mm, saved.layout.input.height_mm),
        (3000., 2000.)
    );
    assert_eq!(saved.layout.input.plane, model::PanelPlane::Xy);
    assert_eq!(saved.layout.input.stock, stock_id);
    assert_eq!(saved.layout.tiles.len(), 6);
    let pieces = saved
        .pieces
        .as_ref()
        .expect("checked manufacturing receipts");
    assert_eq!(pieces.len(), 6);
    let cover_area: f64 = pieces
        .iter()
        .map(|piece| piece.cover_length_mm * piece.cover_width_mm)
        .sum();
    assert_eq!(cover_area, 3000. * 2000.);
    let first = pieces
        .iter()
        .find(|p| p.course == 1 && p.position == 1)
        .unwrap();
    assert_eq!([first.cut_length_mm, first.cut_width_mm], [1800., 750.]);
    assert_eq!(
        first.factory_edges,
        [Some(Groove), Some(Tongue), Some(Groove), Some(Tongue)]
    );
    let clipped = pieces
        .iter()
        .find(|p| p.course == 3 && p.position == 2)
        .unwrap();
    assert_eq!([clipped.u_mm, clipped.v_mm], [1790., 1490.]);
    assert_eq!(
        [clipped.cover_length_mm, clipped.cover_width_mm],
        [1210., 510.]
    );
    assert_eq!(
        clipped.factory_edges,
        [Some(Groove), None, Some(Groove), None]
    );

    let compiled = multicad_model::Compiler::default()
        .compile(&with_layout, h.revision())
        .unwrap();
    let cuts = compiled.cut_list(&with_layout).unwrap();
    let [cut_list] = cuts.as_slice() else {
        panic!("Paneling should keep one native cut record for the original Part");
    };
    assert_eq!(cut_list.part, part);
    assert_eq!(&cut_list.paneling_tiles, pieces);
    let schedule =
        multicad_model::schedules::cut_list_schedule(&with_layout, h.revision(), &cuts).unwrap();
    assert_eq!(schedule.rows.len(), 6);
    for column in ["U end", "V end"] {
        let index = schedule
            .columns
            .iter()
            .position(|name| name == column)
            .unwrap();
        assert!(
            schedule
                .rows
                .iter()
                .any(|row| row[index] == "Factory tongue")
        );
        assert!(schedule.rows.iter().any(|row| row[index] == "Cut square"));
    }

    let reopened = roundtrip(&with_layout);
    let stored = model::attached_paneling_for(&reopened, part)
        .unwrap()
        .unwrap();
    assert_eq!(stored.id, saved.id);
    assert_eq!(stored.layout, saved.layout);
    assert_eq!(stored.pieces, saved.pieces);
    let mut h = Harness::new(reopened);
    verify_native(&latest_scene(&mut h));
    h.click_label("Wood");
    h.click_label(PANEL);
    h.click_label("Assistance");
    h.click_label("Paneling");
    assert_2d(&mut h);
    h.click_label("Cancel");
    if h.app.current().sketch.tree_selection_for_tests().is_empty() {
        h.click_label(PANEL);
    }
    let labels = h.texts();
    for action in ["Edit 2D piece layout", "Move or rotate panel"] {
        assert_eq!(
            labels.iter().filter(|label| *label == action).count(),
            1,
            "{action} in {labels:?}"
        );
    }
    assert!(
        !labels
            .iter()
            .any(|label| label == "Resize, move or rotate panel")
    );

    h.click_label("Move or rotate panel");
    let placement = h.texts();
    for field in ["Position X", "Face direction", "Rotation about face"] {
        assert!(
            placement.iter().any(|label| label == field),
            "{placement:?}"
        );
    }
    for unrelated in ["Length", "Width", "Panel stock", "2D paneling layout"] {
        assert!(
            !placement.iter().any(|label| label == unrelated),
            "{placement:?}"
        );
    }
    assert_eq!(h.app.current().session.document(), &with_layout);
    h.click_label("Cancel");
    if h.app.current().sketch.tree_selection_for_tests().is_empty() {
        h.click_label(PANEL);
    }
    h.click_label("Edit 2D piece layout");
    assert_2d(&mut h);
    assert!(!h.texts().iter().any(|label| label == "Position X"));
    h.click_label("Remove paneling");
    verify_native(&checked(&mut h));
    assert_eq!(h.app.current().session.document(), &with_layout);
    apply(&mut h, "removing only the saved layout");
    assert_eq!(h.app.current().session.document(), &baseline);
    assert!(
        model::attached_paneling_for(h.app.current().session.document(), part)
            .unwrap()
            .is_none()
    );
    verify_native(&latest_scene(&mut h));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &with_layout);
    verify_native(&latest_scene(&mut h));
}

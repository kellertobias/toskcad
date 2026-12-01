//! CAD-430: the panel inspector edits position (X/Y/Z with units) and
//! orientation (face direction preset and rotation). Each edit runs through
//! the full application with real pointer and key events and applies as
//! one canonical transaction.
use super::ui_harness::Harness;
use super::*;
use multicad_core::{
    materials::{Grain, LibraryDefinition, Stock, StockKind, prepare_library},
    model::{self, PanelFacing},
};
use std::time::{Duration, Instant};

fn ui() -> Actor {
    Actor::local(Channel::Ui)
}
/// One 600 × 400 panel of 18 mm stock on XY at the origin.
fn panel_document() -> (Document, EntityId, EntityId) {
    let mut s = Session::new(Document::new("Panel placement").unwrap()).unwrap();
    let birch = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: birch.id,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2500.,
            width_mm: 1250.,
            grain: Grain::AlongLength,
        },
    })
    .entity(EntityId::new(), "Ply 18")
    .unwrap();
    let stock_id = stock.id;
    s.commit(prepare_library(&s, 0, ui(), &[birch, stock]).unwrap())
        .unwrap();
    let request = model::PanelRequest::new(
        "Panel 1",
        model::PanelDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            source: model::PanelSource::Rectangle {
                stock: stock_id,
                plane: model::PanelPlane::Xy,
                origin: [0., 0., 0.].map(model::length),
                length: model::length(600.),
                width: model::length(400.),
            },
            grain: model::GrainAxis::U,
            edges: Default::default(),
            oversize: None,
        },
    );
    let p = model::prepare_panel(&s, s.revision(), ui(), &request).unwrap();
    s.commit(p.prepared).unwrap();
    (s.document().clone(), request.feature, request.body)
}

#[test]
fn repeated_moves_group_without_hiding_editable_placement_dependencies() {
    use crate::{model_tree::NodeKind, modeling::ModelingTool};
    use multicad_core::{
        constraint_sketch::Dimension, document::Mutation, parameters::BoundExpression,
    };

    let (document, producer, part) = panel_document();
    let mut session = Session::new(document).unwrap();
    let step = Entity::new(
        "step",
        EntityData::Parameter {
            expression: "25".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    let step_id = step.id;
    let prepared = session
        .prepare(multicad_core::commands::Request {
            expected_revision: session.revision(),
            actor: ui(),
            label: "Add placement step".into(),
            edits: vec![Mutation::Insert(step)],
        })
        .unwrap();
    session.commit(prepared).unwrap();
    let mut first_move = model::NumericTransform::default();
    first_move.translation[0] = Dimension::Expression {
        expression: BoundExpression::bind(session.document(), "=$step", "mm", None).unwrap(),
    };
    let rotation = model::NumericTransform {
        angle: model::angle(90.),
        ..Default::default()
    };
    let mut tip = producer;
    let [first, second] = [first_move, rotation].map(|parameters| {
        let request = model::TransformRequest::new(
            model::BodyInput {
                body: part,
                producer: tip,
            },
            parameters,
        );
        let prepared =
            model::prepare_transform(&session, session.revision(), ui(), &request).unwrap();
        session.commit(prepared.prepared).unwrap();
        tip = request.feature;
        tip
    });
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    let history = |h: &mut Harness| {
        let p = h.app.current_mut();
        p.sketch
            .tree_rows_for_tests(&p.session)
            .into_iter()
            .filter(|row| row.history_of == Some(part))
            .collect::<Vec<_>>()
    };
    let bounds = |h: &Harness| {
        h.app
            .current()
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(part)
            .unwrap()
    };
    let check_bounds = |actual: [[f64; 3]; 2], expected: [[f64; 3]; 2]| {
        assert!(
            actual
                .into_iter()
                .flatten()
                .zip(expected.into_iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-6),
            "{actual:?}"
        );
    };

    h.click_label("Expand feature history for Panel 1");
    let collapsed = history(&mut h);
    assert_eq!(collapsed.len(), 2);
    assert_eq!(collapsed[1].kind, NodeKind::PlacementHistory);
    assert_eq!(collapsed[1].name, "Moves and rotations (2)");
    assert!(!collapsed[1].expanded);
    check_bounds(bounds(&h), [[-400., 25., 0.], [0., 625., 18.]]);

    h.click_label("Moves and rotations (2)");
    let expanded = history(&mut h);
    assert!(expanded[1].expanded);
    assert_eq!([expanded[2].id, expanded[3].id], [first, second]);
    assert!(
        expanded[2..]
            .iter()
            .all(|row| row.depth == expanded[1].depth + 1)
    );
    h.click_label("1. Move / rotate Part");
    assert_eq!(
        h.app.current().sketch.tree_selection_for_tests(),
        &[first].into()
    );
    h.click_label("Edit Move / rotate Part");
    assert!(h.texts().iter().any(|label| label == "=$step"));
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &before);

    h.click_label("Panel 1");
    h.app
        .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
        .unwrap();
    h.type_into_field_and_enter("X", "40");
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked third move", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    h.click_label("Apply");
    let scene_current = |app: &Application| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    };
    h.until("the part after the third move", scene_current);
    let after = h.app.current().session.document().clone();
    assert_eq!(
        model::read_transform(&after, first)
            .unwrap()
            .parameters
            .translation[0]
            .expression()
            .unwrap()
            .bindings[0]
            .target,
        step_id
    );
    assert_eq!(after.get(second), before.get(second));
    let rows = history(&mut h);
    assert!(rows[1].expanded);
    assert_eq!(rows[1].name, "Moves and rotations (3)");
    h.click_label("Collapse Moves and rotations (3)");
    assert_eq!(history(&mut h).len(), 2);
    let moved_bounds = [[-360., 25., 0.], [40., 625., 18.]];
    check_bounds(bounds(&h), moved_bounds);
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    h.until("the part before the third move", scene_current);
    assert_eq!(history(&mut h)[1].name, "Moves and rotations (2)");
    check_bounds(bounds(&h), [[-400., 25., 0.], [0., 625., 18.]]);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    h.until("the restored third move", scene_current);
    assert_eq!(history(&mut h)[1].name, "Moves and rotations (3)");
    assert_eq!(h.app.current().session.document(), &after);
    check_bounds(bounds(&h), moved_bounds);
}

fn open(h: &mut Harness, feature: EntityId) {
    h.until("the current model", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let p = h.app.current_mut();
    p.sketch
        .begin_feature_edit(&p.session, &p.resources, &p.scene, feature, Channel::Ui)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.texts().iter().any(|t| t == "Position X") {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the panel inspector"
        );
    }
}
fn placement(h: &Harness, part: EntityId) -> model::PanelPlacement {
    let p = h.app.current();
    model::panel_placement(p.session.document(), p.session.parameters(), part).unwrap()
}
fn history(h: &Harness, part: EntityId) -> usize {
    match &h.app.current().session.document().get(part).unwrap().data {
        EntityData::Part { features, .. } => features.len(),
        _ => panic!("Part expected"),
    }
}
fn applied(h: &mut Harness, what: &str, revision: u64) {
    h.until(what, |app| app.current().session.revision() == revision);
    assert!(!h.modeling(), "{what} closes the inspector edit");
}

#[test]
fn the_panel_inspector_edits_position_face_direction_and_rotation_one_step_each() {
    let (document, feature, part) = panel_document();
    let mut h = Harness::new(document);
    open(&mut h, feature);
    let texts = h.texts();
    for shown in [
        "Position X",
        "Position Y",
        "Position Z",
        "Face direction",
        "+Z · face up",
        "Rotation about face",
    ] {
        assert!(texts.iter().any(|t| t == shown), "{shown} in {texts:?}");
    }

    // Position: typed value, Enter applies one transaction in the feature.
    let start = h.revision();
    h.type_into_field_and_enter("Position X", "150");
    applied(&mut h, "the position edit", start + 1);
    let read = placement(&h, part);
    assert_eq!(read.origin_mm, [150., 0., 0.]);
    assert_eq!(read.facing, Some(PanelFacing::PosZ));
    assert_eq!(history(&h, part), 1);

    // Orientation preset: open the combo, pick face down, Enter applies.
    open(&mut h, feature);
    h.click_label("+Z · face up");
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h.texts().iter().any(|t| t == "−Z · face down") {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the presets"
        );
    }
    h.click_label("−Z · face down");
    h.until("the face-down preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    h.key(egui::Key::Enter);
    applied(&mut h, "the preset edit", start + 2);
    let read = placement(&h, part);
    assert_eq!(read.facing, Some(PanelFacing::NegZ));
    assert_eq!(read.origin_mm, [150., 0., 0.]);
    // Carried by one trailing Move / rotate.
    assert_eq!(history(&h, part), 2);

    // Rotation about the face: the same Move / rotate changes in place.
    open(&mut h, feature);
    h.type_into_field_and_enter("Rotation about face", "90");
    applied(&mut h, "the rotation edit", start + 3);
    let read = placement(&h, part);
    assert_eq!(read.facing, Some(PanelFacing::NegZ));
    assert!((read.rotation_deg - 90.).abs() < 1e-9, "{read:?}");
    assert_eq!(read.origin_mm, [150., 0., 0.]);
    assert_eq!(history(&h, part), 2);

    // One Undo reverts only the rotation.
    let p = h.app.current_mut();
    let revision = p.session.revision();
    p.session.undo(revision, ui()).unwrap();
    let read = placement(&h, part);
    assert_eq!(read.facing, Some(PanelFacing::NegZ));
    assert!(read.rotation_deg.abs() < 1e-9, "{read:?}");

    // Reopened, the inspector shows the placement made so far.
    open(&mut h, feature);
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "−Z · face down"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "150"), "{texts:?}");
}

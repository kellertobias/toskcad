//! CAD-430: the panel inspector edits position (X/Y/Z with units) and
//! orientation (face direction preset and rotation). Each edit runs through
//! the full application with real pointer and key events and applies as
//! one canonical transaction.
use super::ui_harness::{Harness, SIZE};
use super::*;
use multicad_core::{
    materials::{self, Grain, LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{self, PanelFacing},
};
use multicad_precision::PortableMath as _;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

fn ui() -> Actor {
    Actor::local(Channel::Ui)
}

fn stock_definitions(document: &Document) -> Vec<(EntityId, StockKind)> {
    document
        .entities()
        .filter_map(|entity| match materials::read(entity).unwrap() {
            Some(LibraryDefinition::Stock(stock)) => Some((entity.id, stock.specification)),
            _ => None,
        })
        .collect()
}

fn apply_resumed_stock_tool(h: &mut Harness) {
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked Model preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    h.app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
}

#[test]
fn project_and_wood_share_numbered_panel_stock_defaults_and_keep_typed_names() {
    let mut h = Harness::new(Document::new("Numbered panel stock").unwrap());
    h.click_label("Project");
    h.click_label("Materials");
    h.click_label("New panel stock");
    h.click_label("Apply");
    let names = |h: &Harness| {
        let document = h.app.current().session.document();
        stock_definitions(document)
            .into_iter()
            .filter(|(_, kind)| matches!(kind, StockKind::Panel { .. }))
            .map(|(id, _)| document.get(id).unwrap().name.clone())
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(names(&h), BTreeSet::from(["Panel stock 1".into()]));

    h.click_label("Model");
    h.click_label("Wood");
    h.click_label("Panel");
    h.click_label("Panel stock 1 · 18 mm");
    h.click_label("Create panel stock…");
    h.click_label("Apply");
    assert_eq!(
        names(&h),
        BTreeSet::from(["Panel stock 1".into(), "Panel stock 2".into()])
    );

    h.click_label("Panel stock 2 · 18 mm");
    let options = h.texts();
    for label in [
        "Panel stock 1 · 18 mm",
        "Panel stock 2 · 18 mm",
        "Create panel stock…",
    ] {
        assert!(options.iter().any(|option| option == label), "{label}");
    }
    h.click_label("Create panel stock…");
    h.type_into_field("Name", "Birch ply 18");
    h.click_label("Apply");
    assert_eq!(
        names(&h),
        BTreeSet::from([
            "Birch ply 18".into(),
            "Panel stock 1".into(),
            "Panel stock 2".into()
        ])
    );
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Birch ply 18 · 18 mm")
    );
}

#[test]
fn first_panel_stock_action_resumes_the_same_draft() {
    let mut h = Harness::new(Document::new("First panel stock").unwrap());
    h.click_label("Wood");
    h.click_label("Panel");
    h.type_into_field_and_enter("Length", "725");
    let revision = h.app.current().session.revision();

    h.click_label("Create your first panel stock");
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.revision(), revision);
    assert!(stock_definitions(h.app.current().session.document()).is_empty());
    h.click_label("Create your first panel stock");
    h.click_label("Apply");
    assert_eq!(h.app.current().session.revision(), revision + 1);
    let stocks = stock_definitions(h.app.current().session.document());
    let [(stock, StockKind::Panel { .. })] = stocks.as_slice() else {
        panic!("the first shared definition must be panel stock");
    };
    let stock = *stock;
    assert!(
        !h.texts()
            .iter()
            .any(|label| label == "Create your first panel stock")
    );

    apply_resumed_stock_tool(&mut h);
    let document = h.app.current().session.document();
    let panel = model::panels(document).next().unwrap();
    let panel = model::read_panel(document, panel.id).unwrap();
    assert_eq!(document.get(panel.output.body).unwrap().name, "Wood - 1");
    assert!(
        matches!(panel.source, model::PanelSource::Rectangle { stock: chosen, length, .. }
        if chosen == stock && length == model::length(725.))
    );
}

#[test]
fn first_batten_stock_action_ignores_an_incompatible_profile() {
    let mut session = Session::new(Document::new("First batten stock").unwrap()).unwrap();
    let material = Entity::new(
        "Steel",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [175, 175, 180, 255],
            section_hatch: None,
        },
    );
    let incompatible = LibraryDefinition::Stock(Stock {
        material: material.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "Round bar".into(),
            length_mm: 1000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: None,
            shape: ProfileShape::Round,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "Incompatible round bar")
    .unwrap();
    let incompatible_id = incompatible.id;
    session
        .commit(prepare_library(&session, 0, ui(), &[material, incompatible]).unwrap())
        .unwrap();

    let mut h = Harness::new(session.document().clone());
    h.click_label("Wood");
    h.click_label("Batten");
    h.type_into_field_and_enter("Name", "My drafted batten");
    let revision = h.app.current().session.revision();
    h.click_label("Create batten stock");
    h.click_label("Apply");
    assert_eq!(h.app.current().session.revision(), revision + 1);
    let stock = stock_definitions(h.app.current().session.document())
        .into_iter()
        .find_map(|(id, kind)| {
            (id != incompatible_id
                && matches!(
                    kind,
                    StockKind::Profile {
                        shape: ProfileShape::Rectangular,
                        wall_mm: None,
                        ..
                    }
                ))
            .then_some(id)
        })
        .expect("solid rectangular batten stock");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "My drafted batten"));
    assert!(
        !labels
            .iter()
            .any(|label| label == "Create batten stock" || label == "Incompatible round bar")
    );

    apply_resumed_stock_tool(&mut h);
    let document = h.app.current().session.document();
    let member = model::members(document).next().unwrap();
    assert_eq!(
        model::read_member(document, member.id).unwrap().stock,
        stock
    );
}
fn panel_stock_session() -> (Session, EntityId) {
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
        paneling: None,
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
    (s, stock_id)
}

/// One 600 × 400 panel of 18 mm stock on XY at the origin.
fn panel_document() -> (Document, EntityId, EntityId) {
    panel_document_with_size([600., 400.])
}

fn panel_document_with_size([length, width]: [f64; 2]) -> (Document, EntityId, EntityId) {
    let (mut s, stock_id) = panel_stock_session();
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
                length: model::length(length),
                width: model::length(width),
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

fn open_rectangular_panel_draft(document: &Document) -> Harness {
    let mut h = Harness::new(document.clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Wood");
    h.click_label("Panel");
    h
}

fn apply_rectangular_panel_draft(h: &mut Harness) -> (EntityId, model::PanelDefinition) {
    let revision = h.revision();
    h.until("the native panel preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    h.click_label("Apply");
    applied(h, "the panel Apply", revision + 1);
    let document = h.app.current().session.document();
    let mut panels = model::panels(document);
    let feature = panels.next().expect("the applied panel").id;
    assert!(panels.next().is_none());
    (feature, model::read_panel(document, feature).unwrap())
}

fn panel_gizmo_camera(h: &mut Harness, target: [f32; 3]) {
    h.app.current_mut().sketch.camera = crate::camera::Camera {
        target,
        scale: 0.55,
        ..Default::default()
    };
    h.frame(vec![]);
}

fn painted_panel_gizmo_shaft(out: &egui::FullOutput, color: egui::Color32) -> [egui::Pos2; 2] {
    out.shapes
        .iter()
        .find_map(|clip| match &clip.shape {
            egui::Shape::LineSegment { points, stroke }
                if points[0].distance(points[1]) > 25. && stroke.color == color =>
            {
                Some(*points)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("painted translation shaft with color {color:?}"))
}

fn painted_panel_gizmo_z_ring(out: &egui::FullOutput) -> &[egui::Pos2] {
    out.shapes
        .iter()
        .find_map(|clip| match &clip.shape {
            egui::Shape::Path(path)
                if path.points.len() > 40
                    && !path.closed
                    && matches!(path.stroke.color, egui::epaint::ColorMode::Solid(color)
                        if color == egui::Color32::from_rgb(52, 112, 211)) =>
            {
                Some(path.points.as_slice())
            }
            _ => None,
        })
        .expect("painted blue Z rotation ring")
}

fn drag_panel_gizmo(h: &mut Harness, rotation: bool) {
    use egui::{Color32, Event, PointerButton};

    h.frame(vec![Event::PointerGone]);
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let camera = sketch.camera;
    let out = h.render(vec![]);
    let (from, to) = if rotation {
        let ring = painted_panel_gizmo_z_ring(&out);
        let steps = ring.len() - 1;
        (ring[steps / 8], ring[3 * steps / 8])
    } else {
        let shaft = painted_panel_gizmo_shaft(&out, Color32::from_rgb(194, 55, 61));
        let from = shaft[0].lerp(shaft[1], 0.90);
        let project = |world| {
            let [x, y, _] = camera.project(world, viewport);
            egui::pos2(x, y)
        };
        (from, from + (project([100., 0., 0.]) - project([0.; 3])))
    };
    out.drop_without_applying_deltas();
    assert!(viewport.contains(from) && viewport.contains(to));

    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(from)]);
    h.frame(vec![button(from, true)]);
    for step in 1..=4 {
        h.frame(vec![Event::PointerMoved(from.lerp(to, step as f32 / 4.))]);
    }
    h.frame(vec![button(to, false)]);
}

fn checked_panel_gizmo_scene(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    h.until("the native viewport placement preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn applied_panel_gizmo_scene(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    h.until("the applied native viewport placement", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    h.app.current().scene.visible().unwrap().clone()
}

fn assert_panel_gizmo_bounds(
    scene: &crate::viewport::Scene,
    part: EntityId,
    expected: [[f64; 3]; 2],
) {
    let actual = scene.native_instance_bounds(part).unwrap();
    assert!(
        actual
            .into_iter()
            .flatten()
            .zip(expected.into_iter().flatten())
            .all(|(a, b)| (a - b).abs() < 1e-4),
        "Expected native panel bounds {expected:?}, received {actual:?}"
    );
}

#[test]
fn move_gizmo_handle_clicks_stage_exact_world_coordinates_and_rotation() {
    use crate::camera::Camera;
    use egui::Color32;

    let (before, source, part) = panel_document();
    let mut h = Harness::new(before.clone());
    let original = applied_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&original, part, [[0., 0., 0.], [600., 400., 18.]]);
    h.click_label("Common");
    h.click_label("Panel 1");
    h.click_label("Move / Copy");
    panel_gizmo_camera(&mut h, [170., 200., 9.]);

    let stage_axis = |h: &mut Harness, color, caption, input| {
        h.frame(vec![egui::Event::PointerGone]);
        let out = h.render(vec![]);
        let [start, end] = painted_panel_gizmo_shaft(&out, color);
        out.drop_without_applying_deltas();
        h.click_at(start.lerp(end, 0.9));
        h.type_into_field_and_enter(caption, input);
    };
    let red = Color32::from_rgb(194, 55, 61);
    for (input, x) in [("30", 30.), ("50", 50.), ("+10", 60.), ("-5", 55.)] {
        stage_axis(&mut h, red, "Exact Move X", input);
        let scene = checked_panel_gizmo_scene(&mut h);
        // The default pivot is the panel center. The exact coordinate is the
        // shown world anchor, so only the difference from 300 translates X.
        assert_panel_gizmo_bounds(&scene, part, [[x - 300., 0., 0.], [x + 300., 400., 18.]]);
    }
    stage_axis(
        &mut h,
        Color32::from_rgb(39, 146, 88),
        "Exact Move Y",
        "+20",
    );
    let shifted_y = checked_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&shifted_y, part, [[-245., 20., 0.], [355., 420., 18.]]);
    stage_axis(
        &mut h,
        Color32::from_rgb(52, 112, 211),
        "Exact Move Z",
        "24",
    );
    let translated = checked_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&translated, part, [[-245., 20., 15.], [355., 420., 33.]]);

    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [55., 220., 24.],
        ..h.app.current().sketch.camera
    };
    let click_ring = |h: &mut Harness| {
        h.frame(vec![egui::Event::PointerGone]);
        let out = h.render(vec![]);
        let ring = painted_panel_gizmo_z_ring(&out);
        let diagonal = ring[(ring.len() - 1) / 8];
        out.drop_without_applying_deltas();
        h.click_at(diagonal);
    };
    click_ring(&mut h);
    h.type_into_field_and_enter("Exact Rotate Z", "90");
    let quarter_turn = checked_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&quarter_turn, part, [[-145., -80., 15.], [255., 520., 33.]]);
    click_ring(&mut h);
    h.type_into_field_and_enter("Exact Rotate Z", "+45");
    let positive_delta = checked_panel_gizmo_scene(&mut h);
    let half_extent = 500. * std::f64::consts::FRAC_1_SQRT_2;
    assert_panel_gizmo_bounds(
        &positive_delta,
        part,
        [
            [55. - half_extent, 220. - half_extent, 15.],
            [55. + half_extent, 220. + half_extent, 33.],
        ],
    );

    click_ring(&mut h);
    h.type_into_field_and_enter("Exact Rotate Z", "-15");
    let rotated = checked_panel_gizmo_scene(&mut h);
    let (sin, cos) = 120_f64.to_radians().portable_sin_cos();
    let half_x = 300. * cos.abs() + 200. * sin.abs();
    let half_y = 300. * sin.abs() + 200. * cos.abs();
    let expected = [
        [55. - half_x, 220. - half_y, 15.],
        [55. + half_x, 220. + half_y, 33.],
    ];
    assert_panel_gizmo_bounds(&rotated, part, expected);

    click_ring(&mut h);
    h.type_into_field("Exact Rotate Z", "180");
    h.key(egui::Key::Escape);
    assert!(!h.texts().iter().any(|label| label == "Exact Rotate Z"));
    let after_escape = checked_panel_gizmo_scene(&mut h);
    assert_eq!(
        after_escape.native_instance_bounds(part),
        rotated.native_instance_bounds(part)
    );
    assert_eq!(h.app.current().session.document(), &before);

    let revision = h.revision();
    h.click_label("Apply");
    applied(&mut h, "one exact gizmo Move Apply", revision + 1);
    let current = applied_panel_gizmo_scene(&mut h);
    assert_eq!(
        current.native_instance_bounds(part),
        rotated.native_instance_bounds(part)
    );
    let document = h.app.current().session.document();
    assert_eq!(document.get(source), before.get(source));
    let moved = model::read_transform(document, current.source_producer(part).unwrap()).unwrap();
    assert_eq!(
        moved.parameters.translation,
        [-245., 20., 15.].map(model::length)
    );
    let angle = moved
        .parameters
        .angle
        .value_in(multicad_core::parameters::Unit::Degree, None)
        .unwrap();
    assert!(
        (angle - 120.).abs() < 1e-8,
        "the authored rotation was {angle} degrees"
    );

    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    let restored = applied_panel_gizmo_scene(&mut h);
    assert_eq!(h.app.current().session.document(), &before);
    assert_eq!(
        restored.native_instance_bounds(part),
        original.native_instance_bounds(part)
    );
}

#[test]
fn panel_viewport_gizmo_sizes_moves_and_rotates_a_new_stock_panel_before_apply() {
    let (session, stock) = panel_stock_session();
    let mut h = open_rectangular_panel_draft(session.document());
    panel_gizmo_camera(&mut h, [230., 200., 9.]);
    h.type_into_field("Length (u)", "600");
    h.type_into_field("Width (v)", "300");
    h.click_label("Done");

    let sized = checked_panel_gizmo_scene(&mut h);
    let [panel] = sized.instances() else {
        panic!("Expected one staged panel");
    };
    let part = panel.id;
    assert_panel_gizmo_bounds(&sized, part, [[0., 0., 0.], [600., 300., 18.]]);

    drag_panel_gizmo(&mut h, false);
    let translated = checked_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&translated, part, [[100., 0., 0.], [700., 300., 18.]]);
    drag_panel_gizmo(&mut h, true);
    let rotated = checked_panel_gizmo_scene(&mut h);
    let finished = [[-200., 0., 0.], [100., 600., 18.]];
    assert_panel_gizmo_bounds(&rotated, part, finished);
    assert_eq!(h.app.current().session.document(), session.document());

    let (feature, panel) = apply_rectangular_panel_draft(&mut h);
    assert_eq!(panel.output.body, part);
    assert!(matches!(
        panel.source,
        model::PanelSource::Rectangle { stock: chosen, length, width, .. }
            if chosen == stock && length == model::length(600.) && width == model::length(300.)
    ));
    let where_now = placement(&h, part);
    assert_eq!(where_now.facing, Some(PanelFacing::PosZ));
    assert!((where_now.rotation_deg - 90.).abs() < 1e-4);
    assert!((where_now.origin_mm[0] - 100.).abs() < 1e-4);
    assert_eq!(
        model::panel_feature(h.app.current().session.document(), part),
        Some(feature)
    );
    let applied = applied_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&applied, part, finished);
    assert_eq!(
        applied.native_instance_bounds(part),
        rotated.native_instance_bounds(part)
    );
}

#[test]
fn panel_viewport_gizmo_moves_a_reopened_panel_with_its_later_bore() {
    use multicad_core::project_file::{self, FileLimits, ProjectFile};

    let (document, source, part) = panel_document();
    let mut session = Session::new(document).unwrap();
    let bore = model::prepare_machining(
        &session,
        session.revision(),
        ui(),
        "Blind bore",
        &model::MachiningDefinition {
            generated_by: None,
            kind: model::MachiningKind::Drill {
                holes: vec![[260., 110.].map(model::length)],
                diameter: model::length(12.),
                depth: Some(model::length(8.)),
            },
            face: model::MachiningFace::Top,
            targets: vec![part],
            suppressed: false,
        },
    )
    .unwrap();
    let cut = bore.model.outputs[0].feature;
    session.commit(bore.model.prepared).unwrap();
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        FileLimits::default(),
    )
    .unwrap();
    let before = project_file::read(
        &mut bytes.as_slice(),
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&before, session.document());

    let face_height = |scene: &crate::viewport::Scene, x, y| {
        let hit = scene
            .pick_face(crate::viewport::Ray::new([x, y, 50.], [0., 0., -1.]).unwrap())
            .expect("a native face under the world-space bore probe");
        assert_eq!(hit.instance, part);
        hit.point_mm[2]
    };
    let mut h = Harness::new(before.clone());
    let original = applied_panel_gizmo_scene(&mut h);
    assert!((face_height(&original, 260., 110.) - 10.).abs() < 1e-5);
    assert!((face_height(&original, 490., 160.) - 18.).abs() < 1e-5);
    h.click_label("Common");
    h.click_label("Panel 1");
    h.click_label("Move / Copy");
    panel_gizmo_camera(&mut h, [380., 200., 9.]);
    drag_panel_gizmo(&mut h, false);
    let translated = checked_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&translated, part, [[100., 0., 0.], [700., 400., 18.]]);
    assert!((face_height(&translated, 360., 110.) - 10.).abs() < 1e-5);
    drag_panel_gizmo(&mut h, true);
    let rotated = checked_panel_gizmo_scene(&mut h);
    let finished = [[200., -100., 0.], [600., 500., 18.]];
    assert_panel_gizmo_bounds(&rotated, part, finished);
    let verify_bore = |scene| {
        assert!((face_height(scene, 490., 160.) - 10.).abs() < 1e-5);
        assert!((face_height(scene, 260., 110.) - 18.).abs() < 1e-5);
    };
    verify_bore(&rotated);
    assert_eq!(h.app.current().session.document(), &before);

    let revision = h.revision();
    h.click_label("Apply");
    applied(&mut h, "the Move of the bored panel", revision + 1);
    let scene = applied_panel_gizmo_scene(&mut h);
    assert_panel_gizmo_bounds(&scene, part, finished);
    assert_eq!(
        scene.native_instance_bounds(part),
        rotated.native_instance_bounds(part)
    );
    verify_bore(&scene);
    let document = h.app.current().session.document();
    assert_eq!(document.get(source), before.get(source));
    assert_eq!(document.get(cut), before.get(cut));
    let producer = scene.source_producer(part).unwrap();
    let moved = model::read_transform(document, producer).unwrap();
    assert_eq!(
        moved.input,
        model::BodyInput {
            body: part,
            producer: cut
        }
    );
}

#[test]
fn rectangular_panel_applies_from_four_basic_fields_with_optional_settings_closed() {
    let (session, stock_id) = panel_stock_session();
    let mut h = open_rectangular_panel_draft(session.document());
    let texts = h.texts();
    for label in [
        "Name",
        "Panel stock",
        "Ply 18 · 18 mm",
        "Length",
        "Width",
        "Define Grain",
        "Define Edge Treatment",
    ] {
        assert!(
            texts.iter().any(|text| text == label),
            "{label} in {texts:?}"
        );
    }
    for label in ["Along width", "Length start", "Oversize", "Origin X"] {
        assert!(
            !texts.iter().any(|text| text == label),
            "{label} in {texts:?}"
        );
    }
    assert_eq!(h.app.current().session.document(), session.document());

    let (_, panel) = apply_rectangular_panel_draft(&mut h);
    let model::PanelSource::Rectangle {
        stock,
        plane,
        origin,
        length,
        width,
    } = panel.source
    else {
        panic!("Rectangular panel expected");
    };
    assert_eq!(stock, stock_id);
    assert_eq!(plane, model::PanelPlane::Xy);
    assert_eq!(origin, [0.; 3].map(model::length));
    assert_eq!(length, model::length(800.));
    assert_eq!(width, model::length(400.));
    assert_eq!(panel.grain, model::GrainAxis::Free);
    assert!(panel.edges.is_empty());
    assert!(panel.oversize.is_none());
    h.until("the applied panel geometry", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let bounds = h
        .app
        .current()
        .scene
        .visible()
        .unwrap()
        .native_instance_bounds(panel.output.body)
        .unwrap();
    assert_eq!(bounds, [[0., 0., 0.], [800., 400., 18.]]);
}

#[test]
fn rectangular_panel_grain_and_edge_treatment_keep_values_when_collapsed_and_reedited() {
    use egui::accesskit::{Role, Toggled};

    const GRAIN: &str = "Define Grain";
    const EDGES: &str = "Define Edge Treatment";
    const BANDING: &str = "Edge banding (glued edge strip)";
    const DIRECTION: &str = "Along width";
    const EDGE: &str = "Length start";
    const THICKNESS: &str = "Edge strip thickness";
    const OVERSIZE: &str = "Oversize";

    let scroll_to = |h: &mut Harness, caption, amount, room_below| {
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let inspector = egui::pos2((viewport.right() + SIZE.x) * 0.5, viewport.center().y);
        for _ in 0..8 {
            let out = h.render(vec![]);
            let visible = out.shapes.iter().any(|clip| {
                let egui::Shape::Text(text) = &clip.shape else {
                    return false;
                };
                let mut bounds = text.visual_bounding_rect();
                bounds.max.y += room_below;
                text.galley.text() == caption && clip.clip_rect.contains_rect(bounds)
            });
            out.drop_without_applying_deltas();
            if visible {
                return;
            }
            h.frame(vec![
                egui::Event::PointerMoved(inspector),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., amount),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            for _ in 0..10 {
                h.frame(vec![]);
            }
        }
        panic!(
            "{caption} must be reachable in the Inspector, saw {:?}",
            h.texts()
        );
    };
    let toggled = |h: &mut Harness, label, role| {
        let out = h.render(vec![]);
        let value = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == role && node.label() == Some(label))
                    .then(|| node.toggled())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing state for {label}"));
        out.drop_without_applying_deltas();
        value
    };
    let text_value = |h: &mut Harness, label| {
        let out = h.render(vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let (caption, _) = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Label && node.value() == Some(label))
            .unwrap_or_else(|| panic!("Missing {label} caption"));
        let value = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == Role::TextInput && node.labelled_by().contains(caption))
                    .then(|| node.value().map(str::to_owned))
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing {label} input"));
        out.drop_without_applying_deltas();
        value
    };
    let verify_edges = |h: &mut Harness| {
        assert_eq!(toggled(h, EDGE, Role::CheckBox), Toggled::True);
        scroll_to(h, THICKNESS, -130., 34.);
        assert_eq!(text_value(h, THICKNESS), "1.5");
        scroll_to(h, OVERSIZE, -130., 34.);
        assert_eq!(text_value(h, OVERSIZE), "3.5");
        scroll_to(h, EDGES, 130., 0.);
    };

    let (session, _) = panel_stock_session();
    let mut h = open_rectangular_panel_draft(session.document());
    h.click_label(GRAIN);
    assert!(!h.texts().iter().any(|label| label == OVERSIZE));
    h.click_label(DIRECTION);
    h.click_label(GRAIN);
    assert!(!h.texts().iter().any(|label| label == DIRECTION));
    h.click_label(GRAIN);
    assert_eq!(toggled(&mut h, DIRECTION, Role::RadioButton), Toggled::True);
    h.click_label(GRAIN);

    h.click_label(EDGES);
    assert!(!h.texts().iter().any(|label| label == DIRECTION));
    assert_eq!(toggled(&mut h, BANDING, Role::CheckBox), Toggled::True);
    scroll_to(&mut h, EDGE, -130., 0.);
    h.click_label(EDGE);
    assert_eq!(toggled(&mut h, EDGE, Role::CheckBox), Toggled::True);
    scroll_to(&mut h, THICKNESS, -130., 34.);
    h.type_into_field(THICKNESS, "1.5");
    scroll_to(&mut h, OVERSIZE, -130., 34.);
    h.type_into_field(OVERSIZE, "3.5");
    scroll_to(&mut h, EDGES, 130., 0.);
    h.click_label(EDGES);
    assert!(!h.texts().iter().any(|label| label == BANDING));
    h.click_label(EDGES);
    verify_edges(&mut h);
    h.click_label(EDGES);
    assert_eq!(h.app.current().session.document(), session.document());

    let (feature, panel) = apply_rectangular_panel_draft(&mut h);
    assert_eq!(panel.grain, model::GrainAxis::V);
    let [Some(strip), None, None, None] = panel.edges.bands() else {
        panic!("Only the length-start edge should be banded");
    };
    assert_eq!(strip.thickness, model::length(1.5));
    assert_eq!(panel.oversize, Some(model::length(3.5)));

    let applied = h.app.current().session.document().clone();
    open(&mut h, panel.output.body, "Resize, move or rotate panel");
    h.click_label(GRAIN);
    assert_eq!(toggled(&mut h, DIRECTION, Role::RadioButton), Toggled::True);
    h.click_label(GRAIN);
    h.click_label(EDGES);
    verify_edges(&mut h);
    h.click_label(EDGES);
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &applied);
    assert_eq!(
        model::panel_feature(&applied, panel.output.body),
        Some(feature)
    );
}

fn assert_pilot_rim(solid: &multicad_kernel::Solid, feature: EntityId, center: [f64; 3]) {
    use multicad_core::references::AnalyticGeometry;

    let topology = solid.topology_snapshot(feature, 0).unwrap();
    assert!(
        topology.elements.iter().any(|element| {
            matches!(element.geometry, Some(AnalyticGeometry::CircularArc { frame, radius_mm, .. })
            if (radius_mm - 2.).abs() < 1e-6
                && frame.origin_mm.into_iter().zip(center).all(|(a, b)| (a - b).abs() < 1e-6))
        }),
        "Expected a radius-2 pilot rim at {center:?}"
    );
}

#[test]
fn german_wood_machining_localizes_controls_without_changing_user_text() {
    let (before, _, part) = panel_document();
    let mut renamed = before.get(part).unwrap().clone();
    renamed.name = "Wood".into();
    let before = before
        .edited(&[multicad_core::document::Mutation::Replace(renamed)])
        .unwrap();
    let mut h = Harness::new(before.clone());
    h.app
        .set_system_language(crate::localization::Language::German);
    h.click_label("Holz");
    h.click_label("Wood");
    h.click_label("Nut");
    let output = h.render(vec![]);
    let access = output.platform_output.accesskit_update.as_ref().unwrap();
    let languages_and_labels = (
        access
            .nodes
            .iter()
            .any(|(_, node)| node.language() == Some("de")),
        access
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Falz")),
        access
            .nodes
            .iter()
            .any(|(_, node)| node.label() == Some("Nut")),
    );
    output.drop_without_applying_deltas();
    assert_eq!(languages_and_labels, (true, true, true));
    h.click_label("Falz");
    assert!(h.texts().iter().any(|label| label == "Falz"));
    assert!(h.texts().iter().any(|label| label == "Blinde Nut"));
    assert_eq!(h.app.current().session.document(), &before);

    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    use crate::wood_navigation::Preset;
    for (label, preset) in [
        ("Kantholz", Preset::Batten),
        ("Bohren", Preset::Drill),
        ("Bohrung", Preset::Screw),
    ] {
        h.click_label(label);
        assert_eq!(h.app.current().sketch.wood_preset(), Some(preset));
        let texts = h.texts();
        assert!(
            !texts.iter().any(|label| label == "Inspektor"),
            "{preset:?}: {texts:?}"
        );
        if preset == Preset::Batten {
            assert!(texts.iter().any(|label| label == "Kantholzhalbzeug"));
            assert!(
                texts
                    .iter()
                    .any(|label| label == "Kantholzhalbzeug anlegen")
            );
        }
        h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    }
    assert_eq!(h.app.current().session.document(), &before);
    let mut preferences = h.app.preferences().clone();
    preferences.language = crate::localization::LanguagePreference::English;
    h.app.apply_preferences(preferences);
    h.click_label("Groove");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Rabbet"));
    assert!(labels.iter().any(|label| label == "Groove"));
    assert_eq!(h.app.current().session.document(), &before);
}

#[test]
fn preferred_language_switches_in_the_settings_window() {
    let (project, _, _) = panel_document();
    let mut h = Harness::new(project.clone());
    h.app
        .set_system_language(crate::localization::Language::German);
    h.app
        .invoke(Command::Extension("settings"), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    assert!(h.texts().iter().any(|label| label == "Bevorzugte Sprache"));
    h.click_label("English");
    assert!(h.texts().iter().any(|label| label == "Preferred language"));
    h.click_label("System default");
    assert!(h.texts().iter().any(|label| label == "Bevorzugte Sprache"));
    assert_eq!(h.app.current().session.document(), &project);
}

#[test]
fn mechanical_place_hardware_opens_the_shared_library_with_hardware_selected() {
    let (before, _, _) = panel_document();
    let mut h = Harness::new(before.clone());
    h.click_label("Mechanical");
    h.click_label("Place hardware");
    assert!(h.app.current().sketch.symbol_library_active());
    assert!(!h.app.current().pending_edits());
    let labels = h.texts();
    assert!(labels.iter().filter(|label| *label == "Hardware").count() >= 2);
    assert!(!labels.iter().any(|label| label == "All categories"));

    let global_library = Command::Extension("library");
    h.app.invoke(global_library, &[], Channel::Ui).unwrap();
    assert!(!h.app.current().sketch.symbol_library_active());
    h.app.invoke(global_library, &[], Channel::Ui).unwrap();
    assert!(h.texts().iter().any(|label| label == "All categories"));
    assert_eq!(h.app.current().session.document(), &before);
}

#[test]
fn wood_screw_placement_applies_and_reopens_a_linked_native_pilot() {
    use multicad_core::project_file::{self, FileLimits, ProjectFile};

    let (before, _, part) = panel_document();
    let visible_inspector_text = |h: &mut Harness| {
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let out = h.render(vec![]);
        let visible = out
            .shapes
            .iter()
            .filter_map(|clip| {
                let egui::Shape::Text(text) = &clip.shape else {
                    return None;
                };
                let bounds = text.visual_bounding_rect();
                (bounds.left() >= viewport.right()
                    && clip.clip_rect.expand(1.).contains_rect(bounds))
                .then(|| text.galley.text().to_owned())
            })
            .collect::<Vec<_>>();
        out.drop_without_applying_deltas();
        visible
    };
    let checked_scene = |h: &Harness| {
        let p = h.app.current();
        p.sketch
            .model_for_tests()
            .display_scene(&p.session, &p.resources)
            .unwrap()
    };
    let check_cut = |scene: &crate::viewport::Scene, depth: f64, seat_depth: f64| {
        let visible = scene.visible_subset(&[part].into()).unwrap();
        for (radius, z, direction, expected) in [
            (0., 40., -1., 18. - depth),
            (1.5, 40., -1., 18. - depth),
            (2.5, 40., -1., 18. - seat_depth),
            (5.5, 40., -1., 18. - seat_depth),
            (6.5, 40., -1., 18.),
            (0., -30., 1., 0.),
        ] {
            let ray =
                crate::viewport::Ray::new([300. + radius, 200., z], [0., 0., direction]).unwrap();
            let hit = visible
                .pick_face(ray)
                .expect("native wood surface under the pilot probe");
            assert_eq!(hit.instance, part);
            assert!(
                (hit.point_mm[2] - expected).abs() < 1e-5,
                "Pilot probe at radius {radius} expected Z {expected}, hit {:?}",
                hit.point_mm
            );
        }
    };

    let mut h = Harness::new(before.clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Wood");
    h.click_label("Panel 1");
    h.click_label("Screw pilot");
    let first_view = visible_inspector_text(&mut h);
    for label in [
        "Place a wood screw and drill its pilot hole in one step.",
        "Receiving wood and screw axis",
        "Panel 1",
        "Pick insertion point",
        "Default pilot hole · Ø4 mm × 14 mm deep",
        "Additional receiving cuts",
        "Screw details",
    ] {
        assert!(
            first_view.iter().any(|text| text == label),
            "{label} in {first_view:?}"
        );
    }
    let starts_collapsed = |texts: &[String]| {
        for details in ["No head seat", "Seat diameter", "Screw dimensions"] {
            assert!(
                !texts.iter().any(|text| text == details),
                "{details} in {texts:?}"
            );
        }
    };
    starts_collapsed(&h.texts());
    h.click_label("Pick insertion point");
    h.frame(vec![]);
    let camera = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [300., 200., 18.],
        scale: 0.7,
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let [x, y, _] = camera.project([300., 200., 18.], rect);
    h.click_at(egui::pos2(x, y));
    let labels = visible_inspector_text(&mut h);
    for label in ["Pilot hole · Panel 1", "Pilot diameter", "Pilot depth"] {
        assert!(
            labels.iter().any(|text| text == label),
            "{label} in {labels:?}"
        );
    }
    starts_collapsed(&h.texts());
    let out = h.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    for (label, value) in [("Pilot diameter", "4"), ("Pilot depth", "14")] {
        let (caption, _) = nodes
            .iter()
            .find(|(_, node)| {
                node.role() == egui::accesskit::Role::Label && node.value() == Some(label)
            })
            .unwrap();
        assert!(
            nodes.iter().any(|(_, node)| {
                node.role() == egui::accesskit::Role::TextInput
                    && node.labelled_by().contains(caption)
                    && node.value() == Some(value)
            }),
            "{label} should default to {value} mm"
        );
    }
    out.drop_without_applying_deltas();
    let can_apply = |app: &Application| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    };
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked wood screw and pilot preview", can_apply);
    assert!(h.texts().iter().any(|label| label == "Screw axis"));
    let standard = checked_scene(&h);
    assert!(
        standard
            .reference_instances()
            .iter()
            .any(|instance| instance.id != part)
    );
    check_cut(&standard, 14., 0.);
    assert_eq!(h.app.current().session.document(), &before);
    h.click_label("Apply");
    let current_scene = |app: &Application| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    };
    h.until("the attached screw and cut", current_scene);
    check_cut(h.app.current().scene.visible().unwrap(), 14., 0.);

    let document = h.app.current().session.document().clone();
    let connection = document
        .entities()
        .find_map(|entity| {
            model::read_screw_connection(&document, entity.id)
                .ok()
                .map(|value| (entity.id, value))
        })
        .unwrap();
    assert_eq!(connection.1.mode, model::ScrewConnectionMode::DirectWood);
    let [screw] = connection.1.hardware.as_slice() else {
        panic!("expected one screw")
    };
    assert!(document.get(screw.instance).is_some());
    let [feature] = connection.1.receivers.as_slice() else {
        panic!("expected one pilot operation")
    };
    let receiver = model::read_connection_receiver(&document, *feature).unwrap();
    assert_eq!(receiver.output.body, part);
    assert_eq!(receiver.axis, connection.1.axis);
    assert_eq!(
        receiver.cut,
        model::ConnectionReceiverCut::Round {
            diameter: model::length(4.)
        }
    );
    assert_eq!(
        receiver.extent,
        model::ConnectionReceiverExtent::Blind {
            depth: model::length(14.),
            floor: model::length(1.)
        }
    );

    let pilot_volume = |document: &Document, depth: f64, seat_depth: f64| {
        let compiled = multicad_model::Compiler::default()
            .compile(document, 0)
            .unwrap();
        let before = compiled
            .solid(receiver.input.producer)
            .unwrap()
            .volume_mm3()
            .unwrap();
        let cut = compiled.solid(*feature).unwrap();
        let after = cut.volume_mm3().unwrap();
        let expected = std::f64::consts::PI * (4. * depth + (36. - 4.) * seat_depth);
        assert!((before - after - expected).abs() < 1e-4);
        assert_pilot_rim(cut, *feature, [300., 200., 18. - seat_depth]);
        assert_eq!(
            compiled.snapshot().screw_connection_checks[0].connection,
            connection.0
        );
    };
    pilot_volume(&document, 14., 0.);
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    h.until("the panel without either linked output", current_scene);
    assert_eq!(h.app.current().session.document(), &before);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    h.until("the restored screw and pilot cut", current_scene);
    h.click_label("Panel 1");
    h.click_label("Edit screw connection");
    h.click_label("Screw details");
    assert!(h.texts().iter().any(|label| label == "Screw dimensions"));
    h.click_label("Screw details");
    h.type_into_field("Pilot depth", "15");
    h.click_label("Additional receiving cuts");
    h.click_label("No head seat");
    h.click_label("Counterbore");
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked pilot depth edit", |app| {
        assert!(
            app.current().sketch.model_for_tests().error().is_none(),
            "{:?}",
            app.current().sketch.model_for_tests().error()
        );
        can_apply(app)
    });
    check_cut(&checked_scene(&h), 15., 1.);
    assert_eq!(h.app.current().session.document(), &document);
    h.click_label("Apply");
    h.until("the deeper pilot with the same feature ID", current_scene);
    check_cut(h.app.current().scene.visible().unwrap(), 15., 1.);

    let project = ProjectFile::new(h.app.current().session.document().clone()).unwrap();
    let limits = FileLimits::default();
    let mut encoded = vec![];
    project_file::write(&project, &mut encoded, limits).unwrap();
    let reopened = project_file::read(
        &mut encoded.as_slice(),
        limits,
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let edited = model::read_screw_connection(&reopened, connection.0).unwrap();
    assert_eq!(edited.receivers, [*feature]);
    assert_eq!(edited.hardware[0].instance, screw.instance);
    let seated_cut = model::read_connection_receiver(&reopened, *feature).unwrap();
    assert_eq!(
        seated_cut.seat,
        Some(model::ConnectionReceiverSeat::Counterbore {
            diameter: model::length(12.),
            depth: model::length(1.)
        })
    );
    pilot_volume(&reopened, 15., 1.);
}

#[test]
fn selected_hex_wood_screw_transfers_one_editable_pilot_to_the_chosen_part() {
    let (document, _, receiver) = panel_document();
    let mut session = Session::new(document).unwrap();
    let mut screw = model::default_wood_screw();
    let model::MechanicalPartParameters::WoodScrew { parameters } = &mut screw else {
        unreachable!()
    };
    parameters.frame.origin = [200., 150., 18.].map(model::length);
    parameters.frame.v = [0., -1., 0.];
    let screw = model::MechanicalPartRequest::new("Placed hex wood screw", screw);
    let prepared = model::prepare_mechanical_part(&session, 0, ui(), &screw).unwrap();
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    h.click_label("Placed hex wood screw");
    h.click_label("Create or edit pilot holes");
    let labels = h.texts();
    let pilot_guide = "Screw axis · pilot hole in Panel 1";
    assert!(!labels.iter().any(|label| label == pilot_guide));
    for text in [
        "The existing screw’s axis positions pilot holes in the selected wood parts.",
        "Screw axis captured",
        "Screw axis details",
    ] {
        assert!(
            labels.iter().any(|label| label == text),
            "{text} in {labels:?}"
        );
    }
    assert!(!labels.iter().any(|label| label == "Circular reference 1"));
    h.click_label("Choose Part occurrence…");
    let digest =
        multicad_core::project_file::ContentHash::of(receiver.to_string().as_bytes()).to_string();
    h.click_label(&format!("Panel 1 · Panel 1 [{}]", &digest[..6]));
    let deadline = Instant::now() + Duration::from_secs(20);
    while !h
        .texts()
        .iter()
        .any(|label| label == "Transfer reference · component-local source view")
    {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for the receiving face picker"
        );
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(1));
    }
    let camera = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [300., 200., 18.],
        scale: 0.7,
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let [x, y, _] = camera.project([200., 150., 18.], rect);
    h.click_at(egui::pos2(x, y));
    h.type_into_field_and_enter("Pilot diameter", "4");
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Pilot depth"),
        "{labels:?}"
    );
    assert!(labels.iter().any(|label| label == "Receiving details"));
    assert!(!labels.iter().any(|label| label == "Cut direction"));
    h.type_into_field_and_enter("Pilot depth", "10");
    let validate = |h: &mut Harness| {
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        h.until("the checked transferred pilot", |app| {
            let p = app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
    };
    validate(&mut h);
    assert_eq!(h.app.current().session.document(), &before);

    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == pilot_guide),
        "{labels:?}"
    );

    let apply = |h: &mut Harness| {
        h.click_label("Apply");
        h.until("the applied transferred pilot", |app| {
            let p = app.current();
            !p.sketch.model_active()
                && p.scene
                    .is_current(p.session.document().id(), p.session.revision())
        });
    };
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let record = document
        .entities()
        .find(|entity| entity.name == "Wood screw pilot holes")
        .unwrap()
        .id;
    let (transfer, _) = model::read_transfer(&document, record).unwrap();
    assert!(matches!(
        transfer.source.selection,
        model::TransferSelection::WoodScrewPilot { .. }
    ));
    assert_eq!(transfer.source.component, screw.body);
    let [target] = transfer.targets.as_slice() else {
        panic!("expected one pilot receiver")
    };
    assert_eq!(target.input.body, receiver);
    assert_eq!(target.parameters.diameter, Some(model::length(4.)));
    assert_eq!(
        target.parameters.depth,
        model::TransferDepth::Blind {
            depth: model::length(10.)
        }
    );
    assert_eq!(document.get(screw.feature), before.get(screw.feature));
    let volume = |document: &Document, depth: f64| {
        let compiled = multicad_model::Compiler::default()
            .compile(document, 0)
            .unwrap();
        let upstream = compiled
            .solid(target.input.producer)
            .unwrap()
            .volume_mm3()
            .unwrap();
        let cut = compiled.solid(target.feature).unwrap();
        assert!(
            (upstream - cut.volume_mm3().unwrap() - std::f64::consts::PI * 4. * depth).abs() < 1e-4
        );
        assert_pilot_rim(cut, target.feature, [200., 150., 18.]);
    };
    volume(&document, 10.);
    h.click_label("Placed hex wood screw");
    h.click_label("Create or edit pilot holes");
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Pilot depth"),
        "{labels:?} {}",
        h.app.current().sketch.status_message()
    );
    h.type_into_field_and_enter("Pilot depth", "12");
    validate(&mut h);
    apply(&mut h);
    let edited = h.app.current().session.document();
    let (updated, _) = model::read_transfer(edited, record).unwrap();
    assert_eq!(updated.targets[0].feature, target.feature);
    assert_eq!(
        edited
            .entities()
            .filter(|entity| entity.name == "Wood screw pilot holes")
            .count(),
        1
    );
    volume(edited, 12.);
}

fn open_wood_machining(document: Document, tool: &str) -> Harness {
    let mut h = Harness::with_size(document, egui::vec2(1360., 1200.));
    h.click_label("Wood");
    h.click_label("Panel 1");
    h.click_label(tool);
    h
}

fn open_round_drill(document: Document) -> Harness {
    let mut h = open_wood_machining(document, "Drill");
    h.click_label("Round hole");
    h
}

fn paste_machining_coordinates(h: &mut Harness, label: &str, value: &str) {
    h.type_into_field(label, "");
    h.frame(vec![egui::Event::Paste(value.into())]);
}

fn confirmed_drill_coordinates(h: &mut Harness) -> Vec<String> {
    let out = h.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let values = nodes
        .iter()
        .filter(|(_, field)| field.role() == egui::accesskit::Role::MultilineTextInput)
        .find(|(_, field)| {
            field.labelled_by().iter().any(|label| {
                nodes.iter().any(|(id, node)| {
                    id == label && node.label().or(node.value()) == Some("Hole centers")
                })
            })
        })
        .and_then(|(_, field)| field.value().map(str::to_owned))
        .expect("the accessible Hole centers list");
    out.drop_without_applying_deltas();
    values.lines().map(str::to_owned).collect()
}

fn native_machining_preview(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    h.until("the native Wood machining preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn apply_native_machining(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    let revision = h.revision();
    h.click_label("Apply");
    applied(h, "one Wood machining Apply", revision + 1);
    h.until("the applied native machining geometry", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    h.app.current().scene.visible().unwrap().clone()
}

fn assert_blind_drill_geometry(
    scene: &crate::viewport::Scene,
    part: EntityId,
    [x, y]: [f64; 2],
    from_top: bool,
    depth: f64,
    diameter: f64,
) {
    let (face, inward) = if from_top { (18., -1.) } else { (0., 1.) };
    let floor = face + inward * depth;
    for (offset, start_z, direction, expected_z) in [
        (0., face - 30. * inward, inward, floor),
        (diameter / 2. - 0.4, face - 30. * inward, inward, floor),
        (diameter / 2. + 0.4, face - 30. * inward, inward, face),
        (0., face + 40. * inward, -inward, 18. - face),
    ] {
        let ray = crate::viewport::Ray::new([x + offset, y, start_z], [0., 0., direction]).unwrap();
        let hit = scene
            .pick_face(ray)
            .expect("native panel face at drill probe");
        assert_eq!(hit.instance, part);
        assert!(
            (hit.point_mm[2] - expected_z).abs() < 1e-5,
            "Drill at ({x}, {y}), radius probe {offset}: expected Z {expected_z}, hit {:?}",
            hit.point_mm
        );
    }
}

#[test]
fn wood_drill_confirms_single_and_pasted_coordinate_sets_without_duplicate_centers() {
    let (document, _, part) = panel_document_with_size([1000., 1000.]);
    let mut h = open_round_drill(document.clone());
    paste_machining_coordinates(&mut h, "Drill coordinates", "800;800");
    for corner in ["Lower right", "Upper right", "Upper left", "Lower left"] {
        h.key(egui::Key::Tab);
        assert!(h.ctx.text_edit_focused());
        assert!(h.texts().iter().any(|label| label == corner));
    }
    h.key(egui::Key::Enter);
    assert_eq!(confirmed_drill_coordinates(&mut h), ["800, 800"]);
    assert_eq!(h.app.current().session.document(), &document);

    paste_machining_coordinates(&mut h, "Drill coordinates", "800;800, 850;850");
    h.key(egui::Key::Enter);
    assert_eq!(
        confirmed_drill_coordinates(&mut h),
        ["800, 800", "850, 850"]
    );
    paste_machining_coordinates(&mut h, "Drill coordinates", "800;800\n850;850");
    h.click_label("Add centers");
    assert_eq!(
        confirmed_drill_coordinates(&mut h),
        ["800, 800", "850, 850"]
    );
    assert_eq!(h.app.current().session.document(), &document);

    let preview = native_machining_preview(&mut h);
    let applied = apply_native_machining(&mut h);
    for scene in [&preview, &applied] {
        for at in [[800., 800.], [850., 850.]] {
            assert_blind_drill_geometry(scene, part, at, true, 8., 5.);
        }
    }
    assert_eq!(
        model::machinings_of(h.app.current().session.document(), part).len(),
        1
    );
}

#[test]
fn wood_drill_paste_applies_each_holes_own_depth_and_diameter_in_one_edit() {
    let (document, _, part) = panel_document();
    let mut h = open_round_drill(document.clone());
    paste_machining_coordinates(
        &mut h,
        "Drill coordinates",
        "100;100;Z10;D6, 150;150;Z12;D8",
    );
    h.key(egui::Key::Enter);
    assert_eq!(
        confirmed_drill_coordinates(&mut h),
        ["100;100;Z10;D6", "150;150;Z12;D8"]
    );
    assert_eq!(h.app.current().session.document(), &document);

    let preview = native_machining_preview(&mut h);
    let applied = apply_native_machining(&mut h);
    let expected = [([100., 100.], 10., 6.), ([150., 150.], 12., 8.)];
    for scene in [&preview, &applied] {
        for (center, depth, diameter) in expected {
            assert_blind_drill_geometry(scene, part, center, true, depth, diameter);
        }
    }
    let document = h.app.current().session.document();
    let compiled = multicad_model::Compiler::default()
        .compile(document, h.revision())
        .unwrap();
    let records = compiled.machining(document).unwrap();
    let [drill] = records.as_slice() else {
        panic!("one native drilling operation for the pasted set");
    };
    assert_eq!(drill.part, part);
    assert_eq!(drill.face, model::MachiningFace::Top);
    assert_eq!(drill.holes.len(), 2);
    for (hole, (at, depth, diameter)) in drill.holes.iter().zip(expected) {
        assert_eq!(hole.at, at);
        assert_eq!(hole.center, [at[0], at[1], 18.]);
        assert_eq!((hole.depth_mm, hole.diameter_mm), (depth, diameter));
    }
}

#[test]
fn wood_drill_tab_cycles_reference_corners_and_alt_tab_keeps_the_panel_for_bottom_snap() {
    use egui::accesskit::{Role, Toggled};

    let selected_face = |h: &mut Harness, face| {
        let out = h.render(vec![]);
        let selected = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| {
                node.role() == Role::RadioButton
                    && node.label() == Some(face)
                    && node.toggled() == Some(Toggled::True)
            });
        out.drop_without_applying_deltas();
        assert!(selected, "{face} must be the current drilling face");
    };
    let screen = |h: &mut Harness, camera: crate::camera::Camera, world| {
        h.app.current_mut().sketch.camera = camera;
        h.frame(vec![]);
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let [x, y, _] = camera.project(world, rect);
        egui::pos2(x, y)
    };
    let (document, _, part) = panel_document();
    let mut h = open_round_drill(document.clone());
    let top = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 0.7,
        target: [300., 200., 9.],
        ..Default::default()
    };
    let at = screen(&mut h, top, [300., 200., 18.]);
    h.frame(vec![egui::Event::PointerMoved(at)]);
    selected_face(&mut h, "Top face");
    assert!(h.texts().iter().any(|label| label == "Lower left"));
    for corner in [
        "Lower right",
        "Upper right",
        "Upper left",
        "Lower left",
        "Lower right",
    ] {
        h.key(egui::Key::Tab);
        assert!(
            h.texts().iter().any(|label| label == corner),
            "Tab should select {corner}"
        );
    }
    paste_machining_coordinates(&mut h, "Drill coordinates", "60;90");
    h.click_label("Add centers");
    assert_eq!(confirmed_drill_coordinates(&mut h), ["540, 90"]);

    h.frame(vec![egui::Event::PointerMoved(at)]);
    h.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)]);
    for pressed in [true, false] {
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
    }
    h.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    selected_face(&mut h, "Bottom face");
    assert_eq!(confirmed_drill_coordinates(&mut h), ["540, 90"]);

    let bottom = crate::camera::Camera {
        pitch: -top.pitch,
        ..top
    };
    let near_center = screen(&mut h, bottom, [298., 203., 0.]);
    h.click_at(near_center);
    assert_eq!(confirmed_drill_coordinates(&mut h), ["540, 90", "300, 200"]);
    assert_eq!(h.app.current().session.document(), &document);

    let preview = native_machining_preview(&mut h);
    let applied = apply_native_machining(&mut h);
    for scene in [&preview, &applied] {
        for at in [[540., 90.], [300., 200.]] {
            assert_blind_drill_geometry(scene, part, at, false, 8., 5.);
        }
    }
    let document = h.app.current().session.document();
    let operations = model::machinings_of(document, part);
    let [source] = operations.as_slice() else {
        panic!("one drilling operation on the original panel");
    };
    assert_eq!(
        model::read_machining(document, *source).unwrap().face,
        model::MachiningFace::Bottom
    );
}

struct GrooveExpectation {
    start: [f64; 2],
    end: [f64; 2],
    depth: f64,
    width: f64,
    face: model::MachiningFace,
}

impl GrooveExpectation {
    fn length(&self) -> f64 {
        (self.end[0] - self.start[0]).portable_hypot(self.end[1] - self.start[1])
    }

    fn point(&self, along: f64, across: f64) -> [f64; 2] {
        let length = self.length();
        let u = (self.end[0] - self.start[0]) / length;
        let v = (self.end[1] - self.start[1]) / length;
        [
            self.start[0] + along * u - across * v,
            self.start[1] + along * v + across * u,
        ]
    }

    fn check_scene(&self, scene: &crate::viewport::Scene, part: EntityId) {
        let (surface, inward) = if self.face == model::MachiningFace::Top {
            (18., -1.)
        } else {
            (0., 1.)
        };
        let length = self.length();
        let half_width = self.width / 2.;
        let floor = surface + inward * self.depth;
        let height = |[x, y]: [f64; 2], direction: f64| {
            let ray =
                crate::viewport::Ray::new([x, y, surface - direction * 40.], [0., 0., direction])
                    .unwrap();
            let hit = scene
                .pick_face(ray)
                .expect("native groove probe must hit the panel");
            assert_eq!(hit.instance, part);
            hit.point_mm[2]
        };
        for (along, across, expected) in [
            (-0.5, 0., surface),
            (0.5, 0., floor),
            (length - 0.5, 0., floor),
            (length + 0.5, 0., surface),
            (length * 0.5, -half_width - 0.5, surface),
            (length * 0.5, -half_width + 0.5, floor),
            (length * 0.5, half_width - 0.5, floor),
            (length * 0.5, half_width + 0.5, surface),
        ] {
            let point = self.point(along, across);
            let actual = height(point, inward);
            assert!(
                (actual - expected).abs() < 1e-5,
                "Groove probe at {point:?} expected Z {expected}, hit {actual}"
            );
        }
        assert!(
            (height(self.point(length * 0.5, 0.), -inward) - (18. - surface)).abs() < 1e-5,
            "The opposite face must remain intact"
        );
    }

    fn check_applied_record(&self, h: &Harness, part: EntityId) {
        let document = h.app.current().session.document();
        let compiled = multicad_model::Compiler::default()
            .compile(document, h.revision())
            .unwrap();
        let records = compiled.machining(document).unwrap();
        let [record] = records.as_slice() else {
            panic!("Expected one applied machining operation");
        };
        assert_eq!(record.part, part);
        assert_eq!(record.face, self.face);
        let [recess] = record.recesses.as_slice() else {
            panic!("Expected one native groove recess");
        };
        let length = self.length();
        assert!((recess.depth_mm - self.depth).abs() < 1e-6);
        assert!((record.removed_mm3 - length * self.width * self.depth).abs() < 1e-4);
        assert_eq!(recess.outline.len(), 4);
        for along in [0., length] {
            for across in [-self.width / 2., self.width / 2.] {
                let expected = self.point(along, across);
                assert!(
                    recess.outline.iter().any(|point| {
                        (point[0] - expected[0]).portable_hypot(point[1] - expected[1]) < 1e-4
                    }),
                    "Missing exact groove corner {expected:?} in {:?}",
                    recess.outline
                );
            }
        }
    }
}

#[test]
fn wood_groove_edge_offset_accepts_equivalent_start_end_and_length_pairs() {
    let (document, _, part) = panel_document();
    let expected = GrooveExpectation {
        start: [80., 355.],
        end: [320., 355.],
        depth: 4.,
        width: 10.,
        face: model::MachiningFace::Top,
    };
    for (index, input) in [
        "O40;S80;E320;Z4;W10",
        "O40;S80;L240;Z4;W10",
        "O40;L240;E320;Z4;W10",
    ]
    .into_iter()
    .enumerate()
    {
        let mut h = open_wood_machining(document.clone(), "Groove");
        h.click_label("Edge offset");
        let camera = crate::camera::Camera {
            yaw: crate::camera::Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 0.7,
            target: [300., 200., 9.],
            ..Default::default()
        };
        h.app.current_mut().sketch.camera = camera;
        h.frame(vec![]);
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let [x, y, _] = camera.project([300., 400., 18.], rect);
        let edge = egui::pos2(x, y);
        h.frame(vec![egui::Event::PointerMoved(edge)]);
        h.click_at(edge);
        let out = h.render(vec![]);
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::ComboBox
                    && node.value() == Some("Width end")),
            "The native click must choose the far Width end edge"
        );
        out.drop_without_applying_deltas();
        paste_machining_coordinates(&mut h, "Groove coordinates", input);
        h.key(egui::Key::Enter);
        assert_eq!(h.app.current().session.document(), &document, "{input}");
        let preview = native_machining_preview(&mut h);
        expected.check_scene(&preview, part);
        let labels = h.texts();
        for label in ["Start", "End", "240.0 × 10.0 mm · Depth 4.0 mm"] {
            assert!(
                labels.iter().any(|text| text == label),
                "missing {label} for {input}"
            );
        }
        if index == 2 {
            let applied = apply_native_machining(&mut h);
            expected.check_scene(&applied, part);
            expected.check_applied_record(&h, part);
        }
    }
}

#[test]
fn wood_groove_points_preview_and_apply_exact_centerline_extent() {
    let (document, _, part) = panel_document();
    for (input, end) in [
        ("100;100;L150;Z4;W10", [250., 100.]),
        ("100;100, 250;140;Z4;W10", [250., 140.]),
    ] {
        let mut h = open_wood_machining(document.clone(), "Groove");
        h.click_label("Points");
        paste_machining_coordinates(&mut h, "Groove coordinates", input);
        h.click_label("Add groove");
        assert_eq!(h.app.current().session.document(), &document, "{input}");
        let expected = GrooveExpectation {
            start: [100., 100.],
            end,
            depth: 4.,
            width: 10.,
            face: model::MachiningFace::Top,
        };
        expected.check_scene(&native_machining_preview(&mut h), part);
        expected.check_scene(&apply_native_machining(&mut h), part);
        expected.check_applied_record(&h, part);
    }
}

#[test]
fn wood_groove_points_use_tab_alt_tab_and_native_center_snap() {
    use egui::accesskit::{Role, Toggled};

    let (document, _, part) = panel_document();
    let mut h = open_wood_machining(document.clone(), "Groove");
    h.click_label("Points");
    let top = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 0.7,
        target: [300., 200., 9.],
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = top;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    h.frame(vec![egui::Event::PointerMoved(rect.center())]);
    assert!(h.texts().iter().any(|label| label == "Lower left"));
    h.key(egui::Key::Tab);
    assert!(h.texts().iter().any(|label| label == "Lower right"));
    h.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::ALT)]);
    for pressed in [true, false] {
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
    }
    h.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    let out = h.render(vec![]);
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.role() == Role::RadioButton
                && node.label() == Some("Bottom face")
                && node.toggled() == Some(Toggled::True))
    );
    out.drop_without_applying_deltas();

    let bottom = crate::camera::Camera {
        pitch: -top.pitch,
        ..top
    };
    h.app.current_mut().sketch.camera = bottom;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    for world in [[307., 207., 0.], [470., 230., 0.]] {
        let [x, y, _] = bottom.project(world, rect);
        h.click_at(egui::pos2(x, y));
    }
    assert_eq!(h.app.current().session.document(), &document);

    let expected = GrooveExpectation {
        start: [300., 200.],
        end: [470., 230.],
        depth: 8.,
        width: 6.,
        face: model::MachiningFace::Bottom,
    };
    expected.check_scene(&native_machining_preview(&mut h), part);
    expected.check_scene(&apply_native_machining(&mut h), part);
    expected.check_applied_record(&h, part);
}

struct PocketExpectation {
    center: [f64; 2],
    size: [f64; 2],
    angle: f64,
    depth: f64,
    radius: f64,
}

impl PocketExpectation {
    fn point(&self, [u, v]: [f64; 2]) -> [f64; 2] {
        let (sin, cos) = self.angle.to_radians().portable_sin_cos();
        [
            self.center[0] + u * cos - v * sin,
            self.center[1] + u * sin + v * cos,
        ]
    }

    fn check_scene(&self, scene: &crate::viewport::Scene, part: EntityId) {
        use multicad_core::references::AnalyticGeometry;

        let [u, v] = self.size.map(|size| size / 2.);
        let top = 18.;
        let floor = top - self.depth;
        let check_height = |local: [f64; 2], expected: f64| {
            let [x, y] = self.point(local);
            let ray = crate::viewport::Ray::new([x, y, 50.], [0., 0., -1.]).unwrap();
            let hit = scene
                .pick_face(ray)
                .expect("native panel face at the Pocket probe");
            assert_eq!(hit.instance, part);
            assert!(
                (hit.point_mm[2] - expected).abs() < 1e-5,
                "Pocket at [{x}, {y}] expected Z {expected}, hit {:?}",
                hit.point_mm
            );
        };
        check_height([0., 0.], floor);
        for side in [-1., 1.] {
            check_height([side * (u - 0.5), 0.], floor);
            check_height([side * (u + 0.5), 0.], top);
            check_height([0., side * (v - 0.5)], floor);
            check_height([0., side * (v + 0.5)], top);
        }
        let topology = scene.topology_snapshot(part).unwrap();
        let arcs = topology
            .elements
            .iter()
            .filter_map(|element| match element.geometry {
                Some(AnalyticGeometry::CircularArc {
                    frame, radius_mm, ..
                }) => Some((frame.origin_mm, radius_mm)),
                _ => None,
            });
        if self.radius == 0. {
            check_height([-u + 1., -v + 1.], floor);
            assert_eq!(
                arcs.count(),
                0,
                "Pocket without R must retain sharp corners"
            );
        } else {
            check_height([-u + 1., -v + 1.], top);
            check_height([-u + self.radius, -v + self.radius], floor);
            let arcs = arcs.collect::<Vec<_>>();
            for u_side in [-1., 1.] {
                for v_side in [-1., 1.] {
                    let [x, y] =
                        self.point([u_side * (u - self.radius), v_side * (v - self.radius)]);
                    assert!(
                        arcs.iter().any(|([cx, cy, _], radius)| {
                            (cx - x).portable_hypot(cy - y) < 1e-5
                                && (radius - self.radius).abs() < 1e-5
                        }),
                        "Missing exact radius {} at [{x}, {y}] in {arcs:?}",
                        self.radius
                    );
                }
            }
        }
    }

    fn check_applied_record(&self, h: &Harness, part: EntityId) {
        let document = h.app.current().session.document();
        let compiled = multicad_model::Compiler::default()
            .compile(document, h.revision())
            .unwrap();
        let records = compiled.machining(document).unwrap();
        let [record] = records.as_slice() else {
            panic!("Expected one applied Pocket");
        };
        let [recess] = record.recesses.as_slice() else {
            panic!("Expected one native Pocket recess");
        };
        assert_eq!(record.part, part);
        assert_eq!(record.face, model::MachiningFace::Top);
        assert!((recess.depth_mm - self.depth).abs() < 1e-6);
        assert!(
            recess
                .size_mm
                .into_iter()
                .zip(self.size)
                .all(|(actual, expected)| (actual - expected).abs() < 1e-6)
        );
        if self.radius > 0. || self.angle != 0. {
            let profile = recess.positioned_pocket.as_ref().unwrap();
            assert_eq!(profile.center, self.center);
            assert!((profile.direction_deg - self.angle).abs() < 1e-6);
            assert!((profile.radius_mm - self.radius).abs() < 1e-6);
        }
        let [length, width] = self.size;
        let area = length * width - (4. - std::f64::consts::PI) * self.radius.powi(2);
        assert!((record.removed_mm3 - area * self.depth).abs() < 1e-4);
        if self.radius == 0. {
            assert_eq!(recess.outline.len(), 4);
            for u in [-length / 2., length / 2.] {
                for v in [-width / 2., width / 2.] {
                    let expected = self.point([u, v]);
                    assert!(
                        recess.outline.iter().any(|point| {
                            (point[0] - expected[0]).portable_hypot(point[1] - expected[1]) < 1e-5
                        }),
                        "Missing exact Pocket corner {expected:?} in {:?}",
                        recess.outline
                    );
                }
            }
        }
    }
}

#[test]
fn wood_pocket_coordinates_preview_and_apply_center_corners_angle_and_three_points() {
    let (document, _, part) = panel_document();
    let (sin, cos) = std::f64::consts::FRAC_PI_6.portable_sin_cos();
    for (input, expected) in [
        (
            "200;150;Z4;R6",
            PocketExpectation {
                center: [200., 150.],
                size: [40., 30.],
                angle: 0.,
                depth: 4.,
                radius: 6.,
            },
        ),
        (
            "100;100, 170;150;Z6",
            PocketExpectation {
                center: [135., 125.],
                size: [70., 50.],
                angle: 0.,
                depth: 6.,
                radius: 0.,
            },
        ),
        (
            "100;100, 180;180;A30;Z5",
            PocketExpectation {
                center: [140., 140.],
                size: [80. * (cos + sin), 80. * (cos - sin)],
                angle: 30.,
                depth: 5.,
                radius: 0.,
            },
        ),
        (
            "100;100, 160;100, 160;150;Z7",
            PocketExpectation {
                center: [130., 125.],
                size: [60., 50.],
                angle: 0.,
                depth: 7.,
                radius: 0.,
            },
        ),
    ] {
        let mut h = open_wood_machining(document.clone(), "Pocket");
        paste_machining_coordinates(&mut h, "Pocket coordinates", input);
        h.click_label("Set pocket");
        assert_eq!(h.app.current().session.document(), &document, "{input}");
        expected.check_scene(&native_machining_preview(&mut h), part);
        expected.check_scene(&apply_native_machining(&mut h), part);
        expected.check_applied_record(&h, part);
    }
}

#[test]
fn wood_pocket_snaps_to_native_object_center_and_retains_its_set_shape() {
    let (document, _, part) = panel_document();
    let mut h = open_wood_machining(document.clone(), "Pocket");
    paste_machining_coordinates(&mut h, "Pocket coordinates", "200;150;Z4;R6");
    h.click_label("Set pocket");
    let camera = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 0.7,
        target: [300., 200., 9.],
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let [x, y, _] = camera.project([307., 207., 18.], viewport);
    let near_center = egui::pos2(x, y);
    h.frame(vec![egui::Event::PointerMoved(near_center)]);
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label.contains("(300.0, 200.0)") && label.contains("Object center")),
        "Expected the native center snap hint among {labels:?}"
    );
    h.click_at(near_center);
    assert_eq!(h.app.current().session.document(), &document);
    let expected = PocketExpectation {
        center: [300., 200.],
        size: [40., 30.],
        angle: 0.,
        depth: 4.,
        radius: 6.,
    };
    expected.check_scene(&native_machining_preview(&mut h), part);
    expected.check_scene(&apply_native_machining(&mut h), part);
    expected.check_applied_record(&h, part);
}

#[test]
fn wood_face_tools_cut_the_picked_positions_in_the_native_preview_and_model() {
    for (tool, option, rotated) in [
        ("Drill", "Round hole", false),
        ("Drill", "Elongated hole", true),
        ("Drill", "System 32", false),
        ("Groove", "Stopped groove", false),
        ("Groove", "Stopped groove", true),
        ("Groove", "Rabbet", false),
        ("Pocket", "", false),
    ] {
        let (document, producer, part) = panel_document();
        let mut session = Session::new(document).unwrap();
        if rotated {
            let request = model::TransformRequest::new(
                model::BodyInput {
                    body: part,
                    producer,
                },
                model::NumericTransform {
                    translation: [900., 650., 12.].map(model::length),
                    angle: model::angle(90.),
                    ..Default::default()
                },
            );
            let ready = model::prepare_transform(&session, 0, ui(), &request).unwrap();
            session.commit(ready.prepared).unwrap();
        }
        let panel =
            model::machining_panel_box(session.document(), session.parameters(), part).unwrap();
        let face = model::panel_face_frame(&panel, model::MachiningFace::Top);
        let mut h = Harness::new(session.document().clone());
        h.click_label("Wood");
        h.click_label(tool);
        let camera = crate::camera::Camera {
            yaw: crate::camera::Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: face.point([300., 200.]).map(|v| v as f32),
            scale: 0.7,
            ..Default::default()
        };
        h.app.current_mut().sketch.camera = camera;
        h.frame(vec![]);
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let click_face = |h: &mut Harness, point| {
            let [x, y, _] = camera.project(face.point(point).map(|v| v as f32), rect);
            h.click_at(egui::pos2(x, y));
        };
        if !option.is_empty() {
            h.click_label(option);
        }
        click_face(&mut h, [300., 200.]);
        let probes: Vec<([f64; 2], f64)> = match option {
            "Stopped groove" => {
                h.click_label("Pick start on face");
                click_face(&mut h, [120., 200.]);
                let mut probes = vec![([119., 200.], 0.), ([121., 200.], 8.), ([200., 204.], 0.)];
                if rotated {
                    h.click_label("Stop before end edge");
                    h.click_label("Pick end on face");
                    click_face(&mut h, [475., 200.]);
                    probes.extend([([474., 200.], 8.), ([476., 200.], 0.)]);
                } else {
                    probes.push(([599., 200.], 8.));
                }
                probes
            }
            "Elongated hole" => {
                h.type_into_field("Direction", "90");
                vec![
                    ([300., 213.], 5.),
                    ([300., 215.], 0.),
                    ([303., 200.], 5.),
                    ([305., 200.], 0.),
                ]
            }
            "System 32" => vec![([300., 100.], 10.), ([300., 116.], 0.), ([300., 132.], 10.)],
            "Round hole" => vec![([300., 200.], 8.), ([100., 50.], 0.), ([303., 200.], 0.)],
            "Rabbet" => {
                let p = h.app.current();
                assert!(!p.sketch.model_can_apply(&p.session, &p.resources));
                assert!(
                    h.texts()
                        .iter()
                        .any(|label| label == "Pick the rabbet edge on the selected face")
                );
                click_face(&mut h, [300., 0.]);
                vec![([300., 2.], 8.), ([300., 7.], 0.)]
            }
            _ => vec![([300., 210.], 8.), ([321., 200.], 0.)],
        };
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        h.until("the checked machining preview", |app| {
            let p = app.current();
            assert!(
                p.sketch.model_for_tests().error().is_none(),
                "{tool}/{option}: {:?}",
                p.sketch.model_for_tests().error()
            );
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        let p = h.app.current();
        let preview = p
            .sketch
            .model_for_tests()
            .display_scene(&p.session, &p.resources)
            .unwrap();
        let check = |scene: &crate::viewport::Scene| {
            for &(at, depth) in &probes {
                let point = face.point(at);
                let ray =
                    crate::viewport::Ray::new([point[0], point[1], point[2] + 30.], [0., 0., -1.])
                        .unwrap();
                let hit = scene
                    .pick_face(ray)
                    .expect("native workpiece face under the probe");
                assert_eq!(hit.instance, part);
                assert!(
                    (hit.point_mm[2] - point[2] + depth).abs() < 1e-5,
                    "{tool}/{option} at {at:?} expected depth {depth}, got {:?}",
                    hit.point_mm
                );
            }
        };
        check(&preview);
        h.click_label("Apply");
        h.until("the applied native machining", |app| {
            let p = app.current();
            !p.sketch.model_active()
                && p.scene
                    .is_current(p.session.document().id(), p.session.revision())
        });
        check(h.app.current().scene.visible().unwrap());
    }
}

#[test]
fn stock_panel_groove_publishes_the_native_recess_before_and_after_a_move() {
    use crate::viewport::{Ray, Scene};
    use multicad_core::{
        project_file::{self, FileLimits, ProjectFile},
        references::AnalyticGeometry,
    };

    for moved in [false, true] {
        let (document, producer, part) = panel_document();
        let mut session = Session::new(document).unwrap();
        let origin = if moved { [900., 650., 12.] } else { [0.; 3] };
        let (u, v) = if moved {
            ([0., 1., 0.], [-1., 0., 0.])
        } else {
            ([1., 0., 0.], [0., 1., 0.])
        };
        let input = if moved {
            let request = model::TransformRequest::new(
                model::BodyInput {
                    body: part,
                    producer,
                },
                model::NumericTransform {
                    translation: origin.map(model::length),
                    angle: model::angle(90.),
                    ..Default::default()
                },
            );
            let prepared = model::prepare_transform(&session, 0, ui(), &request).unwrap();
            session.commit(prepared.prepared).unwrap();
            request.feature
        } else {
            producer
        };
        let expect_view = |scene: &Scene, origin: [f64; 3]| {
            for along in [0., 0.25] {
                let direction = [along * u[0], along * u[1], -1.];
                for (offset, elevation) in [
                    (19.5, 18.),
                    (20.5, 10.),
                    (23., 10.),
                    (25.5, 10.),
                    (26.5, 18.),
                ] {
                    let start: [f64; 3] = std::array::from_fn(|i| {
                        origin[i] + u[i] * (300. - along * (70. - elevation)) + v[i] * offset
                    });
                    let ray = Ray::new([start[0], start[1], origin[2] + 70.], direction).unwrap();
                    let hit = scene
                        .pick_face(ray)
                        .expect("the panel surface along the view ray");
                    assert_eq!(hit.instance, part);
                    assert!(
                        (hit.point_mm[2] - origin[2] - elevation).abs() < 1e-5,
                        "offset {offset}, hit {:?}",
                        hit.point_mm
                    );
                }
            }
        };

        let mut h = Harness::new(session.document().clone());
        h.click_label("Wood");
        h.click_label("Panel 1");
        h.click_label("Groove");
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        h.until("the checked top-face groove preview", |app| {
            let p = app.current();
            assert!(
                p.sketch.model_for_tests().error().is_none(),
                "{:?}",
                p.sketch.model_for_tests().error()
            );
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        let p = h.app.current();
        let preview = p
            .sketch
            .model_for_tests()
            .display_scene(&p.session, &p.resources)
            .unwrap();
        expect_view(&preview, origin);

        h.click_label("Apply");
        h.until("the committed groove scene", |app| {
            let p = app.current();
            !p.sketch.model_active()
                && p.scene
                    .is_current(p.session.document().id(), p.session.revision())
        });
        expect_view(h.app.current().scene.visible().unwrap(), origin);
        let committed = h.app.current().session.document().clone();
        let feature = model::machining_cuts(&committed).next().unwrap().id;
        let cut = model::read_machining_cut(&committed, feature).unwrap();
        assert_eq!(cut.input.producer, input);
        let solid = multicad_model::Compiler::default()
            .compile(&committed, 0)
            .unwrap();
        let stock_volume = solid.solid(input).unwrap().volume_mm3().unwrap();
        let cut_solid = solid.solid(feature).unwrap();
        assert!((stock_volume - cut_solid.volume_mm3().unwrap() - 600. * 6. * 8.).abs() < 1e-4);
        let topology = cut_solid.topology_snapshot(feature, 0).unwrap();
        let local = |point: [f64; 3], axis: [f64; 3]| {
            point
                .into_iter()
                .zip(origin)
                .zip(axis)
                .map(|((q, o), a)| (q - o) * a)
                .sum::<f64>()
        };
        let at_plane = |axis: [f64; 3], coordinate: f64| {
            topology.elements.iter().any(|element| {
            matches!(element.geometry, Some(AnalyticGeometry::Plane { frame })
                if (frame.normal().into_iter().zip(axis).map(|(a, b)| a * b).sum::<f64>().abs() - 1.).abs() < 1e-8
                && (local(frame.origin_mm, axis) - coordinate).abs() < 1e-8)
        })
        };
        assert!(
            at_plane(v, 20.) && at_plane(v, 26.),
            "the native groove is 6 mm wide at a 20 mm offset"
        );
        assert!(
            at_plane([0., 0., 1.], 10.),
            "the native groove floor is 8 mm below the top"
        );

        let mut reopened_origin = origin;
        let mut saved = Session::new(committed).unwrap();
        if moved {
            let delta = [50., 70., 30.];
            let request = model::TransformRequest::new(
                model::BodyInput {
                    body: part,
                    producer: feature,
                },
                model::NumericTransform {
                    translation: delta.map(model::length),
                    ..Default::default()
                },
            );
            let prepared = model::prepare_transform(&saved, 0, ui(), &request).unwrap();
            saved.commit(prepared.prepared).unwrap();
            reopened_origin = std::array::from_fn(|i| origin[i] + delta[i]);
        }
        let mut bytes = vec![];
        let project = ProjectFile::new(saved.document().clone()).unwrap();
        project_file::write(&project, &mut bytes, FileLimits::default()).unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            FileLimits::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        let reopened = Harness::new(reopened);
        expect_view(
            reopened.app.current().scene.visible().unwrap(),
            reopened_origin,
        );
    }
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

fn open(h: &mut Harness, part: EntityId, action: &str) {
    h.until("the current model", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let name = h
        .app
        .current()
        .session
        .document()
        .get(part)
        .unwrap()
        .name
        .clone();
    h.click_label(&name);
    h.click_label(action);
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
    let (document, _, part) = panel_document();
    let mut h = Harness::new(document);
    open(&mut h, part, "Resize, move or rotate panel");
    let texts = h.texts();
    for shown in [
        "Length",
        "Width",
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
    open(&mut h, part, "Resize, move or rotate panel");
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
    open(&mut h, part, "Move or rotate panel");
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
    open(&mut h, part, "Move or rotate panel");
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "−Z · face down"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "150"), "{texts:?}");
}

#[test]
fn selected_panel_keeps_its_placement_action_and_later_join_action() {
    let (document, source, part) = panel_document();
    let mut session = Session::new(document).unwrap();
    let block = model::PrimitiveRequest::new(
        "Join block stock",
        model::PrimitiveParameters::Box {
            size: [40., 40., 11.].map(model::length),
            frame: model::PrimitiveFrame {
                origin: [100., 100., 17.].map(model::length),
                ..Default::default()
            },
        },
    );
    let prepared = model::prepare_primitive(&session, 0, ui(), &block).unwrap();
    session.commit(prepared.prepared).unwrap();
    let mut join = model::BooleanRequest::new(
        model::Operation::Join,
        model::BodyInput {
            body: part,
            producer: source,
        },
        vec![model::BodyInput {
            body: block.body,
            producer: block.feature,
        }],
    );
    join.name = "Join block".into();
    let prepared = model::prepare_boolean(&session, 1, ui(), &join).unwrap();
    session.commit(prepared.prepared).unwrap();
    let baseline = session.document().clone();
    let mut h = Harness::new(baseline.clone());
    h.app
        .set_system_language(crate::localization::Language::German);
    h.click_label("Panel 1");
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Platte verschieben oder drehen")
    );
    assert!(labels.iter().any(|label| label == "Join block bearbeiten"));
    h.click_label("Platte verschieben oder drehen");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Flächenausrichtung"));
    assert!(labels.iter().any(|label| label == "Drehung in der Ebene"));
    assert!(
        !labels
            .iter()
            .any(|label| label == "Länge" || label == "Breite")
    );
    h.type_into_field_and_enter("Position X", "20");
    applied(&mut h, "a panel placement following Join", 1);
    assert_eq!(placement(&h, part).origin_mm, [20., 0., 0.]);
    let project = h.app.current();
    let compiled = multicad_model::Compiler::default()
        .compile(project.session.document(), 1)
        .unwrap();
    let snapshot = compiled.snapshot();
    let shape = &snapshot.shapes[&snapshot.bodies[&part]];
    assert_eq!(snapshot.bodies[&part], join.feature);
    assert_eq!(shape.solid_count, 1);
    assert!((shape.volume_mm3 - 4_336_000.).abs() < 1e-6);
    assert_eq!(shape.bounds.min, [20., 0., 0.]);
    assert_eq!(shape.bounds.max, [620., 400., 28.]);
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.revision(), 2);
    assert_eq!(h.app.current().session.document(), &baseline);
}

#[test]
fn wood_panel_from_selected_outline_keeps_face_cut_and_join_through_reopen() {
    use crate::{camera::Camera, viewport::Ray};
    use multicad_core::{
        constraint_sketch::source::Source,
        project_file::{self, FileLimits, ProjectFile},
        sketch::Datum,
    };

    let (session, stock) = panel_stock_session();
    let outline = "Notched wood outline";
    let (sketch, edits) = Source::create(Datum::Xy, outline).unwrap();
    let document = session.document().edited(&edits).unwrap();
    let mut source = Source::read(&document, sketch).unwrap().0;
    let points = [
        [0., 0.],
        [180., 0.],
        [180., 40.],
        [70., 40.],
        [70., 120.],
        [0., 120.],
    ]
    .map(|point| source.add_point(point));
    for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
        source.add_line(a, b);
    }
    let document = document
        .edited(&source.replace(&document, sketch).unwrap())
        .unwrap();
    let mut h = Harness::with_size(document.clone(), egui::vec2(1360., 1000.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Wood");
    h.click_label(outline);
    h.until("the selected outline", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    h.click_label("Panel");
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Linked sketch") && label.ends_with(outline)),
        "{labels:?}"
    );
    assert!(
        !labels
            .iter()
            .any(|label| label == "Length" || label == "Width")
    );
    let preview = checked_panel_gizmo_scene(&mut h);
    assert_eq!(h.app.current().session.document(), &document);
    let [panel] = preview.instances() else {
        panic!("one checked wood panel in the native preview");
    };
    let part = panel.id;
    assert_panel_gizmo_bounds(&preview, part, [[0., 0., 0.], [180., 120., 18.]]);
    let revision = h.revision();
    h.click_label("Apply");
    applied(&mut h, "the linked wood panel", revision + 1);
    let document = h.app.current().session.document();
    let feature = model::panel_feature(document, part).unwrap();
    let panel = model::read_panel(document, feature).unwrap();
    let model::PanelSource::Profile {
        stock: actual_stock,
        profile,
    } = &panel.source
    else {
        panic!("the Wood Panel entry must retain the selected outline");
    };
    assert_eq!(
        (*actual_stock, profile.sketch, panel.output.body),
        (stock, sketch, part)
    );

    let hit = |scene: &crate::viewport::Scene, [x, y]: [f64; 2]| {
        scene
            .pick_face(Ray::new([x, y, 80.], [0., 0., -1.]).unwrap())
            .filter(|hit| hit.instance == part)
            .map(|hit| hit.point_mm[2])
    };
    let initial = applied_panel_gizmo_scene(&mut h);
    let opening = [85., 65.];
    assert_eq!(hit(&initial, opening), None);
    assert_eq!(hit(&initial, [40., 70.]), Some(18.));

    let camera = |h: &mut Harness| {
        h.app.current_mut().sketch.camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 2.,
            target: [100., 65., 18.],
            ..Default::default()
        };
        h.frame(vec![]);
    };
    let pick = |h: &mut Harness, p: [f32; 3]| {
        let editor = &h.app.current().sketch;
        let viewport = editor.viewport_rect.unwrap();
        let [x, y, _] = editor.camera.project(p, viewport);
        let point = egui::pos2(x, y);
        assert!(viewport.contains(point));
        h.click_at(point);
    };
    camera(&mut h);
    pick(&mut h, [40., 70., 18.]);
    // Finish both workers before the pointer clicks through the inspector rows.
    h.until("the saved panel outline and its current sketch", |app| {
        let project = app.current();
        let editor = &project.sketch;
        project
            .scene
            .is_current(project.session.document().id(), project.session.revision())
            && !project.scene.pending()
            && !editor.sketch_evaluation_pending()
            && editor.solved_for_tests(sketch).is_some()
            && editor.selected_solid() == Some(part)
            && editor.primitive_ready()
    });
    h.click_label("Edit panel outline");
    let editor = &h.app.current().sketch;
    assert!(
        editor.editing,
        "saved panel outline did not open: {}",
        editor.status_message()
    );
    assert_eq!(editor.selected, Some(sketch));
    h.until("the native linked panel sketch solution", |app| {
        let sketch_editor = &app.current().sketch;
        !sketch_editor.sketch_evaluation_pending()
            && sketch_editor.solved_for_tests(sketch).is_some()
    });
    h.click_label("Constraints");
    h.click_label("Select geometry (in order)");
    h.click_label("P4 · 70.00, 40.00");
    h.click_label("Select geometry (in order)");
    h.type_into_field("X", "110");
    h.click_label("Preview position");
    let revision = h.revision();
    h.click_label("Apply point position");
    h.until("the extended outline", |app| {
        app.current().session.revision() == revision + 1
    });
    h.click_label("Finish sketch");
    let extended = applied_panel_gizmo_scene(&mut h);
    assert_eq!(hit(&extended, opening), Some(18.));
    assert_eq!(hit(&extended, [130., 67.]), None);
    assert_eq!(extended.source_producer(part), Some(feature));

    h.click_label("Common");
    h.click_label("Sketch");
    camera(&mut h);
    pick(&mut h, [85., 65., 18.]);
    h.until("the sketch on the new panel material", |app| {
        app.current().sketch.editing
    });
    let cut_sketch = h.app.current().sketch.selected.unwrap();
    let h_doc = h.app.current().session.document();
    let cut_name = h_doc.get(cut_sketch).unwrap().name.clone();
    let (plane, support) =
        multicad_core::sketch_regions::supporting_face(h_doc, cut_sketch).unwrap();
    assert_eq!(support.target, feature);
    let EntityData::Plane { normal, .. } = &h_doc.get(plane).unwrap().data else {
        panic!("the cut sketch retains its supporting plane");
    };
    let face_up = normal[2] > 0.;
    h.until("the solved face plane", |app| {
        app.current().sketch.solved_for_tests(cut_sketch).is_some()
    });
    h.click_label("Rectangle");
    camera(&mut h);
    let revision = h.revision();
    pick(&mut h, [80., 60., 18.]);
    pick(&mut h, [90., 70., 18.]);
    h.until("the closed cutout outline", |app| {
        app.current().session.revision() == revision + 1
            && app
                .current()
                .sketch
                .solved_for_tests(cut_sketch)
                .is_some_and(|solved| solved.curves.len() == 4)
    });
    h.click_label("Finish sketch");
    h.click_label("Common");
    h.click_label(&cut_name);
    camera(&mut h);
    pick(&mut h, [85., 65., 18.]);
    h.until("the selected cut area", |app| {
        let project = app.current();
        project
            .sketch
            .selected_profiles(project.session.document(), project.session.revision())
            .is_ok_and(|(sketch, profiles)| sketch == cut_sketch && profiles.len() == 1)
    });
    h.click_label("Extrude");
    let operation = h
        .texts()
        .into_iter()
        .find(|label| label.starts_with("Automatic · "))
        .expect("the Extrude operation selector");
    h.click_label(&operation);
    h.click_label("Cut / remove material");
    h.type_into_field("Distance", "22");
    if face_up {
        h.click_label("Reverse direction");
    }
    let before_cut = h.app.current().session.document().clone();
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let preview = checked_panel_gizmo_scene(&mut h);
    assert_eq!(h.app.current().session.document(), &before_cut);
    assert_eq!(hit(&preview, opening), None);
    assert_eq!(hit(&preview, [92., 65.]), Some(18.));

    let revision = h.revision();
    h.click_label("Apply");
    applied(&mut h, "the panel face-sketch cut", revision + 1);
    let after_cut = h.app.current().session.document().clone();
    let scene = applied_panel_gizmo_scene(&mut h);
    assert_eq!(hit(&scene, opening), None);
    assert_eq!(hit(&scene, [92., 65.]), Some(18.));
    assert_eq!(model::read_panel(&after_cut, feature).unwrap(), panel);
    let head = scene.source_producer(part).unwrap();
    let cut = model::read_boolean(&after_cut, head).unwrap();
    assert_eq!(cut.operation, model::Operation::Cut);
    assert_eq!(
        cut.target,
        model::BodyInput {
            body: part,
            producer: feature
        }
    );
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &before_cut);
    assert_eq!(hit(&applied_panel_gizmo_scene(&mut h), opening), Some(18.));
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &after_cut);

    let mut bytes = vec![];
    let limits = FileLimits::default();
    project_file::write(
        &ProjectFile::new(after_cut.clone()).unwrap(),
        &mut bytes,
        limits,
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        limits,
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(reopened, after_cut);
    let compiled = multicad_model::Compiler::default()
        .compile(&reopened, 0)
        .unwrap();
    assert_eq!(compiled.snapshot().bodies[&part], head);
    let records = compiled.cut_list(&reopened).unwrap();
    let [record] = records.as_slice() else {
        panic!("one checked cut-list record after reopen");
    };
    assert_eq!(
        (record.part, record.feature, record.stock),
        (part, feature, stock)
    );
    assert_eq!(record.cut.finished_mm, [180., 120.]);
    assert_eq!(record.cut.thickness_mm, 18.);
    assert!((record.volume_mm3 - 257_400.).abs() < 1e-4);
    assert!(record.issues.is_empty(), "{:?}", record.issues);

    h = Harness::with_size(reopened, egui::vec2(1360., 1000.));
    h.click_label("Sketch");
    camera(&mut h);
    let pad = [50., 85.];
    pick(&mut h, [50., 85., 18.]);
    h.until("the additive sketch on the machined panel", |app| {
        let editor = &app.current().sketch;
        editor.editing
            && editor
                .selected
                .is_some_and(|id| editor.solved_for_tests(id).is_some())
    });
    let pad_sketch = h.app.current().sketch.selected.unwrap();
    let doc = h.app.current().session.document();
    let name = doc.get(pad_sketch).unwrap().name.clone();
    let (plane, support) = multicad_core::sketch_regions::supporting_face(doc, pad_sketch).unwrap();
    assert_eq!(support.target, head);
    let EntityData::Plane { normal, .. } = &doc.get(plane).unwrap().data else {
        panic!("the additive sketch has a planar support");
    };
    let face_up = normal[2] > 0.;
    h.click_label("Rectangle");
    camera(&mut h);
    let revision = h.revision();
    pick(&mut h, [40., 80., 18.]);
    pick(&mut h, [60., 90., 18.]);
    h.until("the closed additive outline", |app| {
        app.current().session.revision() == revision + 1
            && app
                .current()
                .sketch
                .solved_for_tests(pad_sketch)
                .is_some_and(|solved| solved.curves.len() == 4)
    });
    h.click_label("Finish sketch");
    h.click_label("Common");
    h.click_label(&name);
    h.until(
        "the rebuilt panel and its finished additive sketch",
        |app| {
            let project = app.current();
            project.sketch.selected == Some(pad_sketch)
                && project.sketch.solved_for_tests(pad_sketch).is_some()
                && project
                    .scene
                    .is_current(project.session.document().id(), project.session.revision())
        },
    );
    camera(&mut h);
    pick(&mut h, [50., 85., 18.]);
    h.until("the selected additive region", |app| {
        let project = app.current();
        project
            .sketch
            .selected_profiles(project.session.document(), project.session.revision())
            .is_ok_and(|(sketch, profiles)| sketch == pad_sketch && profiles.len() == 1)
    });
    h.click_label("Extrude");
    let selector = h
        .texts()
        .into_iter()
        .find(|label| label.starts_with("Automatic · "))
        .unwrap();
    h.click_label(&selector);
    h.click_label("Join / merge");
    h.type_into_field("Distance", "10");
    if !face_up {
        h.click_label("Reverse direction");
    }
    let before_join = h.app.current().session.document().clone();
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let preview = checked_panel_gizmo_scene(&mut h);
    assert_eq!(h.app.current().session.document(), &before_join);
    assert!(hit(&preview, pad).is_some_and(|z| (z - 28.).abs() < 1e-6));
    assert_eq!(hit(&preview, opening), None);
    let revision = h.revision();
    h.click_label("Apply");
    applied(
        &mut h,
        "add stock along the machined panel face",
        revision + 1,
    );
    let stored = h.app.current().session.document();
    bytes.clear();
    project_file::write(
        &ProjectFile::new(stored.clone()).unwrap(),
        &mut bytes,
        limits,
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        limits,
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&reopened, stored);
    let mut reopened = Harness::new(reopened);
    let built = applied_panel_gizmo_scene(&mut reopened);
    assert_eq!(
        built
            .instances()
            .iter()
            .map(|instance| instance.id)
            .collect::<Vec<_>>(),
        [part]
    );
    assert!(hit(&built, pad).is_some_and(|z| (z - 28.).abs() < 1e-6));
    assert_eq!(hit(&built, opening), None);
}

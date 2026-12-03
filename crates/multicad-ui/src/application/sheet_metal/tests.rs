use super::super::ui_harness::Harness;
use super::*;
use crate::{camera::Camera, viewport::Scene};
use multicad_core::{
    constraint_sketch::source::Source,
    document::{Entity, EntityData},
    materials::{LibraryDefinition, Stock, StockKind},
    model::{self, SheetBase},
    sketch::Datum,
};

fn stock_document() -> (Document, EntityId) {
    let steel = Entity::new(
        "DC01 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [180, 184, 190, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: steel.id,
        paneling: None,
        specification: StockKind::Sheet {
            thickness_mm: 2.,
            length_mm: 2000.,
            width_mm: 1000.,
            inside_bend_radius_mm: 2.,
            k_factor: 0.4,
        },
    })
    .entity(EntityId::new(), "DC01 sheet stock")
    .unwrap();
    let stock_id = stock.id;
    let mut session = Session::new(Document::new("Sheet metal").unwrap()).unwrap();
    let prepared = multicad_core::materials::prepare_library(
        &session,
        0,
        Actor::local(Channel::Ui),
        &[steel, stock],
    )
    .unwrap();
    session.commit(prepared).unwrap();
    (session.document().clone(), stock_id)
}

fn current_scene(h: &mut Harness) -> &Scene {
    h.until("the rebuilt native sheet scene", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    h.app.current().scene.visible().unwrap()
}

fn sheet_preview_ready(app: &Application) -> bool {
    let p = app.current();
    p.sketch.model_can_apply(&p.session, &p.resources)
}

fn sheet_preview(h: &mut Harness) -> std::sync::Arc<Scene> {
    h.until("the checked native sheet preview", sheet_preview_ready);
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn apply_sheet(h: &mut Harness) {
    h.until("the sheet preview before Apply", sheet_preview_ready);
    let revision = h.revision();
    h.click_label("Apply");
    h.until("one applied sheet transaction", |app| {
        app.current().session.revision() == revision + 1 && !app.current().sketch.model_active()
    });
}

fn sheet_source(h: &Harness) -> (EntityId, model::SheetDefinition) {
    let document = h.app.current().session.document();
    let mut sheet_parts = model::sheet_parts(document);
    let feature = sheet_parts.next().expect("one applied sheet").id;
    assert!(sheet_parts.next().is_none());
    (feature, model::read_sheet(document, feature).unwrap())
}

fn native_sheet_record(h: &Harness) -> multicad_model::SheetRecord {
    let document = h.app.current().session.document();
    let mut entries = multicad_model::Compiler::default()
        .compile(document, h.revision())
        .unwrap()
        .sheet_metal(document)
        .unwrap();
    assert_eq!(entries.len(), 1);
    entries.pop().unwrap()
}

fn assert_create_has_no_flange_controls(labels: &[String]) {
    for label in ["Flanges", "Edge 1 · along length at v = 0", "Leg length"] {
        assert!(!labels.iter().any(|text| text == label), "{labels:?}");
    }
}

#[test]
fn metal_creates_edits_and_flanges_a_rectangular_stock_sheet_in_separate_steps() {
    let (before, stock) = stock_document();
    let mut h = Harness::new(before.clone());
    h.click_label("Metal");
    assert!(!h.app.enabled(Command::SheetFlange));
    h.click_label("Create sheet part");
    let labels = h.texts();
    assert!(labels.iter().any(|text| text == "Length"), "{labels:?}");
    assert!(labels.iter().any(|text| text == "Width"), "{labels:?}");
    assert_create_has_no_flange_controls(&labels);
    h.type_into_field("Length", "210");
    h.type_into_field("Width", "90");
    let preview = sheet_preview(&mut h);
    let [sheet] = preview.instances() else {
        panic!("one rectangular sheet in the preview");
    };
    let part = sheet.id;
    let initial_bounds = [[0., 0., 0.], [210., 90., 2.]];
    assert_eq!(preview.native_instance_bounds(part), Some(initial_bounds));
    assert_eq!(h.app.current().session.document(), &before);

    apply_sheet(&mut h);
    let (feature, created) = sheet_source(&h);
    assert_eq!(created.stock, stock);
    assert_eq!(created.output.body, part);
    assert!(created.flanges.is_empty());
    assert!(
        matches!(created.base, SheetBase::Rectangle { length, width, .. }
        if length == model::length(210.) && width == model::length(90.))
    );
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(initial_bounds)
    );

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
    h.click_label(&format!("Edit {name}"));
    assert_eq!(h.app.current().sketch.model_label(), "Edit sheet part");
    h.type_into_field("Length", "240");
    h.type_into_field("Width", "95");
    let resized_bounds = [[0., 0., 0.], [240., 95., 2.]];
    let resized = sheet_preview(&mut h);
    assert_eq!(resized.native_instance_bounds(part), Some(resized_bounds));
    apply_sheet(&mut h);
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(resized_bounds)
    );
    let (edited_feature, edited) = sheet_source(&h);
    assert_eq!(edited_feature, feature);
    assert_eq!(edited.output.body, part);
    assert_eq!(edited.stock, stock);
    assert!(edited.flanges.is_empty());
    let resized_document = h.app.current().session.document().clone();

    h.click_label(&name);
    h.click_label("Add flange");
    assert_eq!(h.app.current().sketch.model_label(), "Add flange");
    assert!(!sheet_preview_ready(&h.app));
    let camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 1.8,
        target: [120., 47.5, 0.],
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let [x, y, _] = camera.project(
        [120., 0., 0.],
        h.app.current().sketch.viewport_rect.unwrap(),
    );
    h.click_at(egui::pos2(x, y));
    let flange = sheet_preview(&mut h);
    let folded_bounds = flange.native_instance_bounds(part).unwrap();
    assert!(
        folded_bounds[1][2] - folded_bounds[0][2] > 10.,
        "{folded_bounds:?}"
    );
    assert_eq!(h.app.current().session.document(), &resized_document);
    apply_sheet(&mut h);
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(folded_bounds)
    );
    let (folded_feature, folded) = sheet_source(&h);
    assert_eq!(folded_feature, feature);
    assert_eq!(folded.output.body, part);
    assert_eq!(folded.base, edited.base);
    assert_eq!(folded.stock, stock);
    assert!(matches!(folded.flanges.as_slice(), [flange] if flange.edge == 0));
    let record = native_sheet_record(&h);
    assert!(matches!(record.bends.as_slice(), [bend] if bend.edge == 0 && bend.angle_deg == 90.));
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(resized_bounds)
    );
    assert_eq!(h.app.current().session.document(), &resized_document);
}

#[test]
fn metal_creates_a_linked_notched_sheet_and_rebuilds_when_its_sketch_point_moves() {
    let (document, sketch, stock) = notched_sketch_document();
    let mut h = Harness::new(document);
    h.click_label("Metal");
    h.click_label(NOTCHED_SKETCH);
    h.click_label("Create sheet part");
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Linked sketch: Notched outline"),
        "{labels:?}"
    );
    for field in ["Length", "Width"] {
        assert!(!labels.iter().any(|label| label == field), "{labels:?}");
    }
    assert_create_has_no_flange_controls(&labels);
    apply_sheet(&mut h);
    let (feature, linked) = sheet_source(&h);
    let SheetBase::Profile { profile } = &linked.base else {
        panic!("the sheet should be driven by its selected sketch");
    };
    assert_eq!(profile.sketch, sketch);
    assert_eq!(linked.stock, stock);
    let part = linked.output.body;
    let hit = |scene: &Scene, [x, y]: [f64; 2]| {
        scene
            .pick_face(crate::viewport::Ray::new([x, y, 50.], [0., 0., -1.]).unwrap())
            .filter(|hit| hit.instance == part)
            .map(|hit| hit.point_mm[2])
    };
    let initial = current_scene(&mut h);
    assert_eq!(
        initial.native_instance_bounds(part),
        Some([[0., 0., 0.], [180., 120., 2.]])
    );
    assert_eq!(hit(initial, [30., 95.]), Some(2.));
    assert_eq!(hit(initial, [140., 20.]), Some(2.));
    assert_eq!(hit(initial, [83., 75.]), None);
    let original = native_sheet_record(&h);
    assert!(
        (original.flat_area_mm2 - 12800.).abs() < 1e-6,
        "{original:?}"
    );

    h.right_click_label(NOTCHED_SKETCH);
    h.click_label("Edit sketch");
    h.until("the current editable outline sketch", |app| {
        app.current().sketch.editing && !app.current().sketch.sketch_evaluation_pending()
    });
    h.click_label("Constraints");
    h.click_label("Select geometry (in order)");
    h.click_label("P4 · 70.00, 40.00");
    h.click_label("Select geometry (in order)");
    assert!(h.texts().iter().any(|label| label == "Point P4 position"));
    h.type_into_field("X", "110");
    h.click_label("Preview position");
    let revision = h.revision();
    h.click_label("Apply point position");
    h.until("the applied outline point position", |app| {
        app.current().session.revision() == revision + 1
    });
    h.click_label("Finish sketch");

    let rebuilt = current_scene(&mut h);
    assert_eq!(hit(rebuilt, [83., 75.]), Some(2.));
    assert_eq!(hit(rebuilt, [125., 75.]), None);
    let (rebuilt_feature, rebuilt_sheet) = sheet_source(&h);
    assert_eq!(rebuilt_feature, feature);
    assert_eq!(rebuilt_sheet, linked);
    let rebuilt = native_sheet_record(&h);
    assert!((rebuilt.flat_area_mm2 - 14400.).abs() < 1e-6, "{rebuilt:?}");
}

const NOTCHED_SKETCH: &str = "Notched outline";

fn notched_sketch_document() -> (Document, EntityId, EntityId) {
    let (before, stock) = stock_document();
    let (sketch, edits) = Source::create(Datum::Xy, NOTCHED_SKETCH).unwrap();
    let document = before.edited(&edits).unwrap();
    let mut source = Source::read(&document, sketch).unwrap().0;
    let corners = [
        [0., 0.],
        [180., 0.],
        [180., 40.],
        [70., 40.],
        [70., 120.],
        [0., 120.],
    ];
    let points = corners.map(|point| source.add_point(point));
    for (a, b) in points.into_iter().zip(points.into_iter().cycle().skip(1)) {
        source.add_line(a, b);
    }
    let edits = source.replace(&document, sketch).unwrap();
    (document.edited(&edits).unwrap(), sketch, stock)
}

fn top_sheet_camera(h: &mut Harness) {
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 1.65,
        target: [120., 75., 0.],
        ..Default::default()
    };
    h.frame(vec![]);
}

fn stage_sheet_viewport_dimension(h: &mut Harness, part: EntityId, label: &str, value: &str) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let caption = format!("{label} · ");
    let out = h.render(vec![]);
    let at = out
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(&caption) => {
                let center = text.pos + text.galley.size() * 0.5;
                viewport.contains(center).then_some(center)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the {label} handle on the sheet viewport"));
    out.drop_without_applying_deltas();
    h.click_at(at);

    let field_id = egui::Id::new(("primitive-corner-editor", part)).with(label);
    for _ in 0..4 {
        h.frame(vec![]);
        if h.ctx.memory(|memory| memory.has_focus(field_id)) {
            break;
        }
    }
    assert!(
        h.ctx.memory(|memory| memory.has_focus(field_id)),
        "the {label} viewport handle should focus the {label} popup field"
    );
    h.frame(vec![egui::Event::Text(value.into())]);
    h.click_label("Done");
}

enum SheetPoseHandle {
    MoveX,
    RotateZ,
}

fn stage_sheet_pose(h: &mut Harness, handle: SheetPoseHandle, value: &str) {
    use egui::{Color32, epaint::ColorMode};

    h.frame(vec![egui::Event::PointerGone]);
    let out = h.render(vec![]);
    let (label, at) = match handle {
        SheetPoseHandle::MoveX => {
            let [start, end] = out
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if points[0].distance(points[1]) > 25.
                            && stroke.color == Color32::from_rgb(194, 55, 61) =>
                    {
                        Some(*points)
                    }
                    _ => None,
                })
                .expect("the painted red X shaft");
            ("Exact Move X", start.lerp(end, 0.9))
        }
        SheetPoseHandle::RotateZ => {
            let ring = out
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Path(path)
                        if path.points.len() > 40
                            && !path.closed
                            && matches!(path.stroke.color, ColorMode::Solid(color)
                                if color == Color32::from_rgb(52, 112, 211)) =>
                    {
                        Some(&path.points)
                    }
                    _ => None,
                })
                .expect("the painted blue Z ring");
            ("Exact Rotate Z", ring[(ring.len() - 1) / 8])
        }
    };
    out.drop_without_applying_deltas();
    assert!(h.app.current().sketch.viewport_rect.unwrap().contains(at));
    h.click_at(at);
    h.type_into_field_and_enter(label, value);
}

fn assert_sheet_bounds(scene: &Scene, part: EntityId, expected: [[f64; 3]; 2]) {
    let actual = scene.native_instance_bounds(part).unwrap();
    assert!(
        actual
            .into_iter()
            .flatten()
            .zip(expected.into_iter().flatten())
            .all(|(a, b)| (a - b).abs() < 1e-6),
        "expected native sheet bounds {expected:?}, found {actual:?}"
    );
}

#[test]
fn rectangle_sheet_viewport_sizes_moves_and_rotates_native_geometry_before_apply() {
    let (before, stock) = stock_document();
    let mut h = Harness::new(before.clone());
    h.click_label("Metal");
    h.click_label("Create sheet part");
    top_sheet_camera(&mut h);
    let initial = sheet_preview(&mut h);
    let [sheet] = initial.instances() else {
        panic!("one rectangular sheet draft");
    };
    let part = sheet.id;

    // The width marker is at the midpoint of the rectangle's far V side.
    // Give the pointer an X component as well to exercise the axis constraint.
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let [from, to] = [[100., 100., 0.], [112., 200., 0.]].map(|world| {
        let [x, y, _] = sketch.camera.project(world, viewport);
        egui::pos2(x, y)
    });
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![egui::Event::PointerMoved(from)]);
    h.frame(vec![button(from, true)]);
    for step in 1..=4 {
        h.frame(vec![egui::Event::PointerMoved(
            from.lerp(to, step as f32 / 4.),
        )]);
    }
    h.frame(vec![button(to, false)]);
    let wider = sheet_preview(&mut h);
    assert_sheet_bounds(&wider, part, [[0., 0., 0.], [200., 200., 2.]]);

    stage_sheet_viewport_dimension(&mut h, part, "Length", "210");
    let longer = sheet_preview(&mut h);
    assert_sheet_bounds(&longer, part, [[0., 0., 0.], [210., 200., 2.]]);
    stage_sheet_viewport_dimension(&mut h, part, "Width", "90");
    let sized = sheet_preview(&mut h);
    assert_sheet_bounds(&sized, part, [[0., 0., 0.], [210., 90., 2.]]);

    stage_sheet_pose(&mut h, SheetPoseHandle::MoveX, "100");
    let translated = sheet_preview(&mut h);
    assert_sheet_bounds(&translated, part, [[100., 0., 0.], [310., 90., 2.]]);
    stage_sheet_pose(&mut h, SheetPoseHandle::RotateZ, "90");
    let posed = sheet_preview(&mut h);
    assert_sheet_bounds(&posed, part, [[10., 0., 0.], [100., 210., 2.]]);
    assert_eq!(h.app.current().session.document(), &before);

    apply_sheet(&mut h);
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        posed.native_instance_bounds(part)
    );
    let (_, applied) = sheet_source(&h);
    assert_eq!(applied.output.body, part);
    assert_eq!(applied.stock, stock);
    assert!(
        matches!(applied.base, SheetBase::Rectangle { length, width, .. }
        if length == model::length(210.) && width == model::length(90.))
    );
}

#[test]
fn linked_sheet_viewport_moves_and_rotates_its_native_outline_before_apply() {
    let (before, sketch, stock) = notched_sketch_document();
    let mut h = Harness::new(before.clone());
    h.click_label("Metal");
    h.click_label(NOTCHED_SKETCH);
    h.until("the current native linked profile", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    h.click_label("Create sheet part");
    top_sheet_camera(&mut h);
    let initial = sheet_preview(&mut h);
    let [sheet] = initial.instances() else {
        panic!("one linked sheet draft");
    };
    let part = sheet.id;

    stage_sheet_pose(&mut h, SheetPoseHandle::MoveX, "100");
    let moved = sheet_preview(&mut h);
    assert_sheet_bounds(&moved, part, [[100., 0., 0.], [280., 120., 2.]]);
    stage_sheet_pose(&mut h, SheetPoseHandle::RotateZ, "90");
    let posed = sheet_preview(&mut h);
    assert_sheet_bounds(&posed, part, [[-20., 0., 0.], [100., 180., 2.]]);
    let assert_outline = |scene: &Scene| {
        let hit = |[x, y]: [f64; 2]| {
            scene
                .pick_face(crate::viewport::Ray::new([x, y, 50.], [0., 0., -1.]).unwrap())
                .filter(|hit| hit.instance == part)
                .map(|hit| hit.point_mm[2])
        };
        assert_eq!(hit([5., 30.]), Some(2.));
        assert_eq!(hit([80., 140.]), Some(2.));
        assert_eq!(hit([25., 83.]), None);
    };
    assert_outline(&posed);
    assert_eq!(h.app.current().session.document(), &before);

    apply_sheet(&mut h);
    let current = current_scene(&mut h);
    assert_eq!(
        current.native_instance_bounds(part),
        posed.native_instance_bounds(part)
    );
    assert_outline(current);
    let (_, applied) = sheet_source(&h);
    assert_eq!(applied.output.body, part);
    assert_eq!(applied.stock, stock);
    assert!(matches!(applied.base, SheetBase::Profile { profile, .. } if profile.sketch == sketch));
    let document = h.app.current().session.document();
    assert_eq!(document.get(sketch), before.get(sketch));
    let record = native_sheet_record(&h);
    assert!((record.flat_area_mm2 - 12800.).abs() < 1e-6, "{record:?}");
}

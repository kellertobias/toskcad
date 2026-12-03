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
    let (before, stock) = stock_document();
    let name = "Notched outline";
    let (sketch, edits) = Source::create(Datum::Xy, name).unwrap();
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
    let document = document.edited(&edits).unwrap();
    let mut h = Harness::new(document.clone());
    h.click_label("Metal");
    h.click_label(name);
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

    h.right_click_label(name);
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

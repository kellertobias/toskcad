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

const BEND_SKETCH: &str = "Bend station and construction marks";
const BEND_SHEET: &str = "Reference sheet";

fn sketch_flange_document() -> (Document, EntityId, EntityId, EntityId) {
    bend_fixture(false)
}

fn bend_fixture(profile_base: bool) -> (Document, EntityId, EntityId, EntityId) {
    let (mut document, stock) = stock_document();
    let base = if profile_base {
        let (sketch, edits) = Source::create(Datum::Xy, "Reference sheet outline").unwrap();
        document = document.edited(&edits).unwrap();
        let (mut outline, _, _) = Source::read(&document, sketch).unwrap();
        outline.add_rectangle([0., 0.], [130., 90.]).unwrap();
        let region = multicad_core::sketch_regions::extract(&outline)
            .regions
            .first()
            .expect("one rectangular contour")
            .intent();
        document = document
            .edited(&outline.replace(&document, sketch).unwrap())
            .unwrap();
        SheetBase::Profile {
            profile: model::ProfileSource { sketch, region },
        }
    } else {
        SheetBase::Rectangle {
            plane: model::PanelPlane::Xy,
            origin: [model::length(0.), model::length(0.), model::length(0.)],
            length: model::length(130.),
            width: model::length(90.),
        }
    };
    let (sketch, edits) = Source::create(Datum::Xy, BEND_SKETCH).unwrap();
    let document = document.edited(&edits).unwrap();
    let (mut source, _, _) = Source::read(&document, sketch).unwrap();
    let a = source.add_point([14., 12.]);
    let b = source.add_point([36., 21.]);
    source.add_line(a, b);
    let a = source.add_point([10., 35.]);
    let b = source.add_point([110., 35.]);
    let curve = source.add_line(a, b);
    source.sketch.curves.last_mut().unwrap().construction = true;
    for point in [a, b] {
        source.add_constraint(multicad_core::constraint_sketch::ConstraintKind::Fix { point });
    }
    let center = source.add_point([82., 59.]);
    source.add_circle(center, 5.);
    let document = document
        .edited(&source.replace(&document, sketch).unwrap())
        .unwrap();

    let mut session = Session::new(document).unwrap();
    let request = model::SheetRequest::new(
        BEND_SHEET,
        model::SheetDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            stock,
            placement: None,
            base,
            reverse: false,
            inside_radius: None,
            k_factor: None,
            flanges: vec![],
            cutouts: vec![],
            welds: vec![],
            etchings: vec![],
            fasteners: vec![],
        },
    );
    session
        .commit(
            model::prepare_sheet(&session, 0, Actor::local(Channel::Ui), &request)
                .unwrap()
                .prepared,
        )
        .unwrap();
    (session.document().clone(), request.body, sketch, curve)
}

fn bend_dial(h: &mut Harness) -> (Vec<egui::Pos2>, egui::Pos2) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let frame = h.render(vec![]);
    let accent = egui::Color32::from_rgb(77, 205, 224);
    let arc = frame
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Path(path)
                if path.points.len() == 73
                    && path.stroke.color == egui::epaint::ColorMode::Solid(accent)
                    && viewport.contains(path.points[36]) =>
            {
                Some(path.points.clone())
            }
            _ => None,
        });
    let handle = frame
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Circle(circle)
                if circle.fill == accent
                    && circle.radius == 5.
                    && viewport.contains(circle.center) =>
            {
                Some(circle.center)
            }
            _ => None,
        });
    frame.drop_without_applying_deltas();
    (
        arc.expect("the projected bend dial"),
        handle.expect("the current bend angle handle"),
    )
}

fn close_to(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-5,
        "expected {expected}, found {actual}"
    );
}

#[test]
fn add_flange_accepts_a_preselected_straight_line_from_the_model_inspector() {
    let (document, part, sketch, curve) = sketch_flange_document();
    let (mut source, _, _) = Source::read(&document, sketch).unwrap();
    let outside_start = source.add_point([160., 110.]);
    let outside_end = source.add_point([200., 110.]);
    source.add_line(outside_start, outside_end);
    let document = document
        .edited(&source.replace(&document, sketch).unwrap())
        .unwrap();
    let select_bend_sketch = |h: &mut Harness| {
        h.click_label(BEND_SKETCH);
        h.until("the native solution for the selected bend sketch", |app| {
            let editor = &app.current().sketch;
            editor.selected == Some(sketch) && editor.solved_for_tests(sketch).is_some()
        });
    };
    let mut h = Harness::new(document.clone());
    h.click_label("Metal");
    select_bend_sketch(&mut h);
    h.click_label("Line · 40.00 mm");
    h.click_label("Add flange");
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .sheet_sketch_reference_picking()
    );
    h.click_label("Cancel");
    select_bend_sketch(&mut h);
    h.click_label("Line · 100.00 mm");
    h.click_label("Add flange");
    assert_eq!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .sheet_reference_line(),
        Some((sketch, curve))
    );
    assert!(sheet_preview(&mut h).native_instance_bounds(part).is_some());
    assert_eq!(h.app.current().session.document(), &document);
}

#[test]
fn add_sketch_returns_to_the_same_flange_and_uses_its_new_bend_line() {
    let (document, part, _, _) = sketch_flange_document();
    let feature = model::sheet_feature(&document, part).unwrap();
    let mut h = Harness::new(document);
    h.click_label("Metal");
    h.click_label(BEND_SHEET);
    h.click_label("Add flange");
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .sheet_sketch_reference_picking()
    );
    h.click_label("Add Sketch");
    h.until("the independent bend sketch", |app| {
        app.mode == Mode::Sketch && app.current().sketch.editing
    });
    let sketch = h.app.current().sketch.selected.unwrap();
    let p = h.app.current();
    let (_, frame, _) = Source::read(p.session.document(), sketch).unwrap();
    assert!(
        !p.session
            .document()
            .evaluation_dependencies(sketch)
            .unwrap()
            .contains(&feature)
    );
    assert_eq!(p.sketch.tool, Some(crate::sketch_editor::DrawTool::Line));
    // Both endpoints are inside the native flat base and the line splits it.
    let values = [[16., 40., 0.], [114., 40., 0.]]
        .into_iter()
        .flat_map(|world| frame.coordinates(world))
        .map(|value| value.to_string())
        .collect::<Vec<_>>();
    let args = values.iter().map(String::as_str).collect::<Vec<_>>();
    h.app
        .invoke(
            Command::Draw(crate::sketch_editor::DrawTool::Line),
            &args,
            Channel::Ui,
        )
        .unwrap();
    h.click_label("Finish sketch");
    assert_eq!(h.app.mode, Mode::Model);
    assert_eq!(h.app.current().sketch.model_label(), "Add flange");
    let p = h.app.current();
    let (selected_sketch, curve) = p.sketch.model_for_tests().sheet_reference_line().unwrap();
    assert_eq!(selected_sketch, sketch);
    let pending = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(pending[1][2] - pending[0][2] > 10.);
    apply_sheet(&mut h);
    let (producer, created) = sheet_source(&h);
    assert_eq!(producer, feature);
    assert_eq!(created.output.body, part);
    assert!(matches!(created.flanges[0].reference(),
        model::FlangeReference::SketchLine { sketch: id, curve: line, .. } if id == sketch && line == curve
    ));
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(pending)
    );
}

#[test]
fn a_bend_line_drawn_on_the_sheets_own_face_stays_attached_after_folding() {
    let (document, part, _, _) = sketch_flange_document();
    let feature = model::sheet_feature(&document, part).unwrap();
    let mut h = Harness::new(document);
    let plan = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 3.,
        target: [65., 45., 2.],
        ..Default::default()
    };
    h.click_label("Common");
    h.click_label("Sketch");
    h.app.current_mut().sketch.camera = plan;
    h.frame(vec![]);
    click_sheet_world(&mut h, [65., 40., 2.]);
    h.until("a solved sketch on the sheet face", |app| {
        let editor = &app.current().sketch;
        editor.editing
            && editor
                .selected
                .is_some_and(|sketch| editor.solved_for_tests(sketch).is_some())
    });
    let sketch = h.app.current().sketch.selected.unwrap();
    let document = h.app.current().session.document();
    let (plane, anchor) = multicad_core::sketch_regions::supporting_face(document, sketch).unwrap();
    assert_eq!(anchor.target, feature);
    let intent = anchor.geometry.clone().unwrap();
    h.click_label("Line");
    click_sheet_world(&mut h, [0., 40., 2.]);
    click_sheet_world(&mut h, [114., 40., 2.]);
    h.until("the drawn bend line", |app| {
        app.current()
            .sketch
            .solved_for_tests(sketch)
            .is_some_and(|solved| {
                solved
                    .curves
                    .iter()
                    .filter(|curve| !curve.construction)
                    .count()
                    == 1
            })
    });
    h.click_label("Finish sketch");
    let document = h.app.current().session.document();
    let [projected] = multicad_core::sketch_external::bindings(document, sketch)
        .unwrap()
        .try_into()
        .expect("edge snap created one projected reference");
    assert_eq!(projected.source, feature);
    h.click_label("Metal");
    h.click_label(BEND_SHEET);
    h.click_label("Add flange");
    h.app.current_mut().sketch.camera = plan;
    h.frame(vec![]);
    click_sheet_world(&mut h, [66., 40., 2.]);
    let expected = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(expected[1][2] - expected[0][2] > 10.);
    assert_eq!(
        multicad_core::sketch_regions::supporting_face(h.app.current().session.document(), sketch)
            .unwrap()
            .1
            .target,
        feature
    );
    apply_sheet(&mut h);
    let (saved_feature, sheet) = sheet_source(&h);
    assert_eq!(saved_feature, feature);
    assert!(matches!(sheet.flanges[0].reference(),
        model::FlangeReference::SketchLine { sketch: bend_sketch, .. } if bend_sketch == sketch
    ));
    let document = h.app.current().session.document();
    let (saved_plane, anchor) =
        multicad_core::sketch_regions::supporting_face(document, sketch).unwrap();
    assert_eq!(saved_plane, plane);
    assert_eq!(anchor.geometry.as_ref(), Some(&intent));
    assert_eq!(
        model::sheet_flat_support_owner(document, anchor.target).unwrap(),
        feature
    );
    let remapped = multicad_core::sketch_external::bindings(document, sketch).unwrap();
    assert_eq!(remapped.len(), 1);
    assert_eq!(remapped[0].source, anchor.target);
    assert_eq!(remapped[0].reference, projected.reference);
    assert_eq!(remapped[0].intent, projected.intent);
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(part),
        Some(expected)
    );
}

#[test]
fn profile_base_flange_uses_native_face_and_bend_receipts_in_viewport() {
    let (document, part, sketch, _) = bend_fixture(true);
    let mut h = Harness::new(document.clone());
    h.app.set_sketch_queries(std::sync::Arc::new(|| {
        Ok(Box::new(multicad_kernel::NativeRegionQueries::default()))
    }));
    h.click_label("Metal");
    h.click_label(BEND_SHEET);
    h.click_label("Add flange");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 3.,
        target: [65., 45., 0.],
        ..Default::default()
    };
    h.frame(vec![]);
    h.until("a solved bend sketch on a profile-based sheet", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Cancel line selection")
    );
    let editor = &h.app.current().sketch;
    let [x, y, _] = editor
        .camera
        .project([75., 35., 0.], editor.viewport_rect.unwrap());
    h.click_at(egui::pos2(x, y));
    h.click_label("Left");
    h.type_into_field("Bend angle", "35");
    let preview = sheet_preview(&mut h);
    let bounds = preview.native_instance_bounds(part).unwrap();
    assert!(bounds[1][2] > 10., "{bounds:?}");
    h.app.current_mut().sketch.camera = Camera {
        yaw: 1.1,
        pitch: 0.42,
        scale: 4.,
        target: [65., 38., 8.],
        ..Default::default()
    };
    h.frame(vec![egui::Event::PointerGone]);
    let (arc, handle) = bend_dial(&mut h);
    assert!(handle.distance(arc[43]) < 1.);
    assert_eq!(h.app.current().session.document(), &document);
}

#[test]
fn sketch_line_flange_keeps_native_angle_position_and_developed_bend_on_reopen() {
    use multicad_core::project_file::{self, ProjectFile};

    let (document, part, sketch, curve) = sketch_flange_document();
    let mut h = Harness::new(document.clone());
    h.app.set_sketch_queries(std::sync::Arc::new(|| {
        Ok(Box::new(multicad_kernel::NativeRegionQueries::default()))
    }));
    h.click_label("Metal");
    h.click_label(BEND_SHEET);
    h.click_label("Add flange");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 3.,
        target: [65., 45., 0.],
        ..Default::default()
    };
    h.frame(vec![]);
    h.until("the authored bend sketch in the viewport", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Cancel line selection")
    );
    let editor = &h.app.current().sketch;
    let rect = editor.viewport_rect.unwrap();
    let [circle, line] = [[87., 59., 0.], [75., 35., 0.]].map(|world| {
        let [x, y, _] = editor.camera.project(world, rect);
        egui::pos2(x, y)
    });
    h.click_at(circle);
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Cancel line selection")
    );
    h.click_at(line);
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == &format!("{BEND_SKETCH} · Line 2")),
        "{labels:?}"
    );
    h.click_label("Left");
    h.type_into_field("Leg length", "24");
    h.type_into_field("Bend angle", "90");

    h.click_label("Inside");
    let inside = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(h.texts().iter().any(|label| label == "Inside reference"));
    h.click_label("Center");
    let center = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(h.texts().iter().any(|label| label == "Center reference"));
    h.click_label("Outside");
    let outside = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(h.texts().iter().any(|label| label == "Outside reference"));
    for (bounds, aligned_y) in [(inside, 37.), (center, 36.), (outside, 35.)] {
        close_to(bounds[0][0], 0.);
        close_to(bounds[1][0], 130.);
        close_to(bounds[1][1], aligned_y);
        assert!(bounds[1][2] > 24.);
    }

    h.app.current_mut().sketch.camera = Camera {
        yaw: 1.1,
        pitch: 0.42,
        scale: 4.,
        target: [65., 38., 8.],
        ..Default::default()
    };
    h.frame(vec![egui::Event::PointerGone]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let frame = h.render(vec![]);
    let landmarks = frame
        .shapes
        .iter()
        .filter_map(|clip| match &clip.shape {
            egui::Shape::Text(text) if viewport.contains(text.pos) => Some(text.galley.text()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let marked = ["Bend start", "Free end", "Folding side"].map(|label| landmarks.contains(&label));
    frame.drop_without_applying_deltas();
    assert_eq!(
        marked,
        [true, true, true],
        "mark the bend start, free end, and folding side in 3D"
    );
    let (arc, handle) = bend_dial(&mut h);
    assert!(handle.distance(arc[54]) < 1.);
    let pointer = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![egui::Event::PointerMoved(handle)]);
    h.frame(vec![pointer(handle, true)]);
    for point in arc[28..54].iter().rev() {
        h.frame(vec![egui::Event::PointerMoved(*point)]);
    }
    h.until(
        "the native downward bend while the angle handle is held",
        |app| {
            let project = app.current();
            project
                .sketch
                .model_for_tests()
                .display_scene(&project.session, &project.resources)
                .and_then(|scene| scene.native_instance_bounds(part))
                .is_some_and(|bounds| bounds[0][2] < -5.)
        },
    );
    h.frame(vec![pointer(arc[28], false)]);
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label
            .replace('−', "-")
            .parse::<f64>()
            .is_ok_and(|value| (value + 40.).abs() < 0.1)),
        "{labels:?}"
    );
    assert_eq!(h.revision(), 0);

    h.type_into_field("Bend angle", "-47.5");
    let expected_bounds = sheet_preview(&mut h).native_instance_bounds(part).unwrap();
    assert!(expected_bounds[0][2] < -10.);
    let (arc, handle) = bend_dial(&mut h);
    assert!(handle.distance(arc[26].lerp(arc[27], 0.5)) < 1.);
    assert_eq!(h.app.current().session.document(), &document);
    apply_sheet(&mut h);

    let (feature, saved) = sheet_source(&h);
    let [flange] = saved.flanges.as_slice() else {
        panic!("one sketch-line flange")
    };
    assert_eq!(flange.length, model::length(24.));
    assert!(matches!(flange.kind,
        model::FlangeKind::PositionedBend {
            reference: model::FlangeReference::SketchLine { sketch: actual_sketch, curve: actual_curve, side: model::FlangeFoldSide::Left },
            position: model::FlangePosition::Outside,
            ..
        } if actual_sketch == sketch && actual_curve == curve));
    let saved_document = h.app.current().session.document();
    let native = multicad_model::Compiler::default()
        .compile(saved_document, h.revision())
        .unwrap();
    let flat = native.unfold(saved_document, part).unwrap();
    let [bend] = flat.bends.as_slice() else {
        panic!("one developed bend")
    };
    assert_eq!(bend.record.direction, "down");
    close_to(bend.record.angle_deg, 47.5);
    close_to(bend.record.length_mm, 130.);
    assert_eq!(
        bend.record.reference,
        model::FlangeReference::SketchLine {
            sketch,
            curve,
            side: model::FlangeFoldSide::Left,
        }
    );
    assert_eq!(bend.record.position, Some(model::FlangePosition::Outside));
    assert_eq!(flat.chart.legs.len(), 1);
    assert_eq!(flat.chart.bend_zones.len(), 1);

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(saved_document.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(model::read_sheet(&opened, feature).unwrap(), saved);
    let mut opened_ui = Harness::new(opened.clone());
    assert_eq!(
        current_scene(&mut opened_ui).native_instance_bounds(part),
        Some(expected_bounds)
    );
    let native = multicad_model::Compiler::default()
        .compile(&opened, 0)
        .unwrap();
    assert_eq!(native.unfold(&opened, part).unwrap(), flat);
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
    h.click_label("Sheet edge");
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
    h.until("the current native linked profile", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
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

const BENT_SHEET: &str = "Bent stock sheet";

#[test]
fn sheet_marks_edit_flange_seams_without_removing_metal() {
    let (doc, input) = bent_stock_sheet();
    let mut h = Harness::new(doc);
    current_scene(&mut h);
    let before = native_sheet_record(&h).volume_mm3;
    h.click_label("Metal");
    h.click_label(BENT_SHEET);
    assert!(h.app.enabled(Command::SheetMarks));
    h.click_label("Welds & etching");
    h.click_label("Free edge");
    apply_sheet(&mut h);
    let (_, source) = sheet_source(&h);
    assert_eq!(
        source.welds,
        vec![model::SheetWeld::new(
            &source.flanges[0],
            model::WeldEdge::Tip
        )]
    );
    assert_eq!(native_sheet_record(&h).volume_mm3, before);
    let flat = unfolded(&h, input.body);
    assert_eq!(flat.welds.len(), 1);
    let [a, b] = flat.welds[0].flat_mm;
    assert_eq!(b[0] - a[0], 200.);
}

fn bent_stock_sheet() -> (Document, model::BodyInput) {
    let (document, stock) = stock_document();
    let mut session = Session::new(document).unwrap();
    let sheet = model::SheetRequest::new(
        BENT_SHEET,
        model::SheetDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            stock,
            base: SheetBase::Rectangle {
                plane: model::PanelPlane::Xy,
                origin: [0.; 3].map(model::length),
                length: model::length(200.),
                width: model::length(100.),
            },
            placement: None,
            reverse: false,
            inside_radius: None,
            k_factor: None,
            flanges: vec![model::Flange {
                edge: 0,
                kind: model::FlangeKind::Bend {
                    angle: model::angle(90.),
                },
                direction: model::BendDirection::Up,
                length: model::length(25.),
                inside_radius: None,
                start_inset: None,
                end_inset: None,
                relief: None,
            }],
            cutouts: vec![],
            welds: vec![],
            etchings: vec![],
            fasteners: vec![],
        },
    );
    let source = model::BodyInput {
        body: sheet.body,
        producer: sheet.feature,
    };
    let prepared = model::prepare_sheet(&session, 0, Actor::local(Channel::Ui), &sheet).unwrap();
    session.commit(prepared.prepared).unwrap();
    (session.document().clone(), source)
}

fn click_sheet_world(h: &mut Harness, point: [f32; 3]) {
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project(point, viewport);
    let at = egui::pos2(x, y);
    assert!(
        viewport.contains(at),
        "{point:?} projects outside {viewport:?}"
    );
    h.click_at(at);
}

fn begin_sheet_edge_join(
    h: &mut Harness,
    original: &model::BodyInput,
    corners: [[f32; 2]; 2],
) -> EntityId {
    let sketch = draw_on_sheet(h, original, [100., 50.], corners);
    open_sheet_edge_join(h);
    sketch
}

fn draw_on_sheet(
    h: &mut Harness,
    original: &model::BodyInput,
    face_pick: [f32; 2],
    corners: [[f32; 2]; 2],
) -> EntityId {
    h.click_label("Common");
    h.click_label("Sketch");
    top_sheet_camera(h);
    let [x, y] = face_pick;
    click_sheet_world(h, [x, y, 2.]);
    h.until("the sketch on the live sheet face", |app| {
        app.current().sketch.editing
    });
    let sketch = h.app.current().sketch.selected.unwrap();
    let document = h.app.current().session.document();
    let (_, support) = multicad_core::sketch_regions::supporting_face(document, sketch).unwrap();
    assert_eq!(support.target, original.producer);
    let name = document.get(sketch).unwrap().name.clone();
    h.until("the current native face sketch", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });

    h.click_label("Rectangle");
    // Use an integral projection so the two viewport picks author an exact
    // rectangle in the sheet plane even past the visible stock boundary.
    top_sheet_camera(h);
    h.app.current_mut().sketch.camera.scale = 2.;
    h.frame(vec![]);
    let revision = h.revision();
    for [x, y] in corners {
        click_sheet_world(h, [x, y, 2.]);
    }
    h.until("the exact drawn sheet profile", |app| {
        app.current().session.revision() == revision + 1
            && app
                .current()
                .sketch
                .solved_for_tests(sketch)
                .is_some_and(|solved| solved.curves.len() == 4)
    });
    h.click_label("Finish sketch");
    h.click_label("Common");
    h.click_label(&name);
    sketch
}

fn open_sheet_edge_join(h: &mut Harness) {
    h.click_label("Extrude");
    h.click_label("New body");
    h.click_label("Join / merge");
    assert_sheet_join_controls(h);
}

fn assert_sheet_join_controls(h: &mut Harness) {
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Sheet edge extension"),
        "{labels:?}"
    );
    assert!(
        !labels.iter().any(|label| label == "Distance"),
        "{labels:?}"
    );
}

fn unfolded(h: &Harness, part: EntityId) -> multicad_model::DevelopedPattern {
    let document = h.app.current().session.document();
    multicad_model::Compiler::default()
        .compile(document, h.revision())
        .unwrap()
        .unfold(document, part)
        .unwrap()
}

fn bent_sheet_height(scene: &Scene, part: EntityId, [x, y]: [f64; 2]) -> Option<f64> {
    scene
        .pick_face(crate::viewport::Ray::new([x, y, 100.], [0., 0., -1.]).unwrap())
        .filter(|hit| hit.instance == part)
        .map(|hit| hit.point_mm[2])
}

fn sheet_join_diagnostic(h: &mut Harness) -> String {
    let labels = h.texts();
    let sketch = &h.app.current().sketch;
    let model = sketch.model_for_tests();
    format!(
        "preview error {:?}, pending {}, selected sketch {:?}, tool status {:?}, app message {:?}, labels {labels:?}",
        model.error(),
        model.pending(),
        sketch.selected,
        sketch.status_message(),
        h.app.message,
    )
}

fn wait_for_sheet_join_outcome(h: &mut Harness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !sheet_preview_ready(&h.app) && h.app.current().sketch.model_for_tests().error().is_none()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for Join: {}",
            sheet_join_diagnostic(h)
        );
        h.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn flat_outline_sheet_can_extend_and_cut_new_stock_with_the_same_body_after_reopen() {
    use multicad_core::project_file::{self, FileLimits, ProjectFile};

    let (document, outline, stock) = notched_sketch_document();
    let mut h = Harness::new(document);
    h.click_label("Metal");
    h.click_label(NOTCHED_SKETCH);
    h.until("the current native linked profile", |app| {
        app.current().sketch.solved_for_tests(outline).is_some()
    });
    h.click_label("Create sheet part");
    apply_sheet(&mut h);
    let (producer, sheet) = sheet_source(&h);
    let part = sheet.output.body;
    let base = model::BodyInput {
        body: part,
        producer,
    };
    assert_eq!(sheet.stock, stock);
    assert!(matches!(sheet.base, SheetBase::Profile { profile } if profile.sketch == outline));
    assert_eq!(
        bent_sheet_height(current_scene(&mut h), part, [35., 130.]),
        None
    );
    let initial_area = unfolded(&h, part).area_mm2;

    let extension_sketch = draw_on_sheet(&mut h, &base, [35., 110.], [[20., 110.], [50., 150.]]);
    open_sheet_edge_join(&mut h);
    let before_join = h.app.current().session.document().clone();
    wait_for_sheet_join_outcome(&mut h);
    assert!(
        sheet_preview_ready(&h.app),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    assert_eq!(
        bent_sheet_height(&sheet_preview(&mut h), part, [35., 130.]),
        Some(2.)
    );
    assert_eq!(h.app.current().session.document(), &before_join);
    apply_sheet(&mut h);
    let document = h.app.current().session.document();
    let extended = model::sheet_profile_head(document, part).unwrap();
    let join = model::read_sheet_profile_join(document, extended).unwrap();
    assert_eq!(join.input, base);
    assert_eq!(join.output.body, part);
    assert_eq!(join.profile.sketch, extension_sketch);
    assert!((unfolded(&h, part).area_mm2 - (initial_area + 900.)).abs() < 1e-5);
    current_scene(&mut h);

    let joined = model::BodyInput {
        body: part,
        producer: extended,
    };
    let cut_sketch = draw_on_sheet(&mut h, &joined, [35., 135.], [[30., 130.], [40., 140.]]);
    top_sheet_camera(&mut h);
    h.app.current_mut().sketch.camera.scale = 2.;
    h.frame(vec![]);
    click_sheet_world(&mut h, [35., 135., 2.]);
    h.until("the selected cut area", |app| {
        let project = app.current();
        project
            .sketch
            .selected_profiles(project.session.document(), project.session.revision())
            .is_ok_and(|(sketch, profiles)| sketch == cut_sketch && profiles.len() == 1)
    });
    h.click_label("Extrude");
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "New body"),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    h.click_label("New body");
    h.click_label("Cut / remove material");
    assert!(h.texts().iter().any(|label| label == "Through sheet"));
    let assert_cut = |scene: &Scene| {
        assert_eq!(scene.instances().len(), 1);
        assert_eq!(bent_sheet_height(scene, part, [35., 135.]), None);
        assert_eq!(bent_sheet_height(scene, part, [25., 130.]), Some(2.));
        assert_eq!(bent_sheet_height(scene, part, [35., 110.]), Some(2.));
    };
    let before_cut = h.app.current().session.document().clone();
    wait_for_sheet_join_outcome(&mut h);
    assert!(
        sheet_preview_ready(&h.app),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    assert_cut(&sheet_preview(&mut h));
    assert_eq!(h.app.current().session.document(), &before_cut);
    apply_sheet(&mut h);
    assert_cut(current_scene(&mut h));
    let document = h.app.current().session.document();
    let cut = model::sheet_profile_head(document, part).unwrap();
    let cut_source = model::read_sheet_profile_cut(document, cut).unwrap();
    assert_eq!(cut_source.input, joined);
    assert_eq!(cut_source.output.body, part);
    assert_eq!(cut_source.profile.sketch, cut_sketch);
    assert_eq!(cut_source.face, model::CutoutFace::Base);
    let flat = unfolded(&h, part);
    assert!(
        (flat.area_mm2 - (initial_area + 800.)).abs() < 1e-5,
        "{flat:?}"
    );
    assert!(flat.bends.is_empty());

    let mut file = std::io::Cursor::new(Vec::new());
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut file,
        FileLimits::default(),
    )
    .unwrap();
    file.set_position(0);
    let reopened_document = project_file::read(
        &mut file,
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&reopened_document, document);
    let mut reopened = Harness::new(reopened_document);
    let scene = current_scene(&mut reopened);
    assert_cut(scene);
    assert_eq!(scene.source_producer(part), Some(cut));
    assert_eq!(unfolded(&reopened, part).cut, flat.cut);
}

#[test]
fn folded_sheet_face_sketch_join_extends_the_same_part_and_its_reopened_flat_pattern() {
    use multicad_core::{
        manufacturing::PlanarEdge,
        project_file::{self, FileLimits, ProjectFile},
    };

    let (document, original) = bent_stock_sheet();
    let part = original.body;
    let mut h = Harness::new(document);
    let initial = current_scene(&mut h);
    assert_eq!(bent_sheet_height(initial, part, [100., 110.]), None);
    let initial_flat = unfolded(&h, part);
    assert_eq!(initial_flat.bends.len(), 1);

    let sketch = begin_sheet_edge_join(&mut h, &original, [[60., 80.], [140., 120.]]);
    let before_join = h.app.current().session.document().clone();
    let assert_folded = |scene: &Scene| {
        assert_eq!(bent_sheet_height(scene, part, [100., 110.]), Some(2.));
        assert_eq!(bent_sheet_height(scene, part, [100., 60.]), Some(2.));
        assert_eq!(bent_sheet_height(scene, part, [40., 110.]), None);
        assert_eq!(scene.instances().len(), 1);
        let bounds = scene.native_instance_bounds(part).unwrap();
        assert!((bounds[1][1] - 120.).abs() < 1e-5, "{bounds:?}");
    };
    wait_for_sheet_join_outcome(&mut h);
    assert!(
        sheet_preview_ready(&h.app),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    let preview = sheet_preview(&mut h);
    assert_folded(&preview);
    assert_eq!(h.app.current().session.document(), &before_join);
    apply_sheet(&mut h);
    let applied = current_scene(&mut h);
    assert_folded(applied);
    assert_eq!(
        applied.native_instance_bounds(part),
        preview.native_instance_bounds(part)
    );

    let document = h.app.current().session.document();
    let feature = model::sheet_profile_head(document, part).unwrap();
    assert_ne!(feature, original.producer);
    let joined = model::read_sheet_profile_join(document, feature).unwrap();
    assert_eq!(joined.input, original);
    assert_eq!(joined.output.body, part);
    assert_eq!(joined.profile.sketch, sketch);
    assert_eq!(joined.face, model::CutoutFace::Base);
    assert_eq!(document.get(sketch), before_join.get(sketch));
    let flat = unfolded(&h, part);
    assert_eq!(flat.bends, initial_flat.bends);
    assert!(
        (flat.area_mm2 - initial_flat.area_mm2 - 1600.).abs() < 1e-5,
        "{flat:?}"
    );
    assert!(
        flat.cut
            .loops
            .iter()
            .flat_map(|outline| &outline.edges)
            .any(|edge| {
                matches!(edge, PlanarEdge::Line { a, b }
            if (a[1] - 120.).abs() < 1e-5 && (b[1] - 120.).abs() < 1e-5
                && ((a[0] - b[0]).abs() - 80.).abs() < 1e-5)
            })
    );

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("bent-sheet-extension.tcd");
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut std::fs::File::create(&path).unwrap(),
        FileLimits::default(),
    )
    .unwrap();
    let reopened_document = project_file::read(
        &mut std::fs::File::open(path).unwrap(),
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&reopened_document, document);
    let mut reopened = Harness::new(reopened_document);
    assert_folded(current_scene(&mut reopened));
    let reopened_flat = unfolded(&reopened, part);
    assert_eq!(reopened_flat.cut, flat.cut);
    assert_eq!(reopened_flat.bends, flat.bends);
    reopened.click_label(BENT_SHEET);
    reopened.click_label("Edit extension sketch");
    reopened.until("the reopened extension sketch", |app| {
        let editor = &app.current().sketch;
        editor.editing && editor.selected == Some(sketch)
    });
}

#[test]
fn folded_sheet_face_sketch_join_explains_the_existing_bend_and_keeps_the_sketch_editable() {
    let (document, original) = bent_stock_sheet();
    let mut h = Harness::new(document);
    let before_bounds = current_scene(&mut h).native_instance_bounds(original.body);
    let sketch = begin_sheet_edge_join(&mut h, &original, [[60., -15.], [140., 25.]]);
    let before_join = h.app.current().session.document().clone();
    let reason =
        |message: &str| message.contains("existing bend") || message.contains("free straight edge");
    wait_for_sheet_join_outcome(&mut h);
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .error()
            .is_some_and(reason),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    let labels = h.texts();
    assert!(labels.iter().any(|label| reason(label)), "{labels:?}");
    assert!(h.modeling());
    assert!(!sheet_preview_ready(&h.app));
    assert!(!h.app.enabled(Command::Apply));
    assert_eq!(h.app.current().session.document(), &before_join);
    assert_eq!(
        model::sheet_profile_head(&before_join, original.body),
        Some(original.producer)
    );
    assert_eq!(
        current_scene(&mut h).native_instance_bounds(original.body),
        before_bounds
    );

    let name = before_join.get(sketch).unwrap().name.clone();
    h.click_label("Cancel");
    h.right_click_label(&name);
    h.click_label("Edit sketch");
    h.until("the refused extension can still be corrected", |app| {
        let editor = &app.current().sketch;
        editor.editing && editor.selected == Some(sketch)
    });
    let document = h.app.current().session.document();
    assert_eq!(document, &before_join);
    assert_eq!(
        h.app
            .current()
            .sketch
            .canonical_source(document, sketch)
            .sketch
            .curves
            .len(),
        4
    );
}

#[test]
fn folded_sheet_face_sketch_join_extends_a_full_width_flange_from_its_authored_outline() {
    let (document, original) = bent_stock_sheet();
    let part = original.body;
    let mut h = Harness::new(document);
    let initial = current_scene(&mut h);
    let face = *initial
        .sheet_faces()
        .iter()
        .find(|face| face.part == part && face.face == (model::CutoutFace::Flange { index: 0 }))
        .expect("the native planar flange leg frame");
    let on_outer_face = |[u, v]: [f64; 2]| -> [f64; 3] {
        std::array::from_fn(|i| {
            face.origin_mm[i] + u * face.u[i] + v * face.v[i] + face.through_mm[i]
        })
    };
    let thickness = face
        .through_mm
        .into_iter()
        .map(|n| n * n)
        .sum::<f64>()
        .sqrt();
    let outward = face.through_mm.map(|n| n / thickness);
    let ray_at = |at| {
        let surface = on_outer_face(at);
        let start = std::array::from_fn(|i| surface[i] + outward[i] * 50.);
        crate::viewport::Ray::new(start, outward.map(|n| -n)).unwrap()
    };
    assert!(initial.pick_face(ray_at([100., 35.])).is_none());
    let before_flat = unfolded(&h, part);

    h.click_label("Sketch");
    let center = on_outer_face([100., 12.5]);
    let mut camera = Camera {
        target: center.map(|n| n as f32),
        scale: 2.,
        ..Default::default()
    };
    camera.look_from(outward.map(|n| n as f32));
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    click_sheet_world(&mut h, center.map(|n| n as f32));
    h.until("the attached flange sketch and native support", |app| {
        let p = app.current();
        p.sketch.editing
            && p.scene
                .references()
                .is_some_and(|native| native.stamp.revision == p.session.revision())
    });
    let sketch = h.app.current().sketch.selected.unwrap();
    let p = h.app.current();
    let document = p.session.document();
    let (_, support) = multicad_core::sketch_regions::supporting_face(document, sketch).unwrap();
    assert_eq!(support.target, original.producer);
    let name = document.get(sketch).unwrap().name.clone();
    let (_, sketch_frame, _) = Source::read_for_evaluation(
        document,
        sketch,
        p.session.revision(),
        p.scene.references().map(|evaluation| &evaluation.report),
    )
    .unwrap();
    // Both side edges are exactly coincident with part of the flange outline.
    let args: Vec<_> = [[0., 10.], [200., 40.]]
        .into_iter()
        .flat_map(|corner| sketch_frame.coordinates(on_outer_face(corner)))
        .map(|value| value.to_string())
        .collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    h.app
        .invoke(
            Command::Draw(crate::sketch_editor::DrawTool::Rectangle),
            &args,
            Channel::Ui,
        )
        .unwrap();
    h.until("the solved authored flange outline", |app| {
        app.current()
            .sketch
            .solved_for_tests(sketch)
            .is_some_and(|solved| solved.curves.len() == 4)
    });
    h.click_label("Finish sketch");
    h.click_label("Common");
    h.click_label(&name);
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Profiles · 0 closed areas"),
        "{labels:?}"
    );
    h.click_label("Extrude");
    assert!(h.texts().iter().any(|label| label == "Join / merge"));
    assert_sheet_join_controls(&mut h);
    let before_join = h.app.current().session.document().clone();
    wait_for_sheet_join_outcome(&mut h);
    assert!(
        sheet_preview_ready(&h.app),
        "{}",
        sheet_join_diagnostic(&mut h)
    );
    let assert_leg = |scene: &Scene| {
        let hit = scene
            .pick_face(ray_at([100., 35.]))
            .expect("material past the old flange tip");
        assert_eq!(hit.instance, part);
        assert_eq!(scene.instances().len(), 1);
        for (actual, expected) in hit.point_mm.into_iter().zip(on_outer_face([100., 35.])) {
            assert!((actual - expected).abs() < 1e-5, "{actual} != {expected}");
        }
    };
    let preview = sheet_preview(&mut h);
    assert_leg(&preview);
    assert_eq!(h.app.current().session.document(), &before_join);
    apply_sheet(&mut h);
    let applied = current_scene(&mut h);
    assert_leg(applied);
    assert_eq!(
        applied.native_instance_bounds(part),
        preview.native_instance_bounds(part)
    );
    let document = h.app.current().session.document();
    let feature = model::sheet_profile_head(document, part).unwrap();
    let joined = model::read_sheet_profile_join(document, feature).unwrap();
    assert_eq!(joined.input, original);
    assert_eq!(joined.output.body, part);
    assert_eq!(joined.profile.sketch, sketch);
    assert_eq!(joined.face, model::CutoutFace::Flange { index: 0 });
    let flat = unfolded(&h, part);
    assert_eq!(flat.bends, before_flat.bends);
    assert!(
        (flat.area_mm2 - before_flat.area_mm2 - 3000.).abs() < 1e-5,
        "{flat:?}"
    );
}

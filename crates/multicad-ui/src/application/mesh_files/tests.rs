use super::*;
use crate::{
    application::ui_harness::Harness,
    file_picker,
    modeling::ModelingTool,
    viewport::{Ray, Scene},
};
use multicad_core::{
    exchange::LengthUnit,
    model::imports::{mesh_references, read_mesh_reference},
    project_file::{self, FileLimits, ProjectFile},
};
use multicad_model::export::mesh::{BuildItem, MeshObject, three_mf};
use std::sync::{Arc, Mutex};

struct Picker(Arc<Mutex<Vec<file_picker::Request>>>);
impl file_picker::FilePicker for Picker {
    fn start(&mut self, request: file_picker::Request) -> Result<(), String> {
        self.0.lock().unwrap().push(request);
        Ok(())
    }
    fn poll(&mut self) -> Option<file_picker::Reply> {
        None
    }
}

fn architecture() -> Harness {
    let mut harness = Harness::new(Document::new("Room layout").unwrap());
    harness.click_label("Architecture");
    harness
}

fn choose_file(h: &mut Harness, path: Option<PathBuf>, global_import: bool) {
    let requests = Arc::new(Mutex::new(Vec::new()));
    h.app.set_file_picker(Box::new(Picker(requests.clone())));
    if global_import {
        h.app
            .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
            .unwrap();
        h.app.invoke(Command::Import, &[], Channel::Ui).unwrap();
        h.frame(vec![]);
        h.frame(vec![]);
    }
    h.click_label("Place from file");
    assert!(!h.app.import_open);
    assert!(matches!(h.app.file_action, Some(FileAction::PlaceMesh)));
    h.until("the mesh file picker", |_| {
        !requests.lock().unwrap().is_empty()
    });
    let request = requests.lock().unwrap().last().unwrap().clone();
    assert_eq!(request.kind, file_picker::Kind::PlaceMesh);
    h.app.accept_picker_reply(file_picker::Reply {
        id: request.id,
        result: Ok(path),
    });
}

#[test]
fn compact_architecture_place_action_opens_the_mesh_file_picker() {
    let mut h = Harness::with_size(
        Document::new("Compact room layout").unwrap(),
        egui::vec2(1024., 600.),
    );
    h.click_label("Architecture");
    assert!(h.texts().iter().any(|label| label == "Landscaping"));
    choose_file(&mut h, None, false);
    assert_eq!(h.revision(), 0);
    assert!(!h.modeling());
}

fn reveal_placement_field(h: &mut Harness, caption: &str) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let pointer = egui::pos2(viewport.right() + 100., viewport.center().y);
    for _ in 0..15 {
        let out = h.render(vec![]);
        let visible = out.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.text() == caption
                    && shape.clip_rect.contains(text.pos + text.galley.size() * 0.5))
        });
        out.drop_without_applying_deltas();
        if visible {
            return;
        }
        h.frame(vec![
            egui::Event::PointerMoved(pointer),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -90.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    panic!("{caption} remained outside the placement Inspector");
}

fn await_preview(h: &mut Harness) -> Arc<Scene> {
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    ready_preview(h)
}

fn ready_preview(h: &mut Harness) -> Arc<Scene> {
    h.until("the checked mesh preview", |app| {
        let p = app.current();
        assert!(
            p.sketch.model_for_tests().error().is_none(),
            "{:?}",
            p.sketch.model_for_tests().error()
        );
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn first_mesh_id(scene: &Scene) -> EntityId {
    assert_eq!(scene.instances().len(), 1);
    scene.instances()[0].id
}

fn bounds(scene: &Scene, id: EntityId, expected: [[f64; 3]; 2]) {
    let actual = scene
        .native_instance_bounds(id)
        .expect("source-bound mesh extents");
    for (a, b) in actual
        .into_iter()
        .flatten()
        .zip(expected.into_iter().flatten())
    {
        assert!((a - b).abs() < 1e-6, "{actual:?} != {expected:?}");
    }
}

#[test]
fn architecture_places_a_transformed_3mf_then_reopens_and_moves_the_embedded_reference() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("machine.3mf");
    let geometry = MeshObject {
        name: "Machine".into(),
        vertices: vec![[0., 0., 0.], [20., 0., 0.], [0., 10., 0.], [0., 0., 30.]],
        triangles: vec![[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]],
    };
    let build = BuildItem {
        object: 0,
        rotation: [[0., -1., 0.], [1., 0., 0.], [0., 0., 1.]],
        translation_mm: [80., 40., 0.],
    };
    std::fs::write(
        &path,
        three_mf(&[geometry], &[build], LengthUnit::Centimeter).unwrap(),
    )
    .unwrap();
    let mut h = architecture();
    let original = h.app.current().session.document().clone();
    choose_file(&mut h, Some(path.clone()), false);
    h.until("mesh placement draft", |app| {
        app.current().sketch.model_active() || app.message_error
    });
    assert!(!h.app.message_error, "{}", h.app.message);
    assert!(h.texts().iter().any(|label| label == "Centimeters (cm)"));
    let source_scene = await_preview(&mut h);
    let id = first_mesh_id(&source_scene);
    bounds(&source_scene, id, [[70., 40., 0.], [80., 60., 30.]]);
    assert_eq!(h.app.current().session.document(), &original);

    h.frame(vec![]);
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let camera = sketch.camera;
    let project = |point| {
        let [x, y, _] = camera.project(point, viewport);
        egui::pos2(x, y)
    };
    let world_pivot = [75., 50., 15.];
    let pivot = project(world_pivot);
    let [_, _, depth] = camera.project(world_pivot, viewport);
    let screen_factor = if camera.perspective {
        viewport.height() / camera.scale * 2. / depth
    } else {
        1.
    };
    let x_position = |offset| project([75. + offset, 50., 15.]);
    assert!(
        viewport.contains(pivot),
        "the initial mesh gizmo is visible"
    );
    let offset = 77. / (camera.scale * screen_factor);
    let start = x_position(offset);
    let end = x_position(offset + 12.);
    assert!(viewport.contains(start) && viewport.contains(end));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let hover = h.render(vec![egui::Event::PointerMoved(start)]);
    assert_eq!(hover.platform_output.cursor_icon, egui::CursorIcon::Grab);
    hover.drop_without_applying_deltas();
    h.frame(vec![button(start, true)]);
    let p = h.app.current();
    assert!(p.sketch.model_gesture_active(), "the X handle is captured");
    assert!(!p.sketch.model_can_apply(&p.session, &p.resources));
    h.frame(vec![egui::Event::PointerMoved(end)]);
    for _ in 0..12 {
        h.frame(vec![]);
        assert!(
            !h.app.current().sketch.model_for_tests().pending(),
            "a held mesh drag uses the outline without rebuilding"
        );
    }
    h.frame(vec![button(end, false)]);
    let dragged = ready_preview(&mut h);
    bounds(&dragged, id, [[80., 40., 0.], [90., 60., 30.]]);
    assert_eq!(h.revision(), 0);

    h.type_into_field("X", "15");
    reveal_placement_field(&mut h, "Angle");
    h.type_into_field("Angle", "90");
    let preview = await_preview(&mut h);
    let placed_bounds = [[80., 45., 0.], [100., 55., 30.]];
    bounds(&preview, id, placed_bounds);
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    h.until("committed mesh scene", |app| {
        let p = app.current();
        p.session.revision() == 1 && p.scene.is_current(p.session.document().id(), 1)
    });
    bounds(h.app.current().scene.visible().unwrap(), id, placed_bounds);
    let placed = h.app.current().session.document().clone();
    assert_eq!(mesh_references(&placed).next().unwrap().name, "machine");
    assert!(
        multicad_core::symbols::definitions(&placed)
            .unwrap()
            .is_empty()
    );
    let reference = read_mesh_reference(&placed, id).unwrap();

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(placed).unwrap(),
        &mut bytes,
        FileLimits::default(),
    )
    .unwrap();
    std::fs::remove_file(path).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(
        read_mesh_reference(&reopened.document, id).unwrap(),
        reference
    );
    let mut h = Harness::new(reopened.document);
    let scene = h.app.current().scene.visible().unwrap();
    bounds(scene, id, placed_bounds);
    let ray = Ray::new([95., 53., 70.], [0., 0., -1.]).unwrap();
    let hit = scene
        .pick_face(ray)
        .expect("embedded mesh remains selectable in the viewport");
    assert_eq!(hit.instance, id);
    assert!(hit.intent.is_none());

    h.click_label("machine");
    h.app
        .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
        .unwrap();
    h.type_into_field("X", "7");
    let moved = await_preview(&mut h);
    bounds(&moved, id, [[87., 45., 0.], [107., 55., 30.]]);
    h.click_label("Apply");
    h.until("moved reference scene", |app| {
        app.current().session.revision() == 1
            && app
                .current()
                .scene
                .visible()
                .is_some_and(|scene| scene.stamp().revision == 1)
    });
    assert_eq!(
        read_mesh_reference(h.app.current().session.document(), id)
            .unwrap()
            .geometry_hash,
        reference.geometry_hash
    );
    bounds(
        h.app.current().scene.visible().unwrap(),
        id,
        [[87., 45., 0.], [107., 55., 30.]],
    );
}

#[test]
fn mesh_import_cancel_and_unreadable_or_unsupported_files_keep_history_and_stl_scale_is_editable() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("frame.stl");
    std::fs::write(&path, b"solid frame\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 2 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid frame\n").unwrap();
    let unsupported = fixture.path().join("frame.obj");
    let unreadable = fixture.path().join("unreadable.stl");
    std::fs::write(&unreadable, b"invalid STL").unwrap();
    let mut h = architecture();
    let source = h.app.current().session.document().clone();
    choose_file(&mut h, None, true);
    assert!(!h.modeling());
    for refused in [unsupported, unreadable] {
        choose_file(&mut h, Some(refused), true);
        h.until("the rejected mesh", |app| app.message_error);
        assert!(!h.modeling());
        assert_eq!(h.app.current().session.document(), &source);
        assert_eq!(h.revision(), 0);
        assert!(!h.app.current().session.can_undo());
    }
    choose_file(&mut h, Some(path.clone()), true);
    h.until("the unitless STL draft", |app| {
        app.current().sketch.model_active()
    });
    h.click_label("Millimeters (mm)");
    h.click_label("Inches (in)");
    let preview = await_preview(&mut h);
    bounds(
        &preview,
        first_mesh_id(&preview),
        [[0.; 3], [50.8, 25.4, 0.]],
    );
    h.click_label("Cancel");
    assert!(!h.modeling());
    assert_eq!(h.app.current().session.document(), &source);
    assert!(!h.app.current().session.can_undo());
    assert!(
        mesh_references(h.app.current().session.document())
            .next()
            .is_none()
    );
    choose_file(&mut h, Some(path), true);
    h.until("the reopened STL draft", |app| {
        app.current().sketch.model_active()
    });
    h.type_into_field("Pivot X", "5");
    h.click_label("Millimeters (mm)");
    h.click_label("Inches (in)");
    let preview = await_preview(&mut h);
    let id = first_mesh_id(&preview);
    h.click_label("Apply");
    h.until("the applied STL scale", |app| {
        let project = app.current();
        project.session.revision() == 1
            && project.scene.is_current(project.session.document().id(), 1)
    });
    let project = h.app.current();
    let reference = read_mesh_reference(project.session.document(), id).unwrap();
    assert_eq!(
        reference.placement[0].pivot[0],
        multicad_core::model::length(5.)
    );
    bounds(
        h.app.current().scene.visible().unwrap(),
        id,
        [[0.; 3], [50.8, 25.4, 0.]],
    );
}

#[test]
fn reference_image_picker_edit_and_trace_on_empty_model() {
    use multicad_core::model::imports::raster;
    let mut h = Harness::new(Document::new("Trace").unwrap());
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("Floor plan.png");
    {
        let mut png = png::Encoder::new(std::fs::File::create(&path).unwrap(), 2, 1);
        png.set_color(png::ColorType::Rgb);
        png.write_header()
            .unwrap()
            .write_image_data(&[40, 50, 60, 200, 150, 100])
            .unwrap();
    }
    let requests = Arc::new(Mutex::new(Vec::new()));
    h.app.set_file_picker(Box::new(Picker(requests.clone())));
    h.app.invoke(Command::Import, &[], Channel::Ui).unwrap();
    h.frame(vec![]);
    h.frame(vec![]);
    h.click_label("Reference image");
    h.until("image file picker", |_| {
        !requests.lock().unwrap().is_empty()
    });
    let request = requests.lock().unwrap().last().unwrap().clone();
    assert_eq!(request.kind, file_picker::Kind::ReferenceImage);
    h.app.accept_picker_reply(file_picker::Reply {
        id: request.id,
        result: Ok(Some(path)),
    });
    h.until("place the image", |app| app.current().sketch.image_active());
    temp.close().unwrap();
    h.click_label("XZ");
    h.click_label("Rotate");
    h.click_label("In front of model");
    h.frame(vec![]);
    let placed = h.app.current().sketch.displayed_reference().unwrap();
    assert_eq!(placed.depth, raster::Depth::Front);
    assert!((placed.frame.u[2] - 1.).abs() < 1e-8);
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    assert_eq!(h.revision(), 1);
    h.click_label("Edit reference image");
    h.click_label("XY");
    h.click_label("At model depth");
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let point = |h: &mut Harness, p| {
        let s = &h.app.current().sketch;
        let [x, y, _] = s.camera.project(p, s.viewport_rect.unwrap());
        h.click_at(egui::pos2(x, y));
    };
    point(&mut h, [15., 8., 0.]);
    h.click_label("Apply");
    assert_eq!(h.revision(), 2);
    let saved = raster::read(
        raster::images(h.app.current().session.document())
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!((saved.placement.frame.origin_mm[0] - 15.).abs() < 0.1);
    assert_eq!(saved.placement.depth, raster::Depth::Model);
    h.click_label("Sketch");
    h.until("select plane", |app| app.current().sketch.picking);
    point(&mut h, [10., 10., 0.]);
    h.until("sketch on image plane", |app| app.current().sketch.editing);
    let sketch = h.app.current().sketch.selected.unwrap();
    h.until("ready to draw", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    h.click_label("Line");
    let revision = h.revision();
    point(&mut h, [5., 4., 0.]);
    point(&mut h, [25., 4., 0.]);
    h.until("line drawn over image", |app| {
        app.current().session.revision() > revision
    });
    assert_eq!(
        h.app.current().sketch.displayed_reference(),
        Some(saved.placement)
    );
}

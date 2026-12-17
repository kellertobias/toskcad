//! The global Sketch command opens a picked datum plane in one Undo step.
use super::ui_harness::Harness;
use super::*;

fn sketches(document: &Document) -> usize {
    document
        .entities()
        .filter(|e| matches!(e.data, EntityData::Sketch { .. }))
        .count()
}

#[test]
fn global_sketch_picks_a_plane_and_opens_the_sketch() {
    let mut h = Harness::new(Document::new("Add sketch").unwrap());
    let before = h.app.current().session.document().clone();
    assert_eq!(h.app.mode, Mode::Model);
    assert_eq!(h.app.effective_ribbon_tab(), 0, "Common");
    h.click_label("Selection · Auto");
    h.click_label("Edges");
    assert!(h.texts().iter().any(|label| label == "Selection · Edges"));
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Pick · Planar surface or datum plane"),
        "{labels:?}"
    );
    assert_eq!(h.app.mode.top_level(), Mode::Model);
    assert!(!h.app.current().sketch.editing);
    assert_eq!(h.app.current().session.document(), &before, "nothing yet");
    // Look straight down and click the XY datum plane in the viewport.
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h
        .app
        .current()
        .sketch
        .viewport_rect
        .expect("viewport drawn");
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    assert!(!h.app.current().sketch.picking);
    assert_eq!(h.app.mode, Mode::Sketch);
    assert_eq!(sketches(h.app.current().session.document()), 1);
    assert_eq!(h.revision(), 1);
    h.click_label("Finish sketch");
    assert!(h.texts().iter().any(|label| label == "Selection · Edges"));
    // One transaction: a single Undo restores the document before Add Sketch.
    let session = &mut h.app.current_mut().session;
    session
        .undo(session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(session.document(), &before, "one Undo step");
    assert!(!session.can_undo());
}

#[test]
fn global_sketch_attaches_to_the_retained_plane_after_two_fillet_features() {
    use multicad_core::{
        constraint_sketch::source::Source,
        model::{self, BodyInput, EdgeTreatmentParameters, EdgeTreatmentRequest, PrimitiveRequest},
        project_file::{self, ProjectFile},
        references::{AnalyticGeometry, GeometryIntent},
    };
    use multicad_model::Compiler;

    let mut session = Session::new(Document::new("Box with two fillets").unwrap()).unwrap();
    let actor = Actor::local(Channel::Ui);
    let box_request = PrimitiveRequest::new(
        "Stock",
        model::PrimitiveParameters::Box {
            size: [30., 20., 10.].map(model::length),
            frame: Default::default(),
        },
    );
    session
        .commit(
            model::prepare_primitive(&session, 0, actor.clone(), &box_request)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let fillet =
        |session: &mut Session,
         producer,
         size,
         count,
         filter: &dyn Fn([f64; 3], [f64; 3]) -> bool| {
            let revision = session.revision();
            let native = Compiler::default()
                .compile(session.document(), revision)
                .unwrap();
            let topology = &native.snapshot().shapes[&producer].topology;
            let edges: Vec<_> = topology.elements.iter().filter(|edge| matches!(
            edge.geometry, Some(AnalyticGeometry::Line { a_mm, b_mm }) if filter(a_mm, b_mm)
        )).map(|edge| GeometryIntent::capture(topology, edge.key).unwrap()).collect();
            assert_eq!(edges.len(), count);
            let request = EdgeTreatmentRequest::new(
                BodyInput {
                    body: box_request.body,
                    producer,
                },
                EdgeTreatmentParameters {
                    size: model::length(size),
                    ..Default::default()
                },
                edges,
            );
            session
                .commit(
                    model::prepare_edge_treatment(session, revision, actor.clone(), &request)
                        .unwrap()
                        .prepared,
                )
                .unwrap();
            request.feature
        };
    let rounded = fillet(&mut session, box_request.feature, 3., 4, &|a, b| {
        (a[2] - b[2]).abs() > 1. && a[..2] == b[..2]
    });
    let rim = fillet(&mut session, rounded, 1., 1, &|a, b| {
        [a, b]
            .iter()
            .all(|p| p[1].abs() < 1e-8 && (p[2] - 10.).abs() < 1e-8)
    });
    let mut h = Harness::new(session.document().clone());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let aim = |h: &mut Harness, point: [f32; 3], yaw, pitch| {
        let camera = &mut h.app.current_mut().sketch.camera;
        camera.target = point;
        camera.yaw = yaw;
        camera.pitch = pitch;
        camera.roll = 0.;
        h.frame(vec![]);
        h.app.current().sketch.viewport_rect.unwrap().center()
    };
    let corner = 3. - 3. * std::f32::consts::FRAC_1_SQRT_2;
    let pos = aim(
        &mut h,
        [corner, corner, 5.],
        -3. * std::f32::consts::FRAC_PI_4,
        0.,
    );
    h.click_at(pos);
    assert!(h.app.current().sketch.picking);
    let message = h.app.current().sketch.status_message();
    assert!(message.contains("curved surfaces"), "{message}");
    assert_eq!(sketches(h.app.current().session.document()), 0);

    let pos = aim(&mut h, [15., 10., 10.], 0., std::f32::consts::FRAC_PI_2);
    let project = h.app.current();
    let scene = project.scene.visible().unwrap();
    let ray = project
        .sketch
        .camera
        .ray(pos, project.sketch.viewport_rect.unwrap())
        .unwrap();
    let hit = scene.pick_face(ray).unwrap();
    assert_eq!(hit.geometry, rim);
    let topology = scene.geometry_snapshot(rim).unwrap();
    let face = topology.elements.iter().find(|e| e.key == hit.key).unwrap();
    assert!(
        face.frames.len() > 1,
        "the native fixture must reproduce the original refusal"
    );
    assert!(matches!(
        face.geometry,
        Some(AnalyticGeometry::Plane { .. })
    ));
    let origins = face
        .frames
        .iter()
        .map(|anchor| anchor.origin.clone())
        .collect::<Vec<_>>();
    h.click_at(pos);
    h.until("the sketch on the twice-filleted box", |app| {
        app.current().sketch.editing
    });
    let project = h.app.current_mut();
    let document = project.session.document();
    let id = document
        .entities()
        .find_map(|entity| matches!(entity.data, EntityData::Sketch { .. }).then_some(entity.id))
        .unwrap();
    let inspect = |document: &Document, revision| {
        let report = Compiler::default()
            .sketch_reference_report(document, revision, id, None)
            .unwrap();
        Source::read_for_evaluation(document, id, revision, Some(&report)).unwrap()
    };
    let (_, frame, plane) = inspect(document, project.session.revision());
    assert_eq!(frame.n, [0., 0., 1.]);
    assert!((frame.origin[2] - 10.).abs() < 1e-8);
    let EntityData::Plane {
        anchor: Some(link), ..
    } = &document.get(plane).unwrap().data
    else {
        panic!("the plane must have a persistent face attachment");
    };
    assert_eq!(link.target, rim);
    assert!(
        origins.contains(
            &link
                .geometry
                .as_ref()
                .unwrap()
                .attachment
                .as_ref()
                .unwrap()
                .anchor
        )
    );
    project
        .sketch
        .add(
            &mut project.session,
            crate::sketch_editor::DrawTool::Line,
            frame.coordinates([10., 8., 10.]),
            frame.coordinates([14., 11., 10.]),
            Channel::Ui,
        )
        .unwrap();
    let document = project.session.document();
    let (source, _, _) = inspect(document, project.session.revision());
    assert_eq!(source.sketch.curves.len(), 1);
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let (reopened_source, reopened_frame, reopened_plane) = inspect(&reopened.project.document, 0);
    assert_eq!(reopened_source, source);
    assert_eq!(reopened_frame, frame);
    assert_eq!(reopened_plane, plane);
}

#[test]
fn empty_model_uses_the_global_sketch_action_without_duplicates() {
    let registry = crate::registry::Registry::default();
    let common = &registry.workspace(Mode::Model).tabs[0];
    assert_eq!(common.title, "Common");
    let tool = registry.tool("new-sketch").unwrap();
    assert!(!common.tools.contains(&tool.id));
    let mut h = Harness::new(Document::new("Shared").unwrap());
    assert_eq!(tool.action, Command::NewSketch);
    assert!(h.app.enabled(Command::NewSketch));
    assert_eq!(
        h.texts().iter().filter(|label| *label == "Sketch").count(),
        1
    );
    assert!(
        !h.texts()
            .iter()
            .any(|label| matches!(label.as_str(), "Add Sketch" | "Start a sketch"))
    );
}

/// With no draw tool active, the sketch canvas keeps the ordinary arrow
/// pointer everywhere: over empty space, over a line and at its endpoint.
#[test]
fn sketch_canvas_keeps_the_arrow_pointer_without_a_tool() {
    let mut h = Harness::new(Document::new("Cursor").unwrap());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    h.click_label("Line");
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let camera = h.app.current().sketch.camera;
    let frame = multicad_core::sketch::Datum::Xy.frame();
    let screen = |x: f64, y: f64| {
        let q = camera.project(frame.point([x, y]).map(|v| v as f32), rect);
        egui::pos2(q[0], q[1])
    };
    h.click_at(screen(0., 0.));
    h.click_at(screen(40., 0.));
    h.key(egui::Key::Escape);
    assert_eq!(h.app.current().sketch.tool, None);
    let mut points = vec![screen(20., 0.), screen(40., 0.), screen(20., 20.)];
    for fx in [0.1, 0.5, 0.9] {
        for fy in [0.1, 0.5, 0.9] {
            points.push(rect.lerp_inside(egui::vec2(fx, fy)));
        }
    }
    for at in points {
        let out = h.render(vec![egui::Event::PointerMoved(at)]);
        assert_eq!(
            out.platform_output.cursor_icon,
            egui::CursorIcon::Default,
            "{at:?}"
        );
        out.drop_without_applying_deltas();
    }
}

/// CAD-456: Trim in the real window. A click on a crossed line removes the
/// span in one commit, Trim stays open, and Cmd/Ctrl+Z undoes it.
#[test]
fn trim_click_commits_once_and_the_undo_shortcut_restores_the_line() {
    let mut h = Harness::new(Document::new("Trim").unwrap());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    let camera = &mut h.app.current_mut().sketch.camera;
    camera.target = [0.; 3];
    camera.yaw = 0.;
    camera.pitch = std::f32::consts::FRAC_PI_2;
    camera.roll = 0.;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([10., 10., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the new sketch", |app| app.current().sketch.editing);
    for (a, b) in [
        ([-30., 0.], [30., 0.]),
        ([-10., -20.], [-10., 20.]),
        ([10., -20.], [10., 20.]),
    ] {
        let project = h.app.current_mut();
        project
            .sketch
            .add(
                &mut project.session,
                crate::sketch_editor::DrawTool::Line,
                a,
                b,
                Channel::Ui,
            )
            .unwrap();
    }
    h.frame(vec![]);
    h.app
        .invoke(
            Command::SketchOperation(crate::sketch_operations::OperationTool::Trim),
            &[],
            Channel::Ui,
        )
        .unwrap();
    let ready = |app: &Application| {
        let project = app.current();
        project.sketch.quick_trim_ready(&project.session)
    };
    h.until("quick trim", ready);
    // The active tool owns the Inspector: only its settings are shown.
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "Done"), "{texts:?}");
    for unrelated in ["External references", "Delete selected element"] {
        assert!(
            !texts.iter().any(|t| t == unrelated),
            "{unrelated}: {texts:?}"
        );
    }
    assert!(
        !texts.iter().any(|t| t.starts_with("Profiles ·")),
        "{texts:?}"
    );
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let p = h.app.current().sketch.camera.project([0., 0., 0.], rect);
    h.click_at(egui::pos2(p[0], p[1]));
    h.until("the trim", |app| {
        app.current().session.revision() == revision + 1
    });
    assert_ne!(h.app.current().session.document(), &before);
    h.until("quick trim again", ready);
    for pressed in [true, false] {
        h.frame(vec![egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        }]);
    }
    h.until("the undo", |app| {
        app.current().session.document() == &before
    });
}

#[test]
fn spatial_pointer_uses_the_offset_once_then_follows_the_previous_point() {
    use multicad_core::model::spatial;
    let mut h = Harness::new(Document::new("Free placement").unwrap());
    h.click_label("Sketch");
    h.click_label("3D Sketch");
    h.type_into_field("Depth offset (mm)", "25");
    let view = &h.app.current().sketch;
    let normal = view.camera.basis()[2].map(f64::from);
    let center = view.viewport_rect.unwrap().center();
    h.click_at(center + egui::vec2(40., 35.));
    h.click_at(center + egui::vec2(110., -40.));
    h.click_label("Apply");
    let doc = h.app.current().session.document();
    let entity = doc
        .entities()
        .find(|e| spatial::is_sketch(&e.data))
        .unwrap();
    let path = spatial::read(doc, entity.id).unwrap();
    for p in [path.start, path.end()] {
        let depth: f64 = p.into_iter().zip(normal).map(|(x, n)| x * n).sum();
        assert!((depth - 25.).abs() < 1e-4, "{depth}");
    }
}

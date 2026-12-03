use super::ui_harness::Harness;
use super::*;
use crate::{
    camera::Camera,
    viewport::{Ray, Scene, SceneScope},
};
use multicad_core::model::{self, GearFamily};

fn document_with_context() -> (Document, EntityId) {
    let mut session = Session::new(Document::new("Gear placement").unwrap()).unwrap();
    let reference = model::PrimitiveRequest::new(
        "Reference block",
        model::PrimitiveParameters::Box {
            size: [10.; 3].map(model::length),
            frame: model::PrimitiveFrame {
                origin: [-120., -75., 0.].map(model::length),
                ..Default::default()
            },
        },
    );
    let prepared = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &reference)
        .unwrap()
        .prepared;
    session.commit(prepared).unwrap();
    (session.document().clone(), reference.body)
}

fn gear_preview_ready(app: &Application) -> bool {
    let p = app.current();
    p.sketch.model_can_apply(&p.session, &p.resources)
}

fn checked_gear_preview(h: &mut Harness) -> std::sync::Arc<Scene> {
    h.until("the checked native gear preview", |app| {
        gear_preview_ready(app) || app.current().sketch.model_for_tests().error().is_some()
    });
    let p = h.app.current();
    let tool = p.sketch.model_for_tests();
    assert!(
        gear_preview_ready(&h.app),
        "gear preview failed: {:?}",
        tool.error()
    );
    tool.display_scene(&p.session, &p.resources).unwrap()
}

enum PoseHandle {
    MoveX,
    RotateY,
}

fn stage_gear_pose(h: &mut Harness, handle: PoseHandle, value: &str) {
    use egui::{Color32, epaint::ColorMode};

    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    h.frame(vec![egui::Event::PointerGone]);
    let out = h.render(vec![]);
    let (label, at) = match handle {
        PoseHandle::MoveX => {
            let [start, end] = out
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::LineSegment { points, stroke }
                        if points[0].distance(points[1]) > 25.
                            && stroke.color == Color32::from_rgb(194, 55, 61)
                            && viewport.contains(points[0]) =>
                    {
                        Some(*points)
                    }
                    _ => None,
                })
                .expect("the red Move X shaft in the gear viewport");
            ("Exact Move X", start.lerp(end, 0.9))
        }
        PoseHandle::RotateY => {
            let ring = out
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Path(path)
                        if path.points.len() > 40
                            && !path.closed
                            && matches!(path.stroke.color, ColorMode::Solid(color)
                                if color == Color32::from_rgb(39, 146, 88)) =>
                    {
                        Some(&path.points)
                    }
                    _ => None,
                })
                .expect("the green Rotate Y ring in the gear viewport");
            ("Exact Rotate Y", ring[(ring.len() - 1) / 8])
        }
    };
    out.drop_without_applying_deltas();
    assert!(viewport.contains(at));
    h.click_at(at);
    h.type_into_field(label, value);
    h.click_label("Stage");
}

fn near_point(actual: [f64; 3], expected: [f64; 3]) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-5),
        "expected {expected:?}, found {actual:?}"
    );
}

fn native_gear_bounds(scene: &Scene, gear: EntityId, expected: [[f64; 3]; 2]) {
    let actual = scene
        .native_instance_bounds(gear)
        .expect("native gear bounds");
    for (a, b) in actual.into_iter().zip(expected) {
        near_point(a, b);
    }
}

#[test]
fn gear_viewport_exact_placement_rechecks_a_helical_gear_before_apply() {
    let (before, reference) = document_with_context();
    let mut h = Harness::new(before.clone());
    h.click_label("Mechanical");
    h.click_label("Gear");
    h.click_label("Spur");
    h.click_label("Helical");
    h.type_into_field("Module", "2.5");
    h.type_into_field("Face width", "12");
    let mut camera = Camera {
        target: [45., 0., 0.],
        scale: 1.8,
        ..Default::default()
    };
    camera.look_from([0., 1., 0.]);
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);

    let initial = checked_gear_preview(&mut h);
    let gear = initial
        .instances()
        .iter()
        .find(|instance| instance.id != reference)
        .unwrap();
    let part = gear.id;
    assert_eq!(initial.instances().len(), 2);
    assert_eq!(
        initial.native_instance_bounds(reference),
        Some([[-120., -75., 0.], [-110., -65., 10.]])
    );
    let [[xmin, ymin, zmin], [xmax, ymax, zmax]] = initial.native_instance_bounds(part).unwrap();
    assert!(
        (zmax - zmin - 12.).abs() < 1e-5,
        "the checked native gear is 12 mm thick"
    );
    let original_producer = initial.source_producer(part).unwrap();
    assert_eq!(h.app.current().session.document(), &before);

    stage_gear_pose(&mut h, PoseHandle::MoveX, "60");
    // The Stage release updates the presentation after this frame's native
    // poll. No subsequent frame has accepted the new native result here.
    let p = h.app.current();
    let interim = p
        .sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap();
    assert_eq!(interim.scope(), &SceneScope::Presentation);
    assert!(interim.native_instance_bounds(part).is_none());
    assert!(interim.model_evaluation().is_none());
    assert!(!gear_preview_ready(&h.app));
    assert!(!h.app.enabled(Command::Apply));
    let shown = interim
        .instances()
        .iter()
        .find(|instance| instance.id == part)
        .unwrap();
    near_point(
        shown.transform.point([0.; 3]),
        gear.transform.point([60., 0., 0.]),
    );
    assert!(
        interim
            .instances()
            .iter()
            .any(|instance| instance.id == reference)
    );
    assert_eq!(h.app.current().session.document(), &before);

    let translated = checked_gear_preview(&mut h);
    native_gear_bounds(
        &translated,
        part,
        [[xmin + 60., ymin, zmin], [xmax + 60., ymax, zmax]],
    );
    stage_gear_pose(&mut h, PoseHandle::RotateY, "90");
    let rotated = checked_gear_preview(&mut h);
    let expected = [[60. + zmin, ymin, -xmax], [60. + zmax, ymax, -xmin]];
    native_gear_bounds(&rotated, part, expected);
    let assert_rotated_bore = |scene: &Scene| {
        let axial = |z| Ray::new([150., 0., z], [-1., 0., 0.]).unwrap();
        assert!(
            scene.pick_face(axial(0.)).is_none(),
            "the bore follows the rotated axis"
        );
        let hit = scene
            .pick_face(axial(-10.))
            .expect("the tip face beside the bore");
        assert_eq!(hit.instance, part);
        near_point(hit.point_mm, [expected[1][0], 0., -10.]);
    };
    assert_rotated_bore(&rotated);
    assert_eq!(h.app.current().session.document(), &before);
    assert_eq!(rotated.source_producer(part), Some(original_producer));

    let revision = h.revision();
    h.click_label("Apply");
    h.until(
        "one applied Gear transaction with current native geometry",
        |app| {
            let p = app.current();
            p.session.revision() == revision + 1
                && !p.sketch.model_active()
                && p.scene
                    .is_current(p.session.document().id(), p.session.revision())
        },
    );
    let p = h.app.current();
    let applied = p.scene.visible().unwrap();
    assert_eq!(
        applied.native_instance_bounds(part),
        rotated.native_instance_bounds(part)
    );
    assert_eq!(applied.source_producer(part), Some(original_producer));
    assert_rotated_bore(applied);
    let document = p.session.document();
    assert_eq!(document.get(reference), before.get(reference));
    let gear = model::read_gear(document, original_producer).unwrap();
    assert_eq!(gear.output.body, part);
    assert_eq!(gear.parameters.family, GearFamily::Helical);
    assert_eq!(gear.parameters.module, model::length(2.5));
    assert_eq!(gear.parameters.face_width, model::length(12.));
    let saved = gear
        .parameters
        .frame
        .resolve(p.session.parameters())
        .unwrap();
    near_point(saved.origin, [60., 0., 0.]);
    near_point(saved.u, [0., 0., -1.]);
    near_point(saved.v, [0., 1., 0.]);
    near_point(saved.n, [1., 0., 0.]);
}

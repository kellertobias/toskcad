//! The visible Move / Copy gizmo frame controls native translation and rotation.
use super::{ui_harness::Harness, *};
use crate::{camera::Camera, viewport::Scene};
use egui::{Color32, Event, PointerButton, Pos2, epaint::ColorMode};
use multicad_core::model::{self, length};
use multicad_precision::PortableMath as _;
use std::{collections::BTreeSet, sync::Arc};

const X_HANDLE: Color32 = Color32::from_rgb(194, 55, 61);
const WORLD: Basis = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
const TARGET_DEGREES: f64 = 27.;
const REFERENCE_DEGREES: f64 = -38.;
const CUSTOM_X_DEGREES: f64 = 20.;
const CUSTOM_Z_DEGREES: f64 = 67.;
type Point = [f64; 3];
type Basis = [Point; 3];

fn rotated_basis(x_degrees: f64, z_degrees: f64) -> Basis {
    let (sx, cx) = x_degrees.to_radians().portable_sin_cos();
    let (sz, cz) = z_degrees.to_radians().portable_sin_cos();
    [
        [cz, sz, 0.],
        [-sz * cx, cz * cx, sx],
        [sz * sx, -cz * sx, cx],
    ]
}

fn objects() -> (Document, EntityId, EntityId) {
    let mut session = Session::new(Document::new("Gizmo coordinate frames").unwrap()).unwrap();
    let [target, reference] = [
        ("Move this box", [-62., -30., 0.], TARGET_DEGREES),
        ("Reference box", [42., 15., 0.], REFERENCE_DEGREES),
    ]
    .map(|(name, origin, degrees)| {
        let [u, v, _] = rotated_basis(0., degrees);
        let primitive = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: [36., 19., 14.].map(length),
                frame: model::PrimitiveFrame {
                    origin: origin.map(length),
                    u,
                    v,
                },
            },
        );
        let prepared = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &primitive,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        primitive.body
    });
    (session.document().clone(), target, reference)
}

fn move_window(source: &Document) -> Harness {
    let mut h = Harness::with_size(source.clone(), egui::vec2(1440., 960.));
    h.ctx.all_styles_mut(|style| {
        style.animation_time = 0.;
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    h.click_label("Common");
    h.click_label("Move this box");
    h.click_label("Move / Copy");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW + 0.16,
        pitch: 1.28,
        scale: 4.,
        target: [5., 5., 7.],
        ..Camera::default()
    };
    h.frame(vec![]);
    h
}

fn coordinates_menu(h: &mut Harness) {
    let output = h.render(vec![]);
    let label = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label())
        .find(|label| label.starts_with("Transform gizmo · "))
        .map(str::to_owned);
    output.drop_without_applying_deltas();
    h.right_click_label(&label.expect("the viewport transform coordinates control"));
}

fn choose_coordinates(h: &mut Harness, mode: &str) {
    coordinates_menu(h);
    h.click_label(mode);
    h.frame(vec![]);
}

fn assert_coordinate_badge(h: &mut Harness, badge: &str, description: &str) {
    let expected = format!("Transform gizmo · {description} · right-click to choose axes");
    let output = h.render(vec![]);
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(_, node)| node.label() == Some(expected.as_str()))
        .and_then(|(_, node)| node.bounds())
        .unwrap_or_else(|| panic!("missing gizmo button named {expected}"));
    let rect = egui::Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    );
    assert!(
        output.shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(glyph) if glyph.galley.text() == badge
                && rect.contains(glyph.visual_bounding_rect().center())
        )),
        "the gizmo control should paint {badge}"
    );
    output.drop_without_applying_deltas();
    // egui deliberately suppresses hover text just after a click.
    h.frame(vec![Event::PointerGone]);
    for _ in 0..8 {
        h.frame(vec![]);
    }
    h.frame(vec![Event::PointerMoved(rect.center())]);
    assert!(
        h.texts().contains(&expected),
        "the gizmo tooltip should say {expected}"
    );
    h.frame(vec![Event::PointerGone]);
}

fn set_custom(h: &mut Harness) {
    choose_coordinates(h, "Custom…");
    h.type_into_field("X angle", &CUSTOM_X_DEGREES.to_string());
    h.type_into_field("Z angle", &CUSTOM_Z_DEGREES.to_string());
    h.click_label("Set orientation");
    h.frame(vec![]);
}

fn project(h: &Harness, point: Point) -> Pos2 {
    let sketch = &h.app.current().sketch;
    let [x, y, _] = sketch
        .camera
        .project(point.map(|v| v as f32), sketch.viewport_rect.unwrap());
    egui::pos2(x, y)
}

fn center(scene: &Scene, id: EntityId) -> Point {
    let [low, high] = scene.native_instance_bounds(id).unwrap();
    std::array::from_fn(|i| (low[i] + high[i]) * 0.5)
}

fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}

fn scale(a: Point, factor: f64) -> Point {
    a.map(|value| value * factor)
}

fn assert_point(actual: Point, expected: Point) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 1e-6),
        "expected {expected:?}; found {actual:?}"
    );
}

fn positive_x_shaft(h: &mut Harness) -> [Pos2; 2] {
    h.frame(vec![Event::PointerGone]);
    let output = h.render(vec![]);
    let shaft = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::LineSegment { points, stroke }
            if stroke.color == X_HANDLE && points[0].distance(points[1]) > 25. =>
        {
            Some(*points)
        }
        _ => None,
    });
    output.drop_without_applying_deltas();
    shaft.expect("the painted red X translation arrow")
}

fn x_ring(h: &mut Harness) -> Vec<Pos2> {
    h.frame(vec![Event::PointerGone]);
    let output = h.render(vec![]);
    let ring = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Path(path)
            if !path.closed
                && path.points.len() >= 33
                && matches!(path.stroke.color, ColorMode::Solid(color) if color == X_HANDLE) =>
        {
            Some(path.points.clone())
        }
        _ => None,
    });
    output.drop_without_applying_deltas();
    ring.expect("the painted red X rotation ring")
}

fn assert_screen_axis(origin: Pos2, tip: Pos2, expected: egui::Vec2) {
    let direction = (tip - origin).normalized();
    assert!(
        direction.dot(expected.normalized()) > 0.99999,
        "painted direction {direction:?}, expected {expected:?}"
    );
}

fn assert_x_shaft(h: &mut Harness, pivot: Point, axis: Point) -> [Pos2; 2] {
    let [origin, tip] = positive_x_shaft(h);
    let center = project(h, pivot);
    assert!(origin.distance(center) < 0.025, "gizmo pivot moved");
    assert_screen_axis(origin, tip, project(h, add(pivot, axis)) - center);
    [origin, tip]
}

fn assert_xy_plane(h: &mut Harness, pivot: Point, frame: Basis) {
    h.frame(vec![Event::PointerGone]);
    let output = h.render(vec![]);
    let corners = output.shapes.iter().find_map(|shape| match &shape.shape {
        egui::Shape::Path(path)
            if path.closed
                && path.points.len() == 4
                && matches!(path.stroke.color, ColorMode::Solid(color)
                    if color == Color32::from_rgb(52, 112, 211)) =>
        {
            <[Pos2; 4]>::try_from(path.points.as_slice()).ok()
        }
        _ => None,
    });
    output.drop_without_applying_deltas();
    let [start, along_x, _, along_y] = corners.expect("the painted blue XY plane handle");
    let center = project(h, pivot);
    assert_screen_axis(start, along_x, project(h, add(pivot, frame[0])) - center);
    assert_screen_axis(start, along_y, project(h, add(pivot, frame[1])) - center);
}

fn drag(h: &mut Harness, points: &[Pos2]) {
    let first = *points.first().unwrap();
    let last = *points.last().unwrap();
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    assert!(points.iter().all(|&point| viewport.contains(point)));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(first)]);
    h.frame(vec![button(first, true)]);
    for &point in &points[1..] {
        h.frame(vec![Event::PointerMoved(point)]);
    }
    h.frame(vec![button(last, false)]);
}

fn checked(h: &mut Harness) -> Arc<Scene> {
    h.until("the checked native Move / Copy", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn apply(h: &mut Harness) -> Arc<Scene> {
    let revision = h.revision() + 1;
    h.click_label("Apply");
    h.until("the applied native Move / Copy", |app| {
        let p = app.current();
        p.session.revision() == revision && p.scene.is_current(p.session.document().id(), revision)
    });
    h.app.current().scene.visible().unwrap().clone()
}

fn current_scene(h: &Harness) -> Arc<Scene> {
    h.app.current().scene.visible().unwrap().clone()
}

fn saved_transform(h: &Harness, scene: &Scene, target: EntityId) -> model::RigidPose {
    let p = h.app.current();
    let producer = scene.source_producer(target).unwrap();
    model::read_transform(p.session.document(), producer)
        .unwrap()
        .parameters
        .resolve(p.session.parameters())
        .unwrap()
}

fn translate_x(h: &mut Harness, pivot: Point, axis: Point) -> Point {
    let [origin, tip] = assert_x_shaft(h, pivot, axis);
    let start = origin.lerp(tip, 0.95);
    let delta = scale(axis, 40.);
    let screen = project(h, add(pivot, delta)) - project(h, pivot);
    let points = (0..=4)
        .map(|i| start + screen * (i as f32 / 4.))
        .collect::<Vec<_>>();
    drag(h, &points);
    delta
}

fn verify_translation(h: &mut Harness, target: EntityId, reference: EntityId, axis: Point) {
    let source = h.app.current().session.document().clone();
    let initial = current_scene(h);
    let pivot = center(&initial, target);
    let delta = translate_x(h, pivot, axis);
    let candidate = checked(h);
    assert_eq!(h.app.current().session.document(), &source);
    let committed = apply(h);
    let bounds = initial
        .native_instance_bounds(target)
        .unwrap()
        .map(|p| add(p, delta));
    for (a, b) in candidate
        .native_instance_bounds(target)
        .unwrap()
        .into_iter()
        .zip(bounds)
    {
        assert_point(a, b);
    }
    assert_eq!(
        candidate.native_instance_bounds(target),
        committed.native_instance_bounds(target)
    );
    assert_eq!(
        initial.native_instance_bounds(reference),
        committed.native_instance_bounds(reference)
    );
    let pose = saved_transform(h, &committed, target);
    assert_eq!(pose.rotation, WORLD);
    assert_point(pose.translation_mm, delta);
    assert_eq!(
        source.get(reference),
        h.app.current().session.document().get(reference)
    );
}

fn verify_rotation(h: &mut Harness, target: EntityId, reference: EntityId, basis: Basis) {
    let source = h.app.current().session.document().clone();
    let initial = current_scene(h);
    let pivot = center(&initial, target);
    // Looking along the tested axis separates its ring from the other handles.
    h.app.current_mut().sketch.camera.target = pivot.map(|value| value as f32);
    h.app
        .current_mut()
        .sketch
        .camera
        .look_from(basis[0].map(|value| value as f32));
    h.frame(vec![]);
    let ring = x_ring(h);
    let steps = ring.len() - 1;
    let center = project(h, pivot);
    assert!(ring[0].lerp(ring[steps / 2], 0.5).distance(center) < 0.025);
    assert_screen_axis(center, ring[0], project(h, add(pivot, basis[1])) - center);
    assert_screen_axis(
        center,
        ring[steps / 4],
        project(h, add(pivot, basis[2])) - center,
    );
    drag(h, &ring[steps / 8..=3 * steps / 8]);
    let candidate = checked(h);
    assert_eq!(h.app.current().session.document(), &source);
    let committed = apply(h);
    assert_eq!(
        candidate.native_instance_bounds(target),
        committed.native_instance_bounds(target)
    );
    assert_eq!(
        initial.native_instance_bounds(reference),
        committed.native_instance_bounds(reference)
    );
    let pose = saved_transform(h, &committed, target);
    assert_point(pose.point(pivot), pivot);
    assert_point(pose.vector(basis[0]), basis[0]);
    assert_point(pose.vector(basis[1]), basis[2]);
    assert_point(pose.vector(basis[2]), scale(basis[1], -1.));
    assert_eq!(
        source.get(reference),
        h.app.current().session.document().get(reference)
    );
}

#[test]
fn world_and_object_gizmos_switch_and_drag_in_each_frame() {
    let (source, target, reference) = objects();
    let object = rotated_basis(0., TARGET_DEGREES);
    for (mode, basis) in [("World", WORLD), ("Object", object)] {
        let mut h = move_window(&source);
        let pivot = center(&current_scene(&h), target);
        assert_coordinate_badge(&mut h, "W", "World coordinates");
        let world_shaft = assert_x_shaft(&mut h, pivot, WORLD[0]);
        choose_coordinates(&mut h, "Object");
        assert_coordinate_badge(&mut h, "O", "Object coordinates");
        let object_shaft = assert_x_shaft(&mut h, pivot, object[0]);
        assert!(world_shaft[1].distance(object_shaft[1]) > 15.);
        choose_coordinates(&mut h, mode);
        assert_xy_plane(&mut h, pivot, basis);
        assert_eq!(h.app.current().session.document(), &source);
        assert_eq!(h.revision(), 0);
        verify_translation(&mut h, target, reference, basis[0]);

        let mut h = move_window(&source);
        choose_coordinates(&mut h, mode);
        verify_rotation(&mut h, target, reference, basis);
    }
}

#[test]
fn custom_gizmo_orientation_changes_both_handles_without_editing_the_model() {
    let (source, target, reference) = objects();
    let custom = rotated_basis(CUSTOM_X_DEGREES, CUSTOM_Z_DEGREES);
    let mut h = move_window(&source);
    let before = current_scene(&h);
    let pivot = center(&before, target);
    let world_shaft = assert_x_shaft(&mut h, pivot, WORLD[0]);
    choose_coordinates(&mut h, "Object");
    let object_shaft = assert_x_shaft(&mut h, pivot, rotated_basis(0., TARGET_DEGREES)[0]);
    set_custom(&mut h);
    assert_coordinate_badge(&mut h, "C", "Custom coordinates");
    let custom_shaft = assert_x_shaft(&mut h, pivot, custom[0]);
    assert_xy_plane(&mut h, pivot, custom);
    assert!(custom_shaft[1].distance(world_shaft[1]) > 15.);
    assert!(custom_shaft[1].distance(object_shaft[1]) > 15.);
    assert_eq!(h.app.current().session.document(), &source);
    assert_eq!(h.revision(), 0);
    assert_eq!(
        current_scene(&h).native_instance_bounds(target),
        before.native_instance_bounds(target)
    );
    verify_translation(&mut h, target, reference, custom[0]);

    let mut h = move_window(&source);
    set_custom(&mut h);
    assert_eq!(h.revision(), 0);
    verify_rotation(&mut h, target, reference, custom);
}

#[test]
fn reference_pick_uses_the_second_objects_axes_without_retargeting() {
    let (source, target, reference) = objects();
    let mut h = move_window(&source);
    let before = current_scene(&h);
    let pivot = center(&before, target);
    let expected = rotated_basis(0., REFERENCE_DEGREES);
    choose_coordinates(&mut h, "Object");
    choose_coordinates(&mut h, "Align gizmo to object");
    h.click_at(project(&h, pivot));
    assert!(h.app.current().sketch.gizmo_reference_picking());
    h.click_at(project(&h, center(&before, reference)));
    h.frame(vec![]);
    assert_coordinate_badge(
        &mut h,
        "C",
        "Custom coordinates · Reference object Reference box",
    );
    let reference_shaft = assert_x_shaft(&mut h, pivot, expected[0]);
    assert_eq!(h.app.current().session.document(), &source);
    assert_eq!(h.revision(), 0);

    choose_coordinates(&mut h, "Align gizmo to object");
    h.key(egui::Key::Escape);
    h.frame(vec![]);
    assert_eq!(assert_x_shaft(&mut h, pivot, expected[0]), reference_shaft);
    assert_eq!(
        h.app.current().sketch.model_for_tests().placement_targets(),
        Some(&BTreeSet::from([target]))
    );
    assert_eq!(h.app.current().session.document(), &source);
    verify_translation(&mut h, target, reference, expected[0]);
}

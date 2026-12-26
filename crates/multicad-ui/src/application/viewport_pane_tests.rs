//! Full application replays for the shared model, linked reference views, and perspective.
use super::{ui_harness::Harness, *};
use crate::{
    camera::Camera,
    viewport::{PickFilter, Scene},
};
use multicad_core::model::{self, PrimitiveParameters, PrimitiveRequest};

fn stock_parts() -> (Document, [EntityId; 2]) {
    stock_parts_at([72., 39., 0.])
}

fn stock_parts_at(far: [f64; 3]) -> (Document, [EntityId; 2]) {
    let mut session = Session::new(Document::new("Viewport pane stock").unwrap()).unwrap();
    let parts = [("Near stock", [0., 0., 0.]), ("Far stock", far)].map(|(name, origin)| {
        let part = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: [30., 20., 10.].map(model::length),
                frame: model::PrimitiveFrame {
                    origin: origin.map(model::length),
                    ..Default::default()
                },
            },
        );
        let prepared = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &part,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        part.body
    });
    (session.document().clone(), parts)
}

fn choose_layout(h: &mut Harness, name: &str, count: usize) -> Vec<(Camera, egui::Rect)> {
    let labels = h.texts();
    assert!(labels.iter().all(|text| text != "Viewport layout"));
    h.click_label("Viewport settings");
    let labels = h.texts();
    for label in ["Viewport layout", "Single view", "Multi-view", "XY grid"] {
        assert!(labels.iter().any(|text| text == label), "missing {label}");
    }
    for label in ["Two views", "Three views", "Four views"] {
        assert!(
            labels.iter().all(|text| text != label),
            "unexpected {label}"
        );
    }
    h.click_label(name);
    h.frame(vec![]);
    let views = h.app.current().sketch.viewport_panes_for_tests();
    assert_eq!(views.len(), count, "layout {name}");
    for (index, (_, rect)) in views.iter().enumerate() {
        assert!(rect.is_finite() && rect.width() > 80. && rect.height() > 80.);
        for (_, sibling) in &views[..index] {
            let overlap = rect.intersect(*sibling);
            assert!(overlap.width() <= 0. || overlap.height() <= 0.);
        }
    }
    views
}

fn orthographic_index(views: &[(Camera, egui::Rect)], axis: usize) -> usize {
    let matching = views
        .iter()
        .enumerate()
        .filter_map(|(i, (camera, _))| {
            (!camera.perspective && camera.basis()[2][axis].abs() > 0.99999).then_some(i)
        })
        .collect::<Vec<_>>();
    let [index] = matching.as_slice() else {
        panic!("expected one reference view along axis {axis} in {views:?}");
    };
    *index
}

fn in_pane(view: (Camera, egui::Rect), world: [f32; 3]) -> egui::Pos2 {
    let (camera, rect) = view;
    let [x, y, _] = camera.project(world, rect);
    let position = egui::pos2(x, y);
    assert!(
        rect.shrink(4.).contains(position),
        "{world:?} fell outside {rect:?}"
    );
    position
}

fn assert_scene_callbacks(h: &mut Harness) {
    let views = h.app.current().sketch.viewport_panes_for_tests();
    let output = h.render(vec![]);
    for (_, rect) in views {
        assert!(
            output.shapes.iter().any(|clipped| matches!(&clipped.shape,
            egui::Shape::Callback(callback) if callback.rect == rect)),
            "native scene callback missing for {rect:?}"
        );
    }
    output.drop_without_applying_deltas();
}

fn drag_camera(h: &mut Harness, button: egui::PointerButton, path: &[egui::Pos2]) {
    let pointer_button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Default::default(),
    };
    let start = path[0];
    h.frame(vec![
        egui::Event::PointerMoved(start),
        pointer_button(start, true),
    ]);
    for &pos in &path[1..] {
        h.frame(vec![egui::Event::PointerMoved(pos)]);
    }
    h.frame(vec![pointer_button(*path.last().unwrap(), false)]);
    h.frame(vec![]);
}

fn assert_orbit_pivot(before: Camera, after: Camera, rect: egui::Rect, point: [f32; 3]) {
    assert_ne!(before.basis(), after.basis());
    assert_eq!(before.scale, after.scale);
    let start = before.project(point, rect);
    let end = after.project(point, rect);
    for (a, b) in start.into_iter().zip(end) {
        assert!(
            (a - b).abs() < 0.01,
            "pivot {point:?} moved from {start:?} to {end:?}"
        );
    }
}

#[test]
fn right_drag_locks_the_pressed_surface_then_a_miss_uses_the_world_origin() {
    for perspective in [false, true] {
        let (document, [near, far]) = stock_parts();
        let mut h = Harness::new(document);
        let view = h.app.current().sketch.viewport_panes_for_tests()[0];
        h.click_at(in_pane(view, [15., 10., 10.]));
        assert_eq!(h.app.current().sketch.selected_solid(), Some(near));
        let before = Camera {
            perspective,
            roll: 0.34,
            scale: 3.,
            target: [45., 25., 4.],
            ..Camera::model_home()
        };
        h.app.current_mut().sketch.camera = before;
        h.frame(vec![]);
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let point = [88., 49., 10.];
        let start = in_pane((before, rect), point);
        let scene = h.app.current().scene.visible().unwrap();
        let hit = scene
            .pick_screen(before, rect, start, PickFilter::Faces, false)
            .unwrap();
        assert_eq!(hit.instance, far);
        let empty = rect.left_top() + egui::vec2(60., 80.);
        let other = in_pane((before, rect), [15., 10., 10.]);
        drag_camera(
            &mut h,
            egui::PointerButton::Secondary,
            &[start, other, empty, start + egui::vec2(45., 16.)],
        );
        let after = h.app.current().sketch.camera;
        assert_orbit_pivot(before, after, rect, point);
        assert!(
            h.app
                .current()
                .scene
                .visible()
                .unwrap()
                .pick_screen(after, rect, empty, PickFilter::Faces, false)
                .is_none()
        );
        drag_camera(
            &mut h,
            egui::PointerButton::Secondary,
            &[empty, start, empty + egui::vec2(37., 20.)],
        );
        assert_orbit_pivot(after, h.app.current().sketch.camera, rect, [0.; 3]);
        assert_eq!(h.app.current().sketch.selected_solid(), Some(near));
        assert_eq!(h.revision(), 0);
    }
}

#[test]
fn right_press_over_overlapping_parts_preserves_framing_and_orbits_the_front_face() {
    let (document, _) = stock_parts();
    let mut h = Harness::new(document);
    let mut before = Camera {
        scale: 5.,
        target: [56., 29., 1.],
        ..Camera::default()
    };
    before.look_from([72., 39., 0.]);
    h.app.current_mut().sketch.camera = before;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let front = [102., 55., 6.];
    let start = in_pane((before, rect), front);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Default::default(),
    };
    h.frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
    assert_eq!(h.app.current().sketch.camera, before);
    let end = start + egui::vec2(62., -30.);
    h.frame(vec![egui::Event::PointerMoved(end)]);
    assert_orbit_pivot(before, h.app.current().sketch.camera, rect, front);
    h.frame(vec![button(end, false)]);
}

fn wait_scene(h: &mut Harness, revision: u64) {
    h.until("the current native model", |app| {
        let project = app.current();
        project.session.revision() == revision
            && project
                .scene
                .is_current(project.session.document().id(), revision)
    });
}

fn assert_x_shift(scene: &Scene, [near, far]: [EntityId; 2], x: f64) {
    assert_eq!(
        scene.native_instance_bounds(near).unwrap(),
        [[x, 0., 0.], [x + 30., 20., 10.]]
    );
    assert_eq!(
        scene.native_instance_bounds(far).unwrap(),
        [[72., 39., 0.], [102., 59., 10.]]
    );
}

fn assert_aligned_reference_views(views: &[(Camera, egui::Rect)]) {
    let (top, top_rect) = views[orthographic_index(views, 2)];
    let (front, front_rect) = views[orthographic_index(views, 1)];
    let (side, side_rect) = views[orthographic_index(views, 0)];
    assert_eq!(top.basis()[2], [0., 0., 1.]);
    assert_eq!(front.basis()[2], [0., -1., 0.]);
    assert_eq!(side.basis()[2], [1., 0., 0.]);
    assert_eq!(top.target, front.target);
    assert_eq!(side.target, front.target);
    assert_eq!(top.scale, front.scale);
    assert_eq!(side.scale, front.scale);
    for world in [[0., 0., 0.], [30., 20., 10.], [102., 59., 10.]] {
        let [top_x, _, _] = top.project(world, top_rect);
        let [front_x, front_y, _] = front.project(world, front_rect);
        let [_, side_y, _] = side.project(world, side_rect);
        assert!(
            (top_x - front_x).abs() < 0.01,
            "Top and Front X at {world:?}"
        );
        assert!(
            (front_y - side_y).abs() < 0.01,
            "Front and Side Y at {world:?}"
        );
    }
}

fn assert_painted_reference_axes(output: &egui::FullOutput, views: &[(Camera, egui::Rect)]) {
    for (camera, pane) in views.iter().filter(|(camera, _)| !camera.perspective) {
        let [x, y, _] = camera.project([0.; 3], *pane);
        assert!(
            pane.contains(egui::pos2(x, y)),
            "the origin is visible in {pane:?}"
        );
        for expected in [
            [egui::pos2(pane.left(), y), egui::pos2(pane.right(), y)],
            [egui::pos2(x, pane.top()), egui::pos2(x, pane.bottom())],
        ] {
            assert!(
                output.shapes.iter().any(|shape| matches!(
                    &shape.shape,
                    egui::Shape::LineSegment { points, .. }
                        if points.iter().zip(expected).all(|(point, end)| point.distance(end) < 0.01)
                            && shape.clip_rect.intersects(*pane)
                )),
                "the origin axis {expected:?} did not paint in {pane:?}"
            );
        }
    }
}

#[test]
fn kilometre_scene_stays_in_frame_when_switching_layouts() {
    let far = [2_000_000., 1_000_000., 0.];
    let (document, _) = stock_parts_at(far);
    let mut h = Harness::new(document);
    for (name, count) in [("Multi-view", 4), ("Single view", 1)] {
        for view in choose_layout(&mut h, name, count) {
            in_pane(view, [0.; 3]);
            in_pane(view, far.map(|v| v as f32));
        }
    }
}

#[test]
fn bottom_grid_menu_switches_between_single_view_and_linked_reference_views() {
    let (document, [near, _]) = stock_parts();
    let mut h = Harness::new(document.clone());
    assert_eq!(h.app.current().sketch.viewport_panes_for_tests().len(), 1);
    let four = choose_layout(&mut h, "Multi-view", 4);
    assert_aligned_reference_views(&four);
    let (top, perspective, front, side) = (0, 1, 2, 3);
    assert_eq!(top, orthographic_index(&four, 2));
    assert_eq!(front, orthographic_index(&four, 1));
    assert_eq!(side, orthographic_index(&four, 0));
    let [top_rect, perspective_rect, front_rect, side_rect] =
        [top, perspective, front, side].map(|i| four[i].1);
    assert_eq!(top_rect.top(), perspective_rect.top());
    assert_eq!(front_rect.top(), side_rect.top());
    assert!(top_rect.bottom() < front_rect.top());
    assert!(front_rect.right() < side_rect.left());
    assert_eq!(perspective_rect.left(), side_rect.left());
    let perspective_camera = four[perspective].0;
    let [x, y, z] = perspective_camera.basis()[2];
    assert!(perspective_camera.perspective);
    assert_eq!(x, 0., "initial perspective faces the front azimuth");
    assert!(
        y < -0.85 && z > 0. && z < 0.5,
        "initial look vector: {x}, {y}, {z}"
    );
    let labels = h.texts();
    for label in ["Perspective", "Front", "Side", "Top"] {
        assert!(labels.iter().any(|text| text == label), "missing {label}");
    }
    assert_scene_callbacks(&mut h);

    h.click_label("Top");
    let labels = h.texts();
    for label in ["Rear", "Bottom", "Left"] {
        assert!(
            labels.iter().all(|text| text != label),
            "unexpected {label}"
        );
    }

    let start = top_rect.center() - egui::vec2(36., 28.);
    let end = start + egui::vec2(32., 16.);
    drag_camera(
        &mut h,
        egui::PointerButton::Middle,
        &[start, front_rect.center(), start + egui::vec2(8., 4.), end],
    );
    let panned = h.app.current().sketch.viewport_panes_for_tests();
    assert_aligned_reference_views(&panned);
    assert_ne!(panned[top].0.target[0], four[top].0.target[0]);
    assert_ne!(panned[top].0.target[1], four[top].0.target[1]);
    assert_eq!(panned[top].0.target[2], four[top].0.target[2]);
    assert_eq!(panned[perspective].0, perspective_camera);

    h.frame(vec![egui::Event::PointerMoved(front_rect.center())]);
    let wheel = h.render(vec![egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: egui::vec2(0., 2.),
        modifiers: Default::default(),
        phase: egui::TouchPhase::Move,
    }]);
    let zoomed = h.app.current().sketch.viewport_panes_for_tests();
    assert_aligned_reference_views(&zoomed);
    assert_painted_reference_axes(&wheel, &zoomed);
    wheel.drop_without_applying_deltas();
    assert!(zoomed[front].0.scale > panned[front].0.scale);
    assert_eq!(zoomed[perspective].0, perspective_camera);

    let start = perspective_rect.center();
    drag_camera(
        &mut h,
        egui::PointerButton::Secondary,
        &[
            start,
            start + egui::vec2(14., 7.),
            start + egui::vec2(32., 17.),
        ],
    );
    let orbited = h.app.current().sketch.viewport_panes_for_tests();
    assert_ne!(orbited[perspective].0.basis(), perspective_camera.basis());
    for i in [top, front, side] {
        assert_eq!(
            orbited[i].0, zoomed[i].0,
            "perspective orbit changed pane {i}"
        );
    }

    h.click_at(in_pane(orbited[top], [15., 10., 10.]));
    assert_eq!(h.app.current().sketch.selected_solid(), Some(near));
    h.click_label("Side");
    assert_eq!(h.app.current().sketch.viewport_rect, Some(side_rect));
    assert_eq!(h.app.current().sketch.selected_solid(), Some(near));

    h.click_label("Frame all visible geometry");
    let framed_output = h.render(vec![]);
    let framed = h.app.current().sketch.viewport_panes_for_tests();
    assert_aligned_reference_views(&framed);
    assert_painted_reference_axes(&framed_output, &framed);
    framed_output.drop_without_applying_deltas();
    assert_eq!(framed[side].0.target, four[side].0.target);
    assert!(framed[side].0.scale < zoomed[side].0.scale);
    assert_eq!(framed[perspective].0, orbited[perspective].0);

    h.frame(vec![egui::Event::PointerMoved(top_rect.center())]);
    let one = choose_layout(&mut h, "Single view", 1);
    assert_scene_callbacks(&mut h);
    assert!(!one[0].0.perspective);
    assert_eq!(one[0].0.basis(), framed[side].0.basis());
    assert_eq!(one[0].0.target, framed[side].0.target);
    assert!(one[0].0.scale.is_finite() && one[0].0.scale > 0.);
    assert_eq!(h.app.current().sketch.selected_solid(), Some(near));
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 0);
}

#[test]
fn mac_trackpad_roll_matches_the_arrows_and_keeps_split_references_aligned() {
    let (document, _) = stock_parts();
    let mut h = Harness::new(document.clone());
    h.ctx.set_os(egui::os::OperatingSystem::Mac);
    h.app.current_mut().sketch.home_view();
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let shift_swipe = |delta| egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::SHIFT,
    };
    h.frame(vec![egui::Event::PointerMoved(rect.center())]);
    let before = h.app.current().sketch.camera;
    h.frame(vec![
        egui::Event::Rotate(std::f32::consts::FRAC_PI_2),
        shift_swipe(egui::vec2(30., 0.)),
    ]);
    let quarter_turn = Camera {
        roll: Camera::quarter_roll(1),
        ..before
    };
    assert_eq!(h.app.current().sketch.camera, quarter_turn);
    assert_eq!(quarter_turn.basis()[0], before.basis()[1]);
    assert_eq!(quarter_turn.basis()[2], before.basis()[2]);

    h.frame(vec![shift_swipe(egui::vec2(4., -25.))]);
    let rolled = Camera {
        roll: quarter_turn.roll - 0.25,
        ..quarter_turn
    };
    assert_eq!(h.app.current().sketch.camera, rolled);
    h.frame(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    h.frame(vec![egui::Event::Rotate(0.5)]);
    assert_eq!(h.app.current().sketch.camera, rolled);

    let split = choose_layout(&mut h, "Multi-view", 4);
    h.click_label("Top");
    let top = orthographic_index(&split, 2);
    h.frame(vec![egui::Event::PointerMoved(split[top].1.center())]);
    h.frame(vec![egui::Event::Rotate(0.5)]);
    assert_eq!(h.app.current().sketch.viewport_panes_for_tests(), split);

    let perspective = split
        .iter()
        .position(|(camera, _)| camera.perspective)
        .unwrap();
    let (perspective_camera, perspective_rect) = split[perspective];
    h.frame(vec![egui::Event::PointerMoved(perspective_rect.center())]);
    h.frame(vec![egui::Event::Rotate(0.5)]);
    h.frame(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    let mut expected_split = split;
    expected_split[perspective].0 = Camera {
        roll: 0.5,
        ..perspective_camera
    };
    assert_eq!(
        h.app.current().sketch.viewport_panes_for_tests(),
        expected_split
    );
    assert_eq!(h.app.current().sketch.viewport_rect, Some(perspective_rect));
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 0);
}

#[test]
fn shared_vertex_stays_selected_when_the_projected_pointer_moves_and_clears() {
    let (document, _) = stock_parts();
    let mut h = Harness::new(document);
    let views = choose_layout(&mut h, "Multi-view", 4);
    let top = orthographic_index(&views, 2);
    let labels = h.texts();
    h.click_label(
        labels
            .iter()
            .find(|label| label.starts_with("Selection · "))
            .unwrap(),
    );
    h.click_label(PickFilter::Vertices.selection_label());
    let selected = [30., 0., 10.];
    h.click_at(in_pane(views[top], selected));
    let hover = [72., 39., 10.];
    for (pointer, resolved) in [
        (in_pane(views[top], hover), true),
        (views[top].1.center(), false),
    ] {
        let out = h.render(vec![egui::Event::PointerMoved(pointer)]);
        for (index, &view) in views.iter().enumerate() {
            let at = |point, color| {
                out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.stroke.color==color && c.center.distance(in_pane(view,point))<1.))
            };
            assert!(
                at(selected, egui::Color32::from_rgb(245, 184, 75)),
                "selected vertex in pane {index}"
            );
            if index != top {
                assert_eq!(at(hover, crate::viewport::REFERENCE_COLOR), resolved);
            }
        }
        out.drop_without_applying_deltas();
    }
}

#[test]
fn shared_move_handles_drag_snap_cancel_and_commit_from_every_pane() {
    use egui::{Color32, Event, Shape};
    let (document, parts) = stock_parts();
    for index in 0..4 {
        let mut h = Harness::with_size(document.clone(), egui::vec2(1660., 1080.));
        let views = choose_layout(&mut h, "Multi-view", 4);
        let pivot = [15., 10., 5.];
        let axis = usize::from(index == orthographic_index(&views, 0));
        for cancel in [true, false] {
            h.click_at(in_pane(
                h.app.current().sketch.viewport_panes_for_tests()[index],
                pivot,
            ));
            h.frame(vec![]);
            assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[0]));
            h.click_label("Move / Copy");
            h.frame(vec![Event::PointerGone]);
            let views = h.app.current().sketch.viewport_panes_for_tests();
            let view = views[index];
            let out = h.render(vec![]);
            let color = [
                Color32::from_rgb(194, 55, 61),
                Color32::from_rgb(39, 146, 88),
            ][axis];
            let from = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::LineSegment { points, stroke }
                        if stroke.color == color
                            && view.1.contains(points[0])
                            && points[0].distance(points[1]) > 25. =>
                    {
                        Some(points[0].lerp(points[1], 0.88))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing axis in pane {index}"));
            out.drop_without_applying_deltas();
            let mut raw = pivot;
            raw[axis] += 12.;
            let to = from + (in_pane(view, raw) - in_pane(view, pivot));
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: egui::Modifiers::NONE,
            };
            h.frame(vec![Event::PointerMoved(from)]);
            h.frame(vec![button(from, true)]);
            let out = h.render(vec![Event::PointerMoved(to)]);
            let mut moved = pivot;
            moved[axis] += 10.;
            for (slot, &pane) in views.iter().enumerate() {
                let center = in_pane(pane, moved);
                assert!(out.shapes.iter().any(|s| matches!(&s.shape,Shape::LineSegment{points,stroke} if stroke.width>=2. && points[0].distance(center)<1. && points[0].distance(points[1])>25.)), "missing moved handle in {slot} from {index} at {center:?}");
                if slot != index {
                    assert!(out.shapes.iter().any(|s|matches!(&s.shape,Shape::Circle(c) if c.center.distance(center)<1. && c.stroke.color==crate::viewport::REFERENCE_COLOR)));
                }
            }
            out.drop_without_applying_deltas();
            h.frame(vec![button(to, false)]);
            h.until("the shared move preview", |app| {
                let p = app.current();
                p.sketch.model_can_apply(&p.session, &p.resources)
            });
            assert_eq!(h.app.current().session.document(), &document);
            if cancel {
                h.key(egui::Key::Escape);
                assert_eq!(h.revision(), 0);
            } else {
                h.click_label("Apply");
                wait_scene(&mut h, 1);
                let scene = h.app.current().scene.visible().unwrap();
                assert_eq!(
                    scene.native_instance_bounds(parts[0]).unwrap()[0][axis],
                    10.
                );
                assert_scene_callbacks(&mut h);
            }
        }
    }
}

#[test]
fn shared_point_picks_reproject_the_source_and_target_across_views() {
    let (document, _) = stock_parts();
    let mut h = Harness::new(document.clone());
    choose_layout(&mut h, "Multi-view", 4);
    h.click_label("Near stock");
    h.click_label("Move / Copy");
    h.click_label("Choose Points");
    let views = h.app.current().sketch.viewport_panes_for_tests();
    let source = [30., 0., 10.];
    let target = [72., 39., 10.];
    h.click_at(in_pane(views[orthographic_index(&views, 2)], source));
    let out = h.render(vec![egui::Event::PointerMoved(in_pane(
        views[orthographic_index(&views, 1)],
        target,
    ))]);
    for pane in views {
        let from = in_pane(pane, source);
        let to = in_pane(pane, target);
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Rect(r) if r.fill==egui::Color32::from_rgb(255,170,51) && r.rect.center().distance(from)<1.)));
        assert!(out.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Circle(c) if c.stroke.color==egui::Color32::from_rgb(92,214,120) && c.center.distance(to)<1.)));
    }
    out.drop_without_applying_deltas();
    assert_eq!(h.app.current().session.document(), &document);
}

#[test]
fn secondary_pane_picks_share_one_checked_edit_and_undo_history() {
    let (document, parts) = stock_parts();
    let mut h = Harness::new(document.clone());
    let views = choose_layout(&mut h, "Multi-view", 4);
    let top = orthographic_index(&views, 2);
    let front = orthographic_index(&views, 1);

    h.click_at(in_pane(views[front], [87., 49., 5.]));
    h.frame(vec![]);
    assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[1]));
    assert_eq!(h.app.current().sketch.viewport_rect, Some(views[front].1));
    h.click_at(in_pane(views[top], [15., 10., 10.]));
    h.frame(vec![]);
    assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[0]));
    assert_eq!(h.app.current().sketch.viewport_rect, Some(views[top].1));

    h.click_label("Move / Copy");
    h.type_into_field("X", "12");
    h.until("the checked move preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    let project = h.app.current();
    let preview = project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)
        .unwrap();
    assert_x_shift(&preview, parts, 12.);
    assert_eq!(project.session.document(), &document);
    assert_eq!(h.revision(), 0);
    assert_scene_callbacks(&mut h);

    h.click_label("Apply");
    wait_scene(&mut h, 1);
    assert_x_shift(h.app.current().scene.visible().unwrap(), parts, 12.);
    assert_scene_callbacks(&mut h);

    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    wait_scene(&mut h, 2);
    assert_x_shift(h.app.current().scene.visible().unwrap(), parts, 0.);
    assert_eq!(h.app.current().session.document(), &document);
    assert_scene_callbacks(&mut h);

    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    wait_scene(&mut h, 3);
    assert_x_shift(h.app.current().scene.visible().unwrap(), parts, 12.);
    assert_scene_callbacks(&mut h);
}

fn begin_topology_move(h: &mut Harness, part: EntityId, filter: PickFilter) {
    let (point, tool) = match filter {
        PickFilter::Faces => ([30., 10., 5.], "Move face"),
        PickFilter::Edges => ([30., 20., 5.], "Move edge"),
        PickFilter::Vertices => ([30., 20., 10.], "Move vertex"),
        _ => unreachable!(),
    };
    let mode = filter.selection_label();
    let selected = format!("Selection · {mode}");
    let labels = h.texts();
    if !labels.contains(&selected) {
        let current = labels
            .iter()
            .find(|label| label.starts_with("Selection · "))
            .unwrap();
        h.click_label(current);
        h.click_label(mode);
    }
    let camera = Camera {
        yaw: 0.65,
        pitch: 0.55,
        target: [15., 10., 5.],
        scale: 7.,
        perspective: false,
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let project = h.app.current();
    let rect = project.sketch.viewport_rect.unwrap();
    let position = in_pane((camera, rect), point);
    let actual = project
        .scene
        .visible()
        .unwrap()
        .pick_screen(camera, rect, position, filter, false)
        .expect("the intended native selection is visible");
    assert_eq!(actual.instance, part);
    assert!(actual.intent.is_some());
    h.click_at(position);
    h.click_label("Move / Copy");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == tool), "{labels:?}");
}

fn reshape_preview_x(app: &Application, part: EntityId) -> Option<f64> {
    let project = app.current();
    project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)?
        .native_instance_bounds(part)
        .map(|bounds| bounds[1][0])
}

fn reshape_x_handle(h: &mut Harness) -> [egui::Pos2; 2] {
    h.frame(vec![egui::Event::PointerGone]);
    let out = h.render(vec![]);
    let red = egui::Color32::from_rgb(194, 55, 61);
    let shaft = out
        .shapes
        .iter()
        .find_map(|clip| match &clip.shape {
            egui::Shape::LineSegment { points, stroke }
                if points[0].distance(points[1]) > 25. && stroke.color == red =>
            {
                Some(*points)
            }
            _ => None,
        })
        .expect("painted native X translation handle");
    out.drop_without_applying_deltas();
    shaft
}

fn drag_reshape_x(h: &mut Harness, part: EntityId, delta: f32) {
    let shaft = reshape_x_handle(h);
    let view = {
        let sketch = &h.app.current().sketch;
        (sketch.camera, sketch.viewport_rect.unwrap())
    };
    let from = shaft[0].lerp(shaft[1], 0.8);
    let movement = in_pane(view, [30. + delta, 20., 5.]) - in_pane(view, [30., 20., 5.]);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::SHIFT,
    };
    h.frame(vec![
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::PointerMoved(from),
    ]);
    h.frame(vec![button(from, true)]);
    h.frame(vec![egui::Event::PointerMoved(from + movement / 2.)]);
    h.until(
        "the checked edge preview while the pointer is down",
        |app| {
            reshape_preview_x(app, part)
                .is_some_and(|x| (x - (30. + f64::from(delta) / 2.)).abs() < 0.05)
        },
    );
    let readout = crate::modeling::value_entry::format_number(f64::from(delta) / 2.);
    assert!(
        h.texts().contains(&readout),
        "the pointer offset should read {readout}"
    );
    let to = from + movement;
    h.frame(vec![egui::Event::PointerMoved(to)]);
    h.frame(vec![button(to, false)]);
    h.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    h.until("the reshape preview at the released location", |app| {
        reshape_preview_x(app, part).is_some_and(|x| (x - (30. + f64::from(delta))).abs() < 0.05)
    });
}

#[test]
fn typed_edge_move_drags_a_native_preview_cancels_and_refuses_collapse() {
    check_topology_drag(PickFilter::Edges, "Edit Move edge");
}

#[test]
fn typed_face_move_drags_a_native_preview_cancels_and_refuses_collapse() {
    check_topology_drag(PickFilter::Faces, "Edit Move face");
}

fn check_topology_drag(filter: PickFilter, edit: &str) {
    let (document, parts) = stock_parts();
    let mut h = Harness::new(document.clone());
    let target = parts[0];
    begin_topology_move(&mut h, target, filter);
    drag_reshape_x(&mut h, target, 8.);
    assert_eq!(h.app.current().session.document(), &document);
    h.key(egui::Key::Escape);
    assert!(!h.modeling());
    assert_eq!(h.app.current().session.document(), &document);

    begin_topology_move(&mut h, target, filter);
    h.type_into_field("X", "-30");
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !h
        .texts()
        .iter()
        .any(|label| label.to_lowercase().contains("collapse"))
    {
        assert!(
            std::time::Instant::now() < limit,
            "the inspector should explain the collapse"
        );
    }
    let project = h.app.current();
    assert!(
        !project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    );
    assert_eq!(project.session.document(), &document);
    h.click_label("Cancel");

    begin_topology_move(&mut h, target, filter);
    drag_reshape_x(&mut h, target, 8.);
    h.click_label("Apply");
    wait_scene(&mut h, 1);
    let scene = h.app.current().scene.visible().unwrap();
    let bounds = scene.native_instance_bounds(target).unwrap();
    assert!((bounds[1][0] - 38.).abs() < 0.05, "{bounds:?}");
    assert_eq!(
        scene.native_instance_bounds(parts[1]).unwrap(),
        [[72., 39., 0.], [102., 59., 10.]]
    );
    let applied = h.app.current().session.document().clone();
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    wait_scene(&mut h, 2);
    assert_eq!(h.app.current().session.document(), &document);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    wait_scene(&mut h, 3);
    assert_eq!(h.app.current().session.document(), &applied);
    h.click_label("Near stock");
    h.click_label(edit);
    reshape_x_handle(&mut h);
    h.type_into_field("X", "12");
    h.until(
        "the reopened edit measures displacement from the original selection",
        |app| reshape_preview_x(app, target) == Some(42.),
    );
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &applied);
}

#[test]
fn the_move_tool_accepts_a_typed_vertex_without_translating_the_part() {
    let (document, parts) = stock_parts();
    let mut h = Harness::new(document.clone());
    let part = parts[0];
    begin_topology_move(&mut h, part, PickFilter::Vertices);
    h.type_into_field("X", "5.00024");
    h.until("the native vertex preview", |app| {
        reshape_preview_x(app, part).is_some_and(|x| (x - 35.00024).abs() < 1e-8)
    });
    let handle = reshape_x_handle(&mut h);
    h.click_at(handle[0].lerp(handle[1], 0.9));
    h.type_into_field_and_enter("Exact Move X", "35.00047");
    h.until("the inline exact entry retains its precision", |app| {
        reshape_preview_x(app, part).is_some_and(|x| (x - 35.00047).abs() < 1e-8)
    });
    assert_eq!(h.app.current().session.document(), &document);
    h.click_label("Apply");
    wait_scene(&mut h, 1);
    let scene = h.app.current().scene.visible().unwrap();
    let bounds = scene.native_instance_bounds(part).unwrap();
    assert_eq!(bounds[0], [0., 0., 0.]);
    assert!((bounds[1][0] - 35.00047).abs() < 1e-8, "{bounds:?}");
    assert_eq!(bounds[1][1..], [20., 10.]);
    assert_eq!(
        scene.native_instance_bounds(parts[1]).unwrap(),
        [[72., 39., 0.], [102., 59., 10.]]
    );
}

fn paints_segment_in(output: &egui::FullOutput, pane: egui::Rect, color: egui::Color32) -> bool {
    fn contains_segment(shape: &egui::Shape, pane: egui::Rect, color: egui::Color32) -> bool {
        match shape {
            egui::Shape::LineSegment { points, stroke } => {
                stroke.color == color
                    && points.iter().all(|point| pane.contains(*point))
                    && points[0].distance(points[1]) > 4.
            }
            egui::Shape::Vec(shapes) => shapes
                .iter()
                .any(|shape| contains_segment(shape, pane, color)),
            _ => false,
        }
    }
    output.shapes.iter().any(|clipped| {
        clipped.clip_rect.intersects(pane) && contains_segment(&clipped.shape, pane, color)
    })
}

#[test]
fn a_sketch_line_ghost_reprojects_to_reference_views_and_an_edge_on_pick_stays_neutral() {
    let (document, parts) = stock_parts();
    let mut h = Harness::new(document);
    let views = choose_layout(&mut h, "Multi-view", 4);
    let top = orthographic_index(&views, 2);
    let front = orthographic_index(&views, 1);
    let side = orthographic_index(&views, 0);
    h.click_at(in_pane(views[top], [15., 10., 10.]));
    assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[0]));
    let support = h
        .app
        .current()
        .scene
        .visible()
        .unwrap()
        .source_producer(parts[0])
        .unwrap();
    let before_sketch = h.revision();
    h.click_label("Sketch");
    h.until("the attached sketch editor", |app| {
        app.current().sketch.editing
    });
    let sketch = h.app.current().sketch.selected.unwrap();
    assert!(!h.app.current().sketch.picking);
    assert_eq!(h.revision(), before_sketch + 1);
    let source = h.app.current().session.document();
    let (_, anchor) = multicad_core::sketch_regions::supporting_face(source, sketch).unwrap();
    assert_eq!(anchor.target, support);
    h.until("the solved empty sketch", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    h.click_label("Line");
    let revision = h.revision();
    let live = h.app.current().sketch.viewport_panes_for_tests();
    assert_eq!(live.len(), 4, "layout survives entering Sketch");
    let first = [5., 4., 10.];
    let second = [26., 16., 10.];
    h.click_at(in_pane(live[top], first));
    assert_eq!(h.revision(), revision);
    let hovered = in_pane(live[top], second);
    h.frame(vec![egui::Event::PointerMoved(hovered)]);
    let preview = h.render(vec![]);
    for pane in [top, front, side] {
        assert!(
            paints_segment_in(&preview, live[pane].1, egui::Color32::LIGHT_YELLOW),
            "the live sketch segment did not paint in pane {pane}"
        );
    }
    preview.drop_without_applying_deltas();

    let live = h.app.current().sketch.viewport_panes_for_tests();
    h.click_at(in_pane(live[front], second));
    assert_eq!(
        h.revision(),
        revision,
        "an edge-on view cannot resolve the work plane"
    );
    let live = h.app.current().sketch.viewport_panes_for_tests();
    h.click_at(in_pane(live[top], second));
    h.until("the one committed sketch line", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .sketch
                .solved_for_tests(sketch)
                .is_some_and(|solved| solved.curves.len() == 1)
    });
}

#[test]
fn a_staged_frame_member_is_visible_from_other_panes_before_apply() {
    let document = super::frame_tests::document();
    let mut h = Harness::new(document.clone());
    let views = choose_layout(&mut h, "Multi-view", 4);
    let top = orthographic_index(&views, 2);
    let front = orthographic_index(&views, 1);
    let side = orthographic_index(&views, 0);
    h.app
        .invoke(
            Command::Modeling(crate::modeling::ModelingTool::Frame),
            &[],
            Channel::Ui,
        )
        .unwrap();
    h.until("the Frame form", |app| app.current().sketch.model_active());
    h.click_label("Draw in viewport");
    for point in [[35., 20., 0.], [100., 70., 0.]] {
        let live = h.app.current().sketch.viewport_panes_for_tests();
        h.click_at(in_pane(live[top], point));
    }
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "1 members · 2 nodes"),
        "expected one staged member among {labels:?}"
    );
    let live = h.app.current().sketch.viewport_panes_for_tests();
    let staged = h.render(vec![]);
    let member = egui::Color32::from_rgb(64, 196, 255);
    for pane in [top, front, side] {
        assert!(
            paints_segment_in(&staged, live[pane].1, member),
            "the staged Frame member did not paint in pane {pane}"
        );
    }
    staged.drop_without_applying_deltas();
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), &document);
}

#[test]
fn cabinet_drag_repositions_saved_shelves_on_their_own_supports() {
    use multicad_core::project_file::{self, ProjectFile};
    let mut setup = Harness::new(Document::new("Shelf drag").unwrap());
    for command in ["materials", "new-panel-stock", "apply", "model", "cabinet"] {
        setup.app.submit_line(command.into());
        setup.frame(vec![]);
    }
    let ready = |app: &Application| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    };
    setup.until("initial cabinet", ready);
    setup.app.submit_line("apply".into());
    setup.frame(vec![]);
    let doc = setup.app.current().session.document();
    let id = model::carcasses(doc).next().unwrap().id;
    let (_, feature, body) = model::carcass_panels(doc, id)
        .unwrap()
        .into_iter()
        .find(|(role, ..)| matches!(role, model::PanelRole::Shelf { index: 0 }))
        .unwrap();
    for adjustable in [false, true] {
        let mut session = Session::new(doc.clone()).unwrap();
        if adjustable {
            let mut def = model::read_carcass(doc, id).unwrap();
            def.construction = model::Construction::TopBottomFullWidth;
            def.cabinet.as_mut().unwrap().shelves[0].support =
                model::ShelfSupport::System32 { level: 6 };
            let edit =
                model::prepare_carcass_edit(&session, 0, Actor::local(Channel::Ui), id, &def)
                    .unwrap();
            session.commit(edit.model.prepared).unwrap();
        }
        let original = session.document();
        let mut h = Harness::new(original.clone());
        let initial = h
            .app
            .current()
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(body)
            .unwrap()[0][2];
        let target = initial + if adjustable { 64. } else { 57. };
        for cancel in [true, false] {
            let p = h.app.current_mut();
            p.sketch
                .begin_feature_edit(&p.session, &p.resources, &p.scene, feature, Channel::Ui)
                .unwrap();
            h.frame(vec![]);
            h.frame(vec![]);
            let views = h.app.current().sketch.viewport_panes_for_tests();
            let front = views[orthographic_index(&views, 1)];
            let at = |z: f64| in_pane(front, [160., 20., z as f32]);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            let start = at(initial);
            h.frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
            let end = at(initial + 57.);
            h.frame(vec![egui::Event::PointerMoved(end)]);
            h.until("live dragged shelf before releasing", |app| {
                let p = app.current();
                p.sketch
                    .model_preview_scene(&p.session, &p.resources)
                    .and_then(|s| s.native_instance_bounds(body))
                    .is_some_and(|b| (b[0][2] - target).abs() < 0.01)
            });
            assert_eq!(h.app.current().session.document(), original);
            assert!(!ready(&h.app));
            // An impossible position may not replace the last valid candidate.
            h.frame(vec![egui::Event::PointerMoved(at(850.))]);
            h.frame(vec![button(at(850.), false)]);
            h.until("valid shelf after release", ready);
            h.app
                .submit_line(if cancel { "discard" } else { "apply" }.into());
            h.frame(vec![]);
            if cancel {
                assert_eq!(h.app.current().session.document(), original);
            }
        }
        wait_scene(&mut h, 1);
        let mut bytes = Vec::new();
        project_file::write(
            &ProjectFile::new(h.app.current().session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        let saved = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        let opened = Harness::new(saved.clone());
        let z = opened
            .app
            .current()
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(body)
            .unwrap()[0][2];
        assert!((z - target).abs() < 0.01);
        let shelf = &model::read_carcass(&saved, id)
            .unwrap()
            .cabinet
            .unwrap()
            .shelves[0];
        if adjustable {
            assert_eq!(shelf.support, model::ShelfSupport::System32 { level: 8 });
        } else {
            assert!(
                (shelf
                    .underside
                    .value_in(multicad_core::parameters::Unit::Millimeter, None)
                    .unwrap()
                    - target)
                    .abs()
                    < 0.01
            );
        }
        h.app.submit_line("undo".into());
        h.frame(vec![]);
        assert_eq!(h.app.current().session.document(), original);
    }
}

#[test]
fn cabinet_pairs_live_front_guides_with_a_clean_preview_and_restores_layout() {
    for multi in [false, true] {
        let mut h = Harness::new(Document::new("Live cabinet").unwrap());
        for command in ["materials", "new-panel-stock", "apply", "model"] {
            h.app.submit_line(command.into());
            h.frame(vec![]);
        }
        let before = h.app.current().session.document().clone();
        if multi {
            choose_layout(&mut h, "Multi-view", 4);
        }
        h.app.submit_line("cabinet".into());
        for width in [600., 850.] {
            if width > 600. {
                h.type_into_field("Width", "850");
            }
            h.until("live cabinet geometry", |app| {
                let p = app.current();
                p.sketch
                    .model_preview_scene(&p.session, &p.resources)
                    .and_then(|scene| scene.world_bounds())
                    .is_some_and(|[lo, hi]| (hi[0] - lo[0] - width).abs() < 0.001)
            });
            let views = h.app.current().sketch.viewport_panes_for_tests();
            assert_eq!(views.len(), 2);
            let (_, front) = views[orthographic_index(&views, 1)];
            let (_, perspective) = views.iter().find(|(camera, _)| camera.perspective).unwrap();
            assert!(front.right() < perspective.left());
            assert_eq!(front.height(), perspective.height());
            assert_scene_callbacks(&mut h);
            let output = h.render(vec![]);
            let dimensions: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t)
                        if (front.contains(t.pos) || perspective.contains(t.pos))
                            && t.galley.text() == format!("Width {width} mm") =>
                    {
                        Some(t.pos)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(dimensions.len(), 1);
            assert!(front.contains(dimensions[0]));
            output.drop_without_applying_deltas();
            assert_eq!(h.app.current().session.document(), &before);
        }
        h.app
            .submit_line(if multi { "apply" } else { "discard" }.into());
        h.frame(vec![]);
        h.frame(vec![]);
        assert_eq!(
            h.app.current().sketch.viewport_panes_for_tests().len(),
            if multi { 4 } else { 1 }
        );
        assert_eq!(
            model::carcasses(h.app.current().session.document()).count(),
            usize::from(multi)
        );
    }
}

fn architecture_with_test_story() -> Harness {
    let mut session = Session::new(Document::new("Datum").unwrap()).unwrap();
    let (_, create) = model::prepare_level(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        "Test story",
        &model::LevelDefinition {
            elevation: model::length(0.),
            height: model::length(2800.),
            slab_thickness: model::length(200.),
        },
    )
    .unwrap();
    session.commit(create).unwrap();
    let mut h = Harness::new(session.document().clone());
    h.click_label("Architecture");
    h.frame(vec![]);
    h
}

fn assert_multi_view_elevations(h: &mut Harness, enabled: bool) {
    let output = h.render(vec![]);
    let views = h.app.current().sketch.viewport_panes_for_tests();
    assert_eq!(views.len(), 4);
    let dashed = |rect: egui::Rect, y: f32| {
        output
            .shapes
            .iter()
            .filter(|s| {
                let egui::Shape::LineSegment {
                    points: [a, b],
                    stroke,
                } = &s.shape
                else {
                    return false;
                };
                (stroke.width - 1.25).abs() < 0.01
                    && stroke.color.a() < 255
                    && (a.distance(*b) - 8.).abs() < 0.1
                    && rect.contains(a.lerp(*b, 0.5))
                    && (a.y - y).abs() < 0.1
            })
            .count()
    };
    for (camera, rect) in &views {
        let elevation = camera.project([0.; 3], *rect)[1];
        let count = dashed(*rect, elevation);
        if enabled && !camera.perspective && camera.basis()[2][2].abs() < 0.001 {
            assert!(
                count > (rect.width() / 14.) as usize,
                "expected full width dashes in {rect:?}, got {count}"
            );
        } else {
            assert_eq!(count, 0);
        }
    }
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text()=="Wall 2800 mm"))
    );
    output.drop_without_applying_deltas();
}

#[test]
fn elevation_lines_follow_the_level_only_in_front_and_side_views() {
    let mut h = architecture_with_test_story();
    choose_layout(&mut h, "Multi-view", 4);
    assert_multi_view_elevations(&mut h, true);
}

#[test]
fn elevation_overlay_choice_survives_viewport_layout_changes() {
    let mut h = architecture_with_test_story();
    let revision = h.revision();
    let wall_visible = |h: &mut Harness| h.texts().iter().any(|text| text == "Wall 2800 mm");
    let toggle = |h: &mut Harness| {
        h.click_label("Viewport settings");
        h.frame(vec![]);
        h.click_label("Elevation overlay");
        h.key(egui::Key::Escape);
    };

    let settings = h.label_position("Viewport settings");
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    assert!(settings.distance(viewport.left_bottom()) < 64.);
    assert!(wall_visible(&mut h));
    toggle(&mut h);
    assert!(!wall_visible(&mut h));
    let mut reopened = architecture_with_test_story();
    reopened.app.current_mut().view = h.app.current().view.clone();
    reopened.app.restore_current_view();
    assert!(!wall_visible(&mut reopened), "restoring a hidden overlay");
    choose_layout(&mut h, "Multi-view", 4);
    assert_multi_view_elevations(&mut h, false);
    toggle(&mut h);
    assert_multi_view_elevations(&mut h, true);
    reopened.app.current_mut().view = h.app.current().view.clone();
    reopened.app.restore_current_view();
    assert!(wall_visible(&mut reopened), "restoring a visible overlay");
    choose_layout(&mut h, "Single view", 1);
    assert!(wall_visible(&mut h));
    assert_eq!(h.revision(), revision);
}

fn choose_sketch_from_common_ribbon(choice: &str) -> Harness {
    let mut h = Harness::new(Document::new("Sketch planes").unwrap());
    h.click_label("Sketch");
    h.until("plane picking", |app| app.current().sketch.picking);
    h.frame(vec![]);
    assert_eq!(h.app.effective_ribbon_tab(), 0, "Common");
    assert_eq!(h.revision(), 0);
    let out = h.render(vec![]);
    // The inspector repeats the datum names and the viewport has its own 3D control.
    let at = out
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == choice => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or_else(|| panic!("missing {choice} in the sketch ribbon"));
    out.drop_without_applying_deltas();
    assert!(
        at.y < h.app.current().sketch.viewport_rect.unwrap().top(),
        "{choice} should be in the ribbon"
    );
    h.click_at(at);
    h.frame(vec![]);
    h
}

#[test]
fn sketch_ribbon_creates_a_native_sketch_on_each_datum() {
    use multicad_core::{constraint_sketch::source::Source, sketch::Datum};
    for (label, datum) in [("XY", Datum::Xy), ("YZ", Datum::Yz), ("ZX", Datum::Xz)] {
        let h = choose_sketch_from_common_ribbon(label);
        let project = h.app.current();
        assert!(project.sketch.editing && !project.sketch.picking, "{label}");
        assert_eq!(h.revision(), 1);
        let id = project.sketch.selected.unwrap();
        let (_, frame, _) = Source::read(project.session.document(), id).unwrap();
        assert_eq!(frame, datum.frame(), "{label}");
    }
}

#[test]
fn sketch_ribbon_starts_a_spatial_draft_without_creating_a_plane() {
    let h = choose_sketch_from_common_ribbon("3D");
    assert!(h.app.current().sketch.spatial_active());
    assert!(!h.app.current().sketch.picking);
    assert_eq!(h.revision(), 0);
}

#[test]
fn sketch_ribbon_custom_previews_xy_and_exposes_plane_options_before_commit() {
    let mut h = choose_sketch_from_common_ribbon("Custom");
    assert!(h.app.current().sketch.picking && !h.app.current().sketch.editing);
    let labels = h.texts();
    for field in [
        "XY datum",
        "Normal 0.000, 0.000, 1.000",
        "Normal offset",
        "In-plane angle",
        "Apply",
    ] {
        assert!(labels.iter().any(|label| label == field), "missing {field}");
    }
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    assert!(h.app.current().sketch.editing);
    assert_eq!(h.revision(), 1);
}

#[test]
fn spatial_workplane_rectangle_uses_the_last_xyz_grip_and_keeps_the_view() {
    use model::spatial;
    use multicad_core::{constraint_sketch::source::Source, sketch::Datum};

    let mut h = choose_sketch_from_common_ribbon("3D");
    for (field, value) in [("X", "2"), ("Y", "3"), ("Z", "4")] {
        h.type_into_field(field, value);
    }
    h.click_label("Set start point");
    h.type_into_field("X", "12");
    h.click_label("Add line");
    let camera = h.app.current().sketch.camera;
    h.click_label("YZ");
    h.click_label("Rectangle");
    let editor = &h.app.current().sketch;
    assert!(editor.editing);
    assert_eq!(editor.tool, Some(DrawTool::Rectangle));
    assert_eq!(editor.camera, camera);
    let id = editor.selected.unwrap();
    h.until("a solved YZ workplane", |app| {
        app.current().sketch.solved_for_tests(id).is_some()
    });
    let view = (camera, h.app.current().sketch.viewport_rect.unwrap());
    for point in [[12., 13., 14.], [12., 43., 34.]] {
        h.click_at(in_pane(view, point));
    }
    h.until("four solved rectangle edges", |app| {
        app.current()
            .sketch
            .solved_for_tests(id)
            .is_some_and(|s| s.curves.len() == 4)
    });
    h.click_label("Finish sketch");
    assert!(h.app.current().sketch.spatial_active());
    let doc = h.app.current().session.document();
    let owner = spatial::workplane_owner(&doc.get(id).unwrap().data).unwrap();
    let path = spatial::read(doc, owner).unwrap();
    assert_eq!(path.start, [2., 3., 4.]);
    assert_eq!(path.end(), [12., 3., 4.]);
    let (source, frame, _) = Source::read(doc, id).unwrap();
    assert_eq!(source.sketch.curves.len(), 4);
    let mut expected = Datum::Yz.frame();
    expected.origin = path.end();
    assert_eq!(frame, expected);

    let before = doc.clone();
    h.click_label("Circle");
    let other = h.app.current().sketch.selected.unwrap();
    assert_ne!(other, id);
    let doc = h.app.current().session.document();
    assert_eq!(
        spatial::workplane_owner(&doc.get(other).unwrap().data),
        Some(owner)
    );
    h.click_label("Abort");
    assert!(h.app.current().sketch.spatial_active());
    assert_eq!(h.app.current().session.document(), &before);
}

#[test]
fn spatial_workplane_abort_of_the_first_plane_restores_the_uncommitted_path() {
    use model::spatial;
    let mut h = choose_sketch_from_common_ribbon("3D");
    let before = h.app.current().session.document().clone();
    h.type_into_field("Z", "18");
    h.click_label("Set start point");
    h.click_label("Draw on plane");
    assert!(h.app.current().sketch.editing);
    h.click_label("Abort");
    assert!(h.app.current().sketch.spatial_active());
    assert_eq!(h.app.current().session.document(), &before);
    h.click_label("Apply");
    let doc = h.app.current().session.document();
    let path = doc
        .entities()
        .find(|e| spatial::is_sketch(&e.data))
        .unwrap();
    assert_eq!(spatial::read(doc, path.id).unwrap().start, [0., 0., 18.]);
}

#[test]
fn spatial_sketch_draws_with_xyz_and_a_vertex_snap_then_reopens_without_losing_ids() {
    use model::spatial;
    let (document, _) = stock_parts();
    let mut h = Harness::new(document);
    let views = choose_layout(&mut h, "Multi-view", 4);
    let top = orthographic_index(&views, 2);
    assert!(!h.texts().iter().any(|label| label == "3D Sketch"));
    h.click_label("Sketch");
    h.click_label("3D Sketch");
    assert!(h.app.current().sketch.spatial_active());
    h.type_into_field("X", "12");
    h.type_into_field("Y", "8");
    h.type_into_field("Z", "4");
    h.click_label("Set start point");
    h.type_into_field("Depth offset (mm)", "99");
    h.click_at(in_pane(views[top], [30., 20., 10.]) + egui::vec2(1., 1.));
    h.click_label("Arc");
    for (x, z, button) in [
        ("36", "12", "Set point on arc"),
        ("40", "20", "Set arc end"),
    ] {
        h.type_into_field("X", x);
        h.type_into_field("Z", z);
        h.click_label(button);
    }
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    assert_eq!(h.revision(), 1);
    let doc = h.app.current().session.document();
    let e = doc
        .entities()
        .find(|e| spatial::is_sketch(&e.data))
        .unwrap();
    let id = e.id;
    let sketch = spatial::read(doc, id).unwrap();
    assert_eq!(sketch.start, [12., 8., 4.]);
    assert_eq!(sketch.segments[0].end, [30., 20., 10.]);
    assert_eq!(sketch.segments[1].through, Some([36., 20., 12.]));
    assert_eq!(sketch.end(), [40., 20., 20.]);
    h.click_label("Edit 3D sketch");
    h.click_label("Start  12.00, 8.00, 4.00");
    h.type_into_field("X", "11");
    h.click_label("Update point");
    h.click_label("Apply");
    let edited = spatial::read(h.app.current().session.document(), id).unwrap();
    assert_eq!(edited.start, [11., 8., 4.]);
    assert_eq!(edited.path(id), sketch.path(id));
    h.click_label("Edit 3D sketch");
    h.click_label("Remove last segment");
    h.click_label("Cancel");
    assert_eq!(h.revision(), 2);
    assert_eq!(
        spatial::read(h.app.current().session.document(), id).unwrap(),
        edited
    );
}

#[test]
fn reference_image_on_native_face_can_be_scaled_and_moved_without_changing_the_camera() {
    use multicad_core::model::imports::raster;
    let (document, _) = stock_parts();
    let mut h = Harness::new(document);
    let mut image = raster::Image::import(multicad_core::drawings::LOGO_PNG).unwrap();
    let size = image.size;
    image.placement.width_mm = 16.;
    let project = h.app.current_mut();
    project
        .sketch
        .begin_image(&project.session, None, "Plan".into(), image)
        .unwrap();
    let camera = Camera {
        target: [15., 10., 10.],
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 6.,
        perspective: false,
        roll: 0.,
    };
    project.sketch.camera = camera;
    h.frame(vec![]);
    h.click_label("Pick face");
    let sketch = &h.app.current().sketch;
    let pane = (sketch.camera, sketch.viewport_rect.unwrap());
    assert_eq!(pane.0, camera);
    let centre = in_pane(pane, [15., 10., 10.]);
    h.click_at(centre);
    h.frame(vec![]);
    let placed = h.app.current().sketch.displayed_reference().unwrap();
    assert_eq!(placed.depth, raster::Depth::Front);
    assert!((placed.frame.origin_mm[2] - 10.).abs() < 1e-5);
    let corner = in_pane(pane, placed.corners(size)[2].map(|v| v as f32));
    drag_camera(
        &mut h,
        egui::PointerButton::Primary,
        &[corner, centre + (corner - centre) * 1.5],
    );
    let resized = h.app.current().sketch.displayed_reference().unwrap();
    assert!((resized.width_mm - 24.).abs() < 0.1, "{resized:?}");
    drag_camera(
        &mut h,
        egui::PointerButton::Primary,
        &[centre, centre + egui::vec2(24., 12.)],
    );
    let moved = h.app.current().sketch.displayed_reference().unwrap();
    assert!((moved.frame.origin_mm[0] - 19.).abs() < 0.1, "{moved:?}");
    assert!((moved.frame.origin_mm[1] - 8.).abs() < 0.1);
    assert_eq!(h.app.current().sketch.camera, pane.0);
    h.click_label("U");
    h.click_label("Rotate");
    h.click_label("Apply");
    wait_scene(&mut h, 1);
    let saved = raster::read(
        raster::images(h.app.current().session.document())
            .next()
            .unwrap(),
    )
    .unwrap();
    assert!(saved.placement.frame.normal()[2].abs() < 1e-6);
    h.app.current_mut().sketch.camera.yaw += 0.7;
    h.app.current_mut().sketch.camera.pitch -= 0.5;
    h.frame(vec![]);
    assert_eq!(
        h.app.current().sketch.displayed_reference(),
        Some(saved.placement)
    );
}

#[test]
fn spatial_workplane_keeps_native_tools_on_an_oblique_view_and_reopens() {
    use multicad_core::{constraint_sketch::source::Source, model::spatial};
    let mut h = choose_sketch_from_common_ribbon("3D");
    h.click_label("View");
    let eye = h.app.current().sketch.camera.basis()[2];
    h.click_label("Draw on plane");
    let id = h.app.current().sketch.selected.unwrap();
    let doc = h.app.current().session.document();
    let owner = spatial::workplane_owner(&doc.get(id).unwrap().data).unwrap();
    let name = doc.get(id).unwrap().name.clone();
    let (_, frame, _) = Source::read(doc, id).unwrap();
    assert!(multicad_core::sketch::dot(frame.n, eye.map(f64::from)) > 0.99999);
    for tool in DrawTool::ALL {
        assert!(h.app.enabled(Command::Draw(tool)), "{tool:?}");
    }
    for op in crate::sketch_operations::OperationTool::ALL {
        assert!(h.app.enabled(Command::SketchOperation(op)), "{op:?}");
    }
    for input in [
        "rect 0 0 40 20",
        "pick point 2",
        "sketch-fillet 3",
        "pick point 1",
        "sketch-chamfer 2",
        "line 45 0 50 0",
        "circle 60 0 5",
        "arc 100 0 110 0 100 10 cw",
        "polyline 200 0 220 0 220 10 closed",
        "spline 250 0 260 30 270 0 280 10",
        "rect-center 300 0 305 5",
        "rect-center2 350 0 355 5 345 5",
        "rect3 380 0 390 0 395 5",
        "circle2 400 0 410 0 8",
        "circle3 430 0 440 0 435 5",
        "text 450 20 5 Machine base",
    ] {
        // Publish the previous command revision before testing worker readiness.
        h.frame(vec![]);
        h.until("evaluated spatial profile", |app| {
            app.current().sketch.solved_for_tests(id).is_some()
        });
        h.app.submit_line(input.into());
        assert!(!h.app.message_error, "{input}: {}", h.app.message);
    }
    let before =
        Source::read_for_evaluation(h.app.current().session.document(), id, h.revision(), None)
            .unwrap();
    assert!(before.0.sketch.curves.len() > 25);
    h.click_label("Finish sketch");
    let revision = h.revision();
    h.click_label("Apply");
    assert_eq!(h.revision(), revision);
    h.click_label("Edit 3D sketch");
    h.click_label(&format!("Edit {name}"));
    assert_eq!(h.app.current().sketch.selected, Some(id));
    let doc = h.app.current().session.document();
    assert_eq!(
        Source::read_for_evaluation(doc, id, h.revision(), None).unwrap(),
        before
    );
    assert_eq!(
        spatial::workplane_owner(&doc.get(id).unwrap().data),
        Some(owner)
    );
}

#[test]
fn sketch_text_pointer_drag_and_live_draft_in_planar_and_spatial_views() {
    use super::sketch_select_tests::SketchHarness;
    for spatial in [false, true] {
        let mut s = if spatial {
            let mut h = choose_sketch_from_common_ribbon("3D");
            h.click_label("View");
            h.click_label("Draw on plane");
            SketchHarness { h }
        } else {
            SketchHarness::new()
        };
        s.settle();
        s.tool(DrawTool::Text);
        s.h.type_into_field("Text content", "H");
        s.click([0., 0.], egui::Vec2::ZERO);
        let original = s.source().sketch.texts[0].clone();
        let revision = s.h.revision();
        s.h.type_into_field("Text content", "HHHHH");
        let mut extended = original.clone();
        extended.style.text = "HHHHH".into();
        let extra = extended.contours().unwrap()[4].poles[0];
        assert!(
            s.highlighted_at(extra),
            "draft appears while typing, spatial={spatial}"
        );
        assert_eq!(
            s.source().sketch.texts.as_slice(),
            std::slice::from_ref(&original)
        );
        s.h.click_label("Cancel");
        s.settle();
        s.h.click_label("Text 1 “H”");
        s.settle();
        let from = s.screen(original.style.position_mm);
        let dest = [12., 8.];
        let to = s.screen(dest);
        let event = |pos, pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        s.h.frame(vec![egui::Event::PointerMoved(from), event(from, true)]);
        s.h.frame(vec![egui::Event::PointerMoved(to)]);
        assert_eq!(s.h.revision(), revision);
        let mut moved = original.clone();
        moved.style.position_mm = dest;
        assert!(
            s.highlighted_at(moved.contours().unwrap()[0].poles[0]),
            "drag preview spatial={spatial}"
        );
        s.h.frame(vec![event(to, false)]);
        s.settle();
        assert_eq!(
            s.h.revision(),
            revision + 1,
            "drag commits once spatial={spatial}"
        );
        let after = s.source().sketch.texts[0].clone();
        assert_eq!(original.id, after.id);
        for (a, b) in after.style.position_mm.into_iter().zip(dest) {
            assert!((a - b).abs() < 0.001, "{a} {b}");
        }
        s.h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        s.settle();
        assert_eq!(s.source().sketch.texts, [original]);
    }
}

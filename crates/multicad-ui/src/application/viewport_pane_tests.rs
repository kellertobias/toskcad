//! Full application replays for the shared source and independent viewport cameras.
use super::{ui_harness::Harness, *};
use crate::{camera::Camera, viewport::Scene};
use multicad_core::model::{self, PrimitiveParameters, PrimitiveRequest};

fn stock_parts() -> (Document, [EntityId; 2]) {
    let mut session = Session::new(Document::new("Viewport pane stock").unwrap()).unwrap();
    let parts =
        [("Near stock", [0., 0., 0.]), ("Far stock", [72., 39., 0.])].map(|(name, origin)| {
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
    h.click_label("Viewport layout");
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

fn pointer_button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Default::default(),
    }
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

#[test]
fn viewport_layouts_paint_each_reference_camera_and_navigation_stays_local() {
    let (document, _) = stock_parts();
    let mut h = Harness::new(document.clone());
    let four = choose_layout(&mut h, "Four views", 4);
    assert_eq!(
        four.iter().filter(|(camera, _)| camera.perspective).count(),
        1
    );
    let front = orthographic_index(&four, 1);
    let _side = orthographic_index(&four, 0);
    let top = orthographic_index(&four, 2);
    let labels = h.texts();
    for label in ["Perspective", "Front", "Side", "Top"] {
        assert!(labels.iter().any(|text| text == label), "missing {label}");
    }
    assert_scene_callbacks(&mut h);

    let start = four[top].1.center() - egui::vec2(36., 28.);
    let button = egui::PointerButton::Middle;
    h.frame(vec![
        egui::Event::PointerMoved(start),
        pointer_button(start, button, true),
    ]);
    h.frame(vec![egui::Event::PointerMoved(four[front].1.center())]);
    for step in 1..=4 {
        h.frame(vec![egui::Event::PointerMoved(
            start + egui::vec2(8., 4.) * step as f32,
        )]);
    }
    let end = start + egui::vec2(32., 16.);
    h.frame(vec![pointer_button(end, button, false)]);
    h.frame(vec![]);
    let panned = h.app.current().sketch.viewport_panes_for_tests();
    assert_ne!(panned[top].0.target, four[top].0.target);
    assert_eq!(panned[top].0.basis(), four[top].0.basis());

    h.frame(vec![
        egui::Event::PointerMoved(end),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0., 2.),
            modifiers: Default::default(),
            phase: egui::TouchPhase::Move,
        },
    ]);
    h.frame(vec![]);
    let zoomed = h.app.current().sketch.viewport_panes_for_tests();
    assert!(zoomed[top].0.scale > panned[top].0.scale);
    for (index, before) in four.iter().enumerate().filter(|(index, _)| *index != top) {
        assert_eq!(panned[index].0, before.0, "panning changed another pane");
        assert_eq!(zoomed[index].0, before.0, "zooming changed another pane");
    }
    h.click_label("Top");
    h.click_label("Bottom");
    h.frame(vec![]);
    let reoriented = h.app.current().sketch.viewport_panes_for_tests();
    assert_eq!(reoriented[top].0.basis()[2], [0., 0., -1.]);
    for (index, before) in zoomed.iter().enumerate().filter(|(index, _)| *index != top) {
        assert_eq!(
            reoriented[index].0, before.0,
            "orientation changed another pane"
        );
    }
    for (name, count) in [("Three views", 3), ("Two views", 2)] {
        choose_layout(&mut h, name, count);
        assert_scene_callbacks(&mut h);
    }
    let one = choose_layout(&mut h, "Single view", 1);
    assert_scene_callbacks(&mut h);
    assert!(one[0].0.scale.is_finite() && one[0].0.scale > 0.);
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 0);
}

#[test]
fn secondary_pane_picks_share_one_checked_edit_and_undo_history() {
    let (document, parts) = stock_parts();
    let mut h = Harness::new(document.clone());
    let views = choose_layout(&mut h, "Four views", 4);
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
    let views = choose_layout(&mut h, "Four views", 4);
    let top = orthographic_index(&views, 2);
    let front = orthographic_index(&views, 1);
    let side = orthographic_index(&views, 0);
    h.click_at(in_pane(views[top], [15., 10., 10.]));
    assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[0]));
    h.click_label("Add Sketch");
    h.until("the attached sketch editor", |app| {
        app.current().sketch.editing
    });
    let sketch = h.app.current().sketch.selected.unwrap();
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
    let views = choose_layout(&mut h, "Four views", 4);
    let top = orthographic_index(&views, 2);
    let front = orthographic_index(&views, 1);
    let side = orthographic_index(&views, 0);
    h.click_label("Metal");
    h.click_label("Frame");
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

//! Normal Model Move drags use native panel geometry and one canonical Apply.
use super::{ui_harness::Harness, *};
use crate::camera::Camera;
use multicad_core::{
    materials::{Grain, LibraryDefinition, Stock, StockKind, prepare_library},
    model::{self, length},
};
use multicad_precision::PortableMath as _;
use std::{collections::BTreeSet, sync::Arc};

const SNAP_LABEL: &str = "Panel edges aligned";
const GEOMETRY_TOLERANCE: f64 = 1e-7;

type Point = [f64; 3];

fn panels(
    moving_plane: model::PanelPlane,
    moving_origin: Point,
    moving_size: [f64; 2],
    fixed_origin: Point,
    rotate_degrees: f64,
) -> (Document, EntityId, EntityId) {
    let mut session = Session::new(Document::new("Panel edge snap").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let material = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: material.id,
        paneling: None,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 1000.,
            width_mm: 1000.,
            grain: Grain::AlongLength,
        },
    })
    .entity(EntityId::new(), "Birch ply 18 mm")
    .unwrap();
    let stock_id = stock.id;
    let prepared = prepare_library(&session, 0, actor(), &[material, stock]).unwrap();
    session.commit(prepared).unwrap();
    let [moving, fixed] = [
        ("Moving panel", moving_plane, moving_origin, moving_size),
        (
            "Fixed panel",
            model::PanelPlane::Xy,
            fixed_origin,
            [160., 96.],
        ),
    ]
    .map(|(name, plane, origin, [u, v])| {
        let panel = model::PanelRequest::new(
            name,
            model::PanelDefinition {
                output: model::BodyOutput {
                    body: Default::default(),
                },
                source: model::PanelSource::Rectangle {
                    stock: stock_id,
                    plane,
                    origin: origin.map(length),
                    length: length(u),
                    width: length(v),
                },
                grain: model::GrainAxis::U,
                edges: Default::default(),
                oversize: None,
            },
        );
        let prepared = model::prepare_panel(&session, session.revision(), actor(), &panel).unwrap();
        session.commit(prepared.prepared).unwrap();
        if rotate_degrees != 0. {
            let request = model::TransformRequest::new(
                model::BodyInput {
                    body: panel.body,
                    producer: panel.feature,
                },
                model::NumericTransform {
                    angle: model::angle(rotate_degrees),
                    ..Default::default()
                },
            );
            let prepared =
                model::prepare_transform(&session, session.revision(), actor(), &request).unwrap();
            session.commit(prepared.prepared).unwrap();
        }
        panel.body
    });
    (session.document().clone(), moving, fixed)
}

fn move_window(source: &Document) -> Harness {
    let mut h = Harness::with_size(source.clone(), egui::vec2(1440., 960.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Common");
    h.click_label("Moving panel");
    h.click_label("Move / Copy");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW + 0.24,
        pitch: 0.88,
        scale: 2.5,
        target: [0., 0., 22.],
        ..Camera::default()
    };
    h.frame(vec![]);
    h
}

fn checked(h: &mut Harness) -> Arc<crate::viewport::Scene> {
    h.until("the checked native Move result", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

fn apply(h: &mut Harness) -> Arc<crate::viewport::Scene> {
    let revision = h.revision() + 1;
    h.click_label("Apply");
    h.until("the committed native Move result", |app| {
        let p = app.current();
        p.session.revision() == revision && p.scene.is_current(p.session.document().id(), revision)
    });
    h.app.current().scene.visible().unwrap().clone()
}

fn shaft(out: &egui::FullOutput, color: egui::Color32) -> [egui::Pos2; 2] {
    out.shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color && points[0].distance(points[1]) > 25. =>
            {
                Some(*points)
            }
            _ => None,
        })
        .expect("the painted translation arrow")
}

#[derive(Clone, Copy)]
enum MoveHandle {
    X,
    Z,
    Xy,
}

fn drag(h: &mut Harness, handle: MoveHandle, raw: Point, expect_snap: bool) {
    use egui::{Color32, Event, Modifiers, PointerButton, epaint::ColorMode};
    h.frame(vec![Event::PointerGone]);
    let out = h.render(vec![]);
    let start = match handle {
        MoveHandle::X | MoveHandle::Z => {
            let color = match handle {
                MoveHandle::X => Color32::from_rgb(194, 55, 61),
                MoveHandle::Z => Color32::from_rgb(52, 112, 211),
                MoveHandle::Xy => unreachable!(),
            };
            let [from, to] = shaft(&out, color);
            from.lerp(to, 0.9)
        }
        MoveHandle::Xy => {
            let points = out
                .shapes
                .iter()
                .find_map(|clip| match &clip.shape {
                    egui::Shape::Path(path)
                        if path.closed
                            && path.points.len() == 4
                            && matches!(path.stroke.color, ColorMode::Solid(color)
                            if color == Color32::from_rgb(52, 112, 211)) =>
                    {
                        Some(&path.points)
                    }
                    _ => None,
                })
                .expect("the painted Move in XY plane handle");
            points[0].lerp(points[2], 0.5)
        }
    };
    out.drop_without_applying_deltas();
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let project = |point: Point| {
        let [x, y, _] = sketch.camera.project(point.map(|n| n as f32), viewport);
        egui::pos2(x, y)
    };
    let end = start + (project(raw) - project([0.; 3]));
    assert!(viewport.contains(start) && viewport.contains(end));
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![Event::PointerMoved(start)]);
    h.frame(vec![button(start, true)]);
    for step in 1..=4 {
        h.frame(vec![Event::PointerMoved(start.lerp(end, step as f32 / 4.))]);
    }
    let out = h.render(vec![]);
    let aligned = out.shapes.iter().any(
        |clip| matches!(&clip.shape, egui::Shape::Text(text) if text.galley.text() == SNAP_LABEL),
    );
    let guides = [
        Color32::from_rgb(46, 209, 184),
        Color32::from_rgb(252, 205, 105),
    ]
    .map(|color| {
        out.shapes.iter().any(|clip| {
            matches!(&clip.shape,
            egui::Shape::LineSegment { points, stroke }
                if stroke.color == color && points[0].distance(points[1]) > 2.)
        })
    });
    out.drop_without_applying_deltas();
    assert_eq!(
        aligned, expect_snap,
        "panel edge confirmation at the current pointer"
    );
    assert_eq!(
        guides, [expect_snap; 2],
        "both edges are marked during the drag"
    );
    h.frame(vec![button(end, false)]);
}

fn assert_point(actual: Point, expected: Point) {
    assert!(
        actual
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= GEOMETRY_TOLERANCE),
        "expected {expected:?}, got {actual:?}"
    );
}

fn assert_moved(
    original: &crate::viewport::Scene,
    preview: &crate::viewport::Scene,
    applied: &crate::viewport::Scene,
    moving: EntityId,
    fixed: EntityId,
    delta: Point,
) {
    let initial = original.native_instance_bounds(moving).unwrap();
    let staged = preview.native_instance_bounds(moving).unwrap();
    let saved = applied.native_instance_bounds(moving).unwrap();
    for ((start, stage), end) in initial.into_iter().zip(staged).zip(saved) {
        assert_point(stage, std::array::from_fn(|i| start[i] + delta[i]));
        assert_point(end, stage);
    }
    let bounds = original.native_instance_bounds(fixed);
    assert_eq!(preview.native_instance_bounds(fixed), bounds);
    assert_eq!(applied.native_instance_bounds(fixed), bounds);
}

#[test]
fn one_axis_snap_keeps_both_locked_coordinates_at_the_previewed_pose() {
    let (source, moving, fixed) = panels(
        model::PanelPlane::Yz,
        [-23.25, 0., 0.],
        [96., 100.],
        [0.; 3],
        0.,
    );
    let mut h = move_window(&source);
    let original = h.app.current().scene.visible().unwrap().clone();
    drag(&mut h, MoveHandle::X, [22.6, 0., 0.], true);
    let moved = checked(&mut h);
    assert!(h.texts().iter().any(|label| label == SNAP_LABEL));
    assert_eq!(h.app.current().session.document(), &source);
    let applied = apply(&mut h);
    assert_moved(&original, &moved, &applied, moving, fixed, [23.25, 0., 0.]);
}

#[test]
fn xy_handle_can_align_two_coordinates_and_cannot_override_the_locked_normal() {
    for (z, snap) in [(8., true), (26., false)] {
        let (source, moving, fixed) = panels(
            model::PanelPlane::Yz,
            [-23.25, -21.75, z],
            [96., 100.],
            [0., 0., 4.],
            0.,
        );
        let mut h = move_window(&source);
        // Look from the positive-Y side so the XY and ZX handles project to
        // opposite sides of the arrow. Their painted centers can otherwise overlap.
        h.app.current_mut().sketch.camera.yaw = 0.;
        h.frame(vec![]);
        let original = h.app.current().scene.visible().unwrap().clone();
        drag(&mut h, MoveHandle::Xy, [22.6, 21.2, 0.], snap);
        let preview = checked(&mut h);
        assert_eq!(h.app.current().session.document(), &source);
        let applied = apply(&mut h);
        if snap {
            assert_moved(
                &original,
                &preview,
                &applied,
                moving,
                fixed,
                [23.25, 21.75, 0.],
            );
        } else {
            let before = original.native_instance_bounds(moving).unwrap()[0];
            let after = preview.native_instance_bounds(moving).unwrap()[0];
            let delta = std::array::from_fn(|i| after[i] - before[i]);
            assert!(delta[0] > 10. && delta[1] > 10.);
            assert!(delta[2].abs() <= GEOMETRY_TOLERANCE);
            assert!((delta[0] - 23.25).abs() > 0.1 || (delta[1] - 21.75).abs() > 0.1);
            assert_moved(&original, &preview, &applied, moving, fixed, delta);
        }
    }
}

#[test]
fn rotated_object_axis_snaps_without_rotating_or_resizing_then_joins_the_panel() {
    let degrees = 30_f64;
    let (sin, cos) = degrees.to_radians().portable_sin_cos();
    let (source, moving, fixed) = panels(
        model::PanelPlane::Yz,
        [-23.25, 0., 0.],
        [96., 100.],
        [0.; 3],
        degrees,
    );
    let mut h = move_window(&source);
    let original = h.app.current().scene.visible().unwrap().clone();
    h.right_click_label("Transform gizmo · World coordinates · right-click to choose axes");
    h.click_label("Object");
    h.frame(vec![]);
    drag(&mut h, MoveHandle::Z, [22.6 * cos, 22.6 * sin, 0.], true);
    let preview = checked(&mut h);
    assert_eq!(h.app.current().session.document(), &source);
    let applied = apply(&mut h);
    assert_moved(
        &original,
        &preview,
        &applied,
        moving,
        fixed,
        [23.25 * cos, 23.25 * sin, 0.],
    );

    let project = h.app.current();
    let document = project.session.document();
    let moved = model::read_transform(document, applied.source_producer(moving).unwrap()).unwrap();
    let pose = moved
        .parameters
        .resolve(project.session.parameters())
        .unwrap();
    assert_eq!(pose.rotation, [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
    let native = multicad_model::Compiler::default()
        .compile(document, project.session.revision())
        .unwrap();
    let volume = native.solid(moving).unwrap().volume_mm3().unwrap();
    assert!(
        (volume - 96. * 100. * 18.).abs() < 1e-5,
        "native panel volume {volume}"
    );

    h.click_label("Wood");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([moving, fixed]));
    h.click_label("Joint");
    h.click_label("Fingers");
    h.type_into_field("Fit", "0");
    let joint_preview = checked(&mut h);
    let joint_saved = apply(&mut h);
    assert_eq!(
        joint_preview.native_instance_bounds(moving),
        joint_saved.native_instance_bounds(moving)
    );
    let document = h.app.current().session.document();
    let joint = model::panel_joints(document).next().unwrap();
    let model::PanelJointKind::Finger { fit, .. } =
        model::read_panel_joint(document, joint.id).unwrap().kind
    else {
        panic!("the saved joint has fingers");
    };
    assert_eq!(fit, length(0.));
    assert_eq!(model::panel_joint_cuts(document).count(), 2);
    let native = multicad_model::Compiler::default()
        .compile(document, h.revision())
        .unwrap();
    let combined_volume: f64 = [moving, fixed]
        .into_iter()
        .map(|part| native.solid(part).unwrap().volume_mm3().unwrap())
        .sum();
    // The pair removes exactly one copy of the overlapping stock.
    let expected_union = (160. * 96. + 96. * 100. - 18. * 96.) * 18.;
    assert!(
        (combined_volume - expected_union).abs() < 1e-5,
        "finished panel volume {combined_volume}, expected {expected_union} mm³"
    );
}

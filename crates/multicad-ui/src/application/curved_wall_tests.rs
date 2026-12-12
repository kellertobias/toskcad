use super::ui_harness::Harness;
use super::*;
use crate::camera::Camera;
use multicad_core::{
    model::{self, WallRoute},
    sketch::Geometry,
};

#[path = "../../../multicad-model/tests/support/curved_wall.rs"]
pub(super) mod fixture;
use fixture::{ARC_START, CIRCLE_CENTER, CIRCLE_RADIUS, POLES, START, authored_sketch};

const ARC_THROUGH: [f64; 2] = [3100., 700.];

fn noisy_sketch() -> (Document, EntityId, [EntityId; 3], EntityId) {
    let mut session = Session::new(Document::new("Wall route").unwrap()).unwrap();
    let (sketch, ids, _, circle) = authored_sketch(&mut session);
    (session.document().clone(), sketch, ids, circle)
}

fn open_wall(document: Document, [x, y]: [f32; 2]) -> Harness {
    let mut h = Harness::with_size(document, egui::vec2(1440., 1000.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    if !h.app.current().sketch.architecture_recall().plan {
        h.click_label("3D");
    }
    assert!(h.app.current().sketch.architecture_recall().plan);
    h.click_label("Wall");
    assert!(h.modeling());
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [x, y, 0.],
        scale: 0.13,
        ..Default::default()
    };
    h.frame(vec![]);
    h
}

fn click_plan(h: &mut Harness, [x, y]: [f64; 2]) {
    let sketch = &h.app.current().sketch;
    let view = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([x as f32, y as f32, 0.], view);
    let pixel = egui::pos2(x, y);
    assert!(view.contains(pixel));
    h.click_at(pixel);
}

fn apply_wall(h: &mut Harness) -> (model::WallDefinition, [[f64; 3]; 2]) {
    let revision = h.revision();
    let original = h.app.current().session.document().clone();
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked curved wall preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
            || project.sketch.model_for_tests().error().is_some()
    });
    let project = h.app.current();
    assert!(
        project
            .sketch
            .model_can_apply(&project.session, &project.resources),
        "wall preview: {:?}",
        project.sketch.model_for_tests().error()
    );
    assert_eq!(project.session.document(), &original);
    h.click_label("Apply");
    h.until("the applied wall and refreshed native geometry", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
    let project = h.app.current();
    let document = project.session.document();
    let wall = model::walls(document).next().unwrap();
    let definition = model::read_wall(document, wall.id).unwrap();
    let bounds = project
        .scene
        .visible()
        .unwrap()
        .native_instance_bounds(definition.output.body)
        .unwrap();
    (definition, bounds)
}

#[test]
fn wall_route_icons_identify_each_workflow_in_the_inspector() {
    let mut h = open_wall(
        Document::new("Wall inspector routes").unwrap(),
        [2200., 800.],
    );
    h.ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    let icons = ["Straight path", "Draw curved path", "New sketch path"];
    let assert_icons = |h: &mut Harness, selected| {
        let output = h.render(vec![]);
        let tree = output.platform_output.accesskit_update.as_ref().unwrap();
        let mut center = egui::Pos2::ZERO;
        for label in icons {
            let node = tree
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.label() == Some(label)
                        && node.role() == egui::accesskit::Role::RadioButton)
                        .then_some(node)
                })
                .unwrap_or_else(|| panic!("missing route icon {label}"));
            let bounds = node.bounds().unwrap();
            assert!((bounds.x1 - bounds.x0 - 30.).abs() < 1.);
            assert!((bounds.y1 - bounds.y0 - 30.).abs() < 1.);
            assert_eq!(
                node.toggled() == Some(egui::accesskit::Toggled::True),
                label == selected
            );
            if label == selected {
                center = egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                );
            }
        }
        output.drop_without_applying_deltas();
        h.frame(vec![egui::Event::PointerGone]);
        for _ in 0..8 {
            h.frame(vec![]);
        }
        h.frame(vec![egui::Event::PointerMoved(center)]);
        assert!(
            h.texts().iter().any(|label| label == selected),
            "missing route tooltip for {selected}"
        );
        h.frame(vec![egui::Event::PointerGone]);
    };
    assert_icons(&mut h, "Straight path");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Layout"));
    assert!(labels.iter().any(|label| label == "Construction"));
    assert!(
        labels
            .iter()
            .any(|label| label.contains("hosting level and alignment"))
    );
    assert!(
        labels
            .iter()
            .any(|label| label.contains("thickness and height"))
    );
    assert!(!labels.iter().any(|label| matches!(
        label.as_str(),
        "Corner 1" | "Corner 2" | "Add door" | "Add window"
    )));

    let output = h.render(vec![]);
    let sketch_route = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(id, node)| (node.label() == Some("New sketch path")).then_some(*id))
        .unwrap();
    output.drop_without_applying_deltas();
    h.frame(vec![egui::Event::AccessKitActionRequest(
        egui::accesskit::ActionRequest {
            action: egui::accesskit::Action::Focus,
            target_node: sketch_route,
            target_tree: egui::accesskit::TreeId::ROOT,
            data: None,
        },
    )]);
    h.key(egui::Key::Enter);
    assert_icons(&mut h, "New sketch path");
    assert!(
        h.texts()
            .iter()
            .any(|label| label.contains("one horizontal sketch"))
    );
    h.click_label("Draw curved path");
    assert_icons(&mut h, "Draw curved path");
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Click the start of the route")
    );
    h.click_label("Straight path");
    assert_icons(&mut h, "Straight path");
    assert!(h.texts().iter().any(|label| label == "Finish"));
    click_plan(&mut h, [600., 600.]);
    click_plan(&mut h, [2800., 600.]);
    h.key(egui::Key::Enter);
    let (wall, _) = apply_wall(&mut h);
    assert!(wall.route.is_none());
    assert_eq!(wall.path.len(), 2);
}

#[test]
fn wall_route_picks_only_the_required_sketch_curves_and_draws_the_same_mixed_path() {
    let (document, sketch, ids, _) = noisy_sketch();
    let mut selected = open_wall(document.clone(), [2900., 1800.]);
    selected.click_label("New sketch path");
    for point in [[1500., 500.], ARC_THROUGH, [3937.5, 2600.]] {
        click_plan(&mut selected, point);
    }
    let (linked, linked_bounds) = apply_wall(&mut selected);
    assert_eq!(
        linked.route,
        Some(WallRoute::Sketch {
            sketch,
            curves: ids.to_vec()
        })
    );

    let mut direct = open_wall(document, [2900., 1800.]);
    direct.click_label("Draw curved path");
    click_plan(&mut direct, START);
    click_plan(&mut direct, ARC_START);
    direct.click_label("Arc");
    click_plan(&mut direct, ARC_THROUGH);
    click_plan(&mut direct, POLES[0]);
    direct.click_label("Spline");
    for pole in POLES.into_iter().skip(1) {
        click_plan(&mut direct, pole);
    }
    direct.click_label("Finish spline");
    let (wall, drawn_bounds) = apply_wall(&mut direct);
    let Some(WallRoute::Drawn { curves }) = wall.route else {
        panic!("the wall should persist the drawn curves");
    };
    assert!(matches!(
        curves.as_slice(),
        [
            Geometry::Line { .. },
            Geometry::Arc { .. },
            Geometry::BSpline { .. }
        ]
    ));
    for (a, b) in linked_bounds
        .into_iter()
        .flatten()
        .zip(drawn_bounds.into_iter().flatten())
    {
        assert!(
            (a - b).abs() < 0.1,
            "linked versus drawn wall bounds: {linked_bounds:?} {drawn_bounds:?}"
        );
    }
}

#[test]
fn wall_route_selects_one_full_circle_from_a_sketch_with_other_curves() {
    let (document, sketch, _, circle) = noisy_sketch();
    let mut h = open_wall(document, CIRCLE_CENTER.map(|coordinate| coordinate as f32));
    h.click_label("New sketch path");
    click_plan(&mut h, [CIRCLE_CENTER[0], CIRCLE_CENTER[1] + CIRCLE_RADIUS]);
    let (wall, bounds) = apply_wall(&mut h);
    assert_eq!(
        wall.route,
        Some(WallRoute::Sketch {
            sketch,
            curves: vec![circle]
        })
    );
    assert!(bounds[0][0] < CIRCLE_CENTER[0] - CIRCLE_RADIUS);
    assert!(bounds[1][0] > CIRCLE_CENTER[0] + CIRCLE_RADIUS);
    assert!(bounds[0][1] < CIRCLE_CENTER[1] - CIRCLE_RADIUS);
    assert!(bounds[1][1] > CIRCLE_CENTER[1] + CIRCLE_RADIUS);

    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([wall.output.body].into_iter().collect());
    h.frame(vec![]);
    let document = h.app.current().session.document();
    let feature = model::walls(document).next().unwrap().id;
    let edit_label = format!(
        "Edit {}",
        crate::model_tree::feature_operation(document, feature)
    );
    // Finishing the scene and sketch jobs removes their inspector status rows.
    h.until("the saved wall edit and its current sketch", |app| {
        let project = app.current();
        let editor = &project.sketch;
        project
            .scene
            .is_current(project.session.document().id(), project.session.revision())
            && !project.scene.pending()
            && !editor.sketch_evaluation_pending()
            && editor.solved_for_tests(sketch).is_some()
            && editor.feature_edit_ready(&project.session, &project.scene, feature)
    });
    h.click_label(&edit_label);
    let project = h.app.current();
    let Some(crate::modeling::ModelRequest::Wall(edit)) = project
        .sketch
        .model_for_tests()
        .request_for_tests(&project.session)
    else {
        panic!(
            "saved wall editor did not open: {}",
            project.sketch.status_message()
        );
    };
    assert_eq!(edit.edit_id(), Some(feature));
    assert_eq!(edit.wall.route, wall.route);
    h.click_label("Right");
    let (shifted, shifted_bounds) = apply_wall(&mut h);
    assert_eq!(shifted.route, wall.route);
    assert_eq!(shifted.output.body, wall.output.body);
    assert_eq!(shifted.justification, Some(model::Justification::Right));
    assert!(shifted_bounds[1][0] > bounds[1][0]);
}

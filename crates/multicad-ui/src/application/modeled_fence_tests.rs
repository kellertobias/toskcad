use super::*;
use super::{curved_wall_tests::fixture as route, ui_harness::Harness};
use crate::camera::Camera;
use multicad_core::{
    model::{self, RigidPose, WallRoute},
    sketch::Geometry,
};

#[path = "../../../multicad-model/tests/support/modeled_fence.rs"]
mod section;

fn open_fence(document: Document, [x, y]: [f32; 2]) -> Harness {
    let mut h = Harness::with_size(document, egui::vec2(1440., 1000.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    h.click_label("Landscaping");
    if !h.app.current().sketch.architecture_recall().plan {
        h.click_label("3D");
    }
    h.click_label("Fence");
    h.click_label("Modeled section");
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

fn click_inspector(h: &mut Harness, label: &str) {
    let start = h.app.current().sketch.viewport_rect.unwrap().max.x;
    let frame = h.render(vec![]);
    let click = frame
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter(|(_, node)| node.label() == Some(label))
        .filter_map(|(_, node)| node.bounds())
        .find(|bounds| bounds.x0 as f32 >= start)
        .map(|r| egui::pos2(((r.x0 + r.x1) * 0.5) as f32, ((r.y0 + r.y1) * 0.5) as f32))
        .or_else(|| {
            frame
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => {
                        let center = text.pos + text.galley.size() * 0.5;
                        (center.x >= start && clipped.clip_rect.contains(center)).then_some(center)
                    }
                    _ => None,
                })
        });
    frame.drop_without_applying_deltas();
    h.click_at(click.unwrap_or_else(|| panic!("missing Fence inspector control {label}")));
}

fn choose_section(h: &mut Harness) {
    click_inspector(h, "Choose a section");
    h.frame(vec![]);
    click_inspector(h, section::SECTION_NAME);
}

fn click_route(h: &mut Harness, [x, y]: [f64; 2]) {
    let sketch = &h.app.current().sketch;
    let rect = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([x as f32, y as f32, 0.], rect);
    let pixel = egui::pos2(x, y);
    assert!(rect.contains(pixel));
    h.click_at(pixel);
}

fn apply_fence(
    h: &mut Harness,
    component: EntityId,
) -> (model::ModeledFenceDefinition, Vec<RigidPose>) {
    let revision = h.revision();
    let original = h.app.current().session.document().clone();
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked modeled fence preview", |app| {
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
        "fence preview: {:?}",
        project.sketch.model_for_tests().error()
    );
    assert_eq!(project.session.document(), &original);
    h.click_label("Apply");
    h.until("the applied modeled fence and rebuilt scene", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
    let project = h.app.current();
    let document = project.session.document();
    let (record, definition, members) = document
        .entities()
        .find_map(|entity| {
            let EntityData::Assembly { instances } = &entity.data else {
                return None;
            };
            let record = model::modeled_fence_for_assembly(document, entity.id)?;
            Some((
                record,
                model::read_modeled_fence(document, record).unwrap(),
                instances,
            ))
        })
        .unwrap();
    assert_eq!(definition.component, component);
    let poses = members.iter().map(|&id| {
        assert!(matches!(document.get(id).unwrap().data, EntityData::Instance { component: source, .. } if source == component));
        model::resolve_instance_pose(document, id, project.session.parameters()).unwrap()
    }).collect();
    let scene = project.scene.visible().unwrap();
    assert!(
        scene
            .modeled_fence_evaluation(record)
            .unwrap()
            .stale
            .is_none()
    );
    assert!(
        scene
            .assembly_evaluation()
            .unwrap()
            .leaves
            .iter()
            .any(|leaf| leaf.path.root == definition.assembly)
    );
    (definition, poses)
}

#[test]
fn modeled_fence_reuses_the_section_for_a_selected_or_drawn_mixed_route() {
    let mut session = Session::new(Document::new("Modeled fence routes").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    let (sketch, ids, _, _) = route::authored_sketch(&mut session);
    let document = session.document().clone();

    let mut linked = open_fence(document.clone(), [2900., 1800.]);
    choose_section(&mut linked);
    linked.click_label("Use sketch path");
    for point in [[1500., 500.], [3100., 700.], [3937.5, 2600.]] {
        click_route(&mut linked, point);
    }
    assert!(
        linked
            .texts()
            .iter()
            .any(|text| text.contains("has an end gap"))
    );
    let (first, chosen_poses) = apply_fence(&mut linked, component);
    assert_eq!(
        first.route,
        WallRoute::Sketch {
            sketch,
            curves: ids.to_vec()
        }
    );
    assert!(chosen_poses.len() >= 4);
    assert!(
        chosen_poses
            .iter()
            .any(|pose| pose.rotation[0][1].abs() > 0.1)
    );

    let mut drawn = open_fence(document, [2900., 1800.]);
    choose_section(&mut drawn);
    drawn.click_label("Draw curved route");
    click_route(&mut drawn, route::START);
    click_route(&mut drawn, route::ARC_START);
    drawn.click_label("Arc");
    click_route(&mut drawn, [3100., 700.]);
    click_route(&mut drawn, route::POLES[0]);
    drawn.click_label("Spline");
    for pole in route::POLES.into_iter().skip(1) {
        click_route(&mut drawn, pole);
    }
    drawn.click_label("Finish spline");
    let (second, drawn_poses) = apply_fence(&mut drawn, component);
    assert!(matches!(second.route, WallRoute::Drawn { curves }
        if matches!(curves.as_slice(), [Geometry::Line { .. }, Geometry::Arc { .. }, Geometry::BSpline { .. }])));
    assert_eq!(chosen_poses.len(), drawn_poses.len());
    for (a, b) in chosen_poses.iter().zip(&drawn_poses) {
        assert!(
            a.translation_mm
                .into_iter()
                .zip(b.translation_mm)
                .all(|(a, b)| (a - b).abs() < 0.1)
        );
        assert!(
            a.rotation
                .into_iter()
                .flatten()
                .zip(b.rotation.into_iter().flatten())
                .all(|(a, b)| (a - b).abs() < 1e-4)
        );
    }
}

#[test]
fn modeled_fence_places_a_closed_sketch_circle_and_shows_sections_in_3d() {
    let mut session = Session::new(Document::new("Closed modeled fence").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    let (sketch, _, _, circle) = route::authored_sketch(&mut session);
    let mut h = open_fence(
        session.document().clone(),
        route::CIRCLE_CENTER.map(|v| v as f32),
    );
    choose_section(&mut h);
    h.click_label("Use sketch path");
    let [x, y] = route::CIRCLE_CENTER;
    click_route(&mut h, [x, y + route::CIRCLE_RADIUS]);
    let (definition, poses) = apply_fence(&mut h, component);
    assert_eq!(
        definition.route,
        WallRoute::Sketch {
            sketch,
            curves: vec![circle]
        }
    );
    assert_eq!(poses.len(), 6);
    h.click_label("2D");
    assert!(!h.app.current().sketch.architecture_recall().plan);
    let scene = h.app.current().scene.visible().unwrap();
    let bounds = scene.native_instance_bounds(definition.assembly).unwrap();
    assert!(bounds[0][0] < x - 850. && bounds[1][0] > x + 850.);
    assert!(bounds[0][1] < y - 850. && bounds[1][1] > y + 850.);
    assert!((bounds[1][2] - 680.).abs() < 1e-5);
    let revision = h.revision();
    let feature =
        model::modeled_fence_for_assembly(h.app.current().session.document(), definition.assembly)
            .unwrap();
    h.click_sketch_feature_edit(feature, sketch, "Edit Fence 1");
    assert!(h.modeling());
    assert!(h.texts().iter().any(|label| label == "Selected curves: 1"));
    h.click_label("Cancel");
    assert!(!h.modeling());
    assert_eq!(h.revision(), revision);
}

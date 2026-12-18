use super::ui_harness::Harness;
use super::*;
use crate::{architecture_navigation::Category, camera::Camera, modeling::ModelingTool};
use multicad_core::{
    model,
    plants::{self, PlantKind, PlantTreeDimensions},
    project_file, symbols,
};

fn show_catalog(h: &mut Harness) {
    h.click_label("Add Planting");
    let labels = h.texts();
    for label in [
        "Planting catalog",
        "Generic tree",
        "Generic shrub",
        "Cancel",
    ] {
        assert!(labels.iter().any(|text| text == label), "{labels:?}");
    }
    assert!(!h.modeling());
}

fn place_in_view(h: &mut Harness, point: [f32; 2], plan: bool) {
    assert_eq!(h.app.current().sketch.architecture_recall().plan, plan);
    let ground = [point[0], point[1], 0.];
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW + if plan { 0. } else { 0.45 },
        pitch: if plan {
            std::f32::consts::FRAC_PI_2
        } else {
            0.78
        },
        target: ground,
        scale: 0.055,
        ..Default::default()
    };
    h.frame(vec![]);
    let sketch = &h.app.current().sketch;
    let view = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project(ground, view);
    let screen = egui::pos2(x, y);
    assert!(view.contains(screen));
    h.click_at(screen);
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked native planting preview", |app| {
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
        "planting preview failed: {:?}",
        project.sketch.model_for_tests().error()
    );
    let revision = h.revision();
    h.click_label("Apply");
    h.until("one applied planting edit and refreshed model", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && !project.sketch.model_active()
            && project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
    });
}

fn check_plant(
    h: &Harness,
    kind: PlantKind,
    position: [f64; 2],
    extent: [f64; 2],
    tree: Option<PlantTreeDimensions>,
) -> EntityId {
    let project = h.app.current();
    let document = project.session.document();
    let parameters = project.session.parameters();
    let matches: Vec<_> = document.entities()
        .filter(|entity| matches!(&entity.data, EntityData::Extension { definition, .. } if definition.type_id == symbols::INSTANCE_TYPE))
        .filter_map(|entity| plants::resolve(document, parameters, entity.id).unwrap())
        .filter(|plant| plant.template.kind == kind)
        .collect();
    let [plant] = matches.as_slice() else {
        panic!("expected one placed {kind:?}")
    };
    let [spread, height] = extent;
    assert_eq!([plant.spread_mm, plant.height_mm], [spread, height]);
    assert_eq!(plant.tree_dimensions, tree);
    let position = [position[0], position[1], 0.];
    let pose = model::resolve_instance_pose(document, plant.instance, parameters).unwrap();
    let bounds = project
        .scene
        .visible()
        .unwrap()
        .native_instance_bounds(plant.instance)
        .unwrap();
    let expected = [
        [position[0] - spread / 2., position[1] - spread / 2., 0.],
        [position[0] + spread / 2., position[1] + spread / 2., height],
    ];
    for (actual, expected) in pose.translation_mm.into_iter().zip(position) {
        assert!((actual - expected).abs() < 1e-4, "{pose:?}");
    }
    for (actual, expected) in bounds
        .into_iter()
        .flatten()
        .zip(expected.into_iter().flatten())
    {
        assert!((actual - expected).abs() < 1e-4, "{bounds:?}");
    }
    plant.instance
}

fn edit_plant(h: &mut Harness, instance: EntityId) {
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([instance].into_iter().collect());
    h.frame(vec![]);
    h.click_label("Edit planting");
    assert!(h.modeling());
}

const ROOT_COLOR: egui::Color32 = egui::Color32::from_rgb(157, 181, 108);

fn assert_no_root_guides(h: &mut Harness) {
    let frame = h.render(vec![]);
    assert!(!frame.shapes.iter().any(|clip| {
        matches!(&clip.shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == ROOT_COLOR)
    }));
    frame.drop_without_applying_deltas();
}

fn assert_root_depth_is_painted(h: &mut Harness, plant: EntityId, depth: f64) {
    let space = h.app.current().scene.visible().unwrap().plant_root_spaces()[&plant];
    assert_eq!(space.depth_mm, depth);
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW + 0.55,
        pitch: 0.55,
        target: space.pose.translation_mm.map(|v| v as f32),
        scale: 0.075,
        ..Default::default()
    };
    h.frame(vec![]);
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let ends = [0., -depth].map(|z| {
        let world = space.pose.point([space.diameter_mm / 2., 0., z]);
        let [x, y, _] = sketch.camera.project(world.map(|v| v as f32), viewport);
        egui::pos2(x, y)
    });
    let frame = h.render(vec![]);
    let length = ends[0].distance(ends[1]);
    let direction = (ends[1] - ends[0]) / length;
    let mut coverage = (f32::INFINITY, f32::NEG_INFINITY);
    for clip in &frame.shapes {
        let egui::Shape::LineSegment { points, stroke } = &clip.shape else {
            continue;
        };
        if stroke.color != ROOT_COLOR {
            continue;
        }
        let offsets = points.map(|p| p - ends[0]);
        let along = offsets.map(|offset| offset.dot(direction));
        if offsets
            .into_iter()
            .zip(along)
            .all(|(offset, distance)| (offset - direction * distance).length() < 0.3)
        {
            coverage.0 = coverage.0.min(along[0]);
            coverage.1 = coverage.1.max(along[1]);
        }
    }
    frame.drop_without_applying_deltas();
    assert!(
        coverage.0.abs() < 0.5 && (coverage.1 - length).abs() <= 4.5,
        "root-space dashes should span the projected depth of {length}, found {coverage:?}"
    );
}

#[test]
fn native_planting_catalog_sizes_and_places_the_same_tree_and_shrub_in_both_views() {
    let (source, _, _, _) = crate::architecture_view::tests::building();
    let document = source.document().clone();
    let mut h = Harness::with_size(document.clone(), egui::vec2(1360., 960.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    h.click_label("Landscaping");
    h.click_label("3D");
    assert!(h.app.current().sketch.architecture_recall().plan);
    let assert_landscaping = |h: &Harness| {
        assert_eq!(
            h.app.active_architecture_category(),
            Some(Category::Landscaping)
        );
    };

    show_catalog(&mut h);
    h.click_label("Cancel");
    assert!(!h.texts().iter().any(|label| label == "Planting catalog"));
    assert_landscaping(&h);
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 0);

    let plant = Command::Modeling(ModelingTool::Plant);
    show_catalog(&mut h);
    h.click_label("Generic tree");
    assert_landscaping(&h);
    assert!(h.app.tool_active(plant));
    h.click_label("Cancel");
    assert_landscaping(&h);
    assert!(!h.modeling());
    assert!(!h.app.tool_active(plant));
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 0);

    show_catalog(&mut h);
    h.click_label("Generic tree");
    assert!(h.texts().iter().any(|label| label == "Place plant"));
    let metadata = PlantTreeDimensions {
        trunk_diameter_mm: 430.,
        crown_clearance_mm: 1450.,
        root_diameter_mm: 3900.,
        root_depth_mm: 1250.,
    };
    for (label, value) in [
        ("Height", "5200"),
        ("Trunk diameter", "430"),
        ("Crown diameter", "3300"),
        ("Crown clearance", "1450"),
        ("Root-space diameter", "3900"),
        ("Root-space depth", "1250"),
    ] {
        h.type_into_field(label, value);
    }
    assert_eq!(h.app.current().session.document(), &document);
    place_in_view(&mut h, [4600., 1800.], true);
    let tree = check_plant(
        &h,
        PlantKind::Tree,
        [4600., 1800.],
        [3300., 5200.],
        Some(metadata),
    );

    h.click_label("2D");
    assert!(!h.app.current().sketch.architecture_recall().plan);
    assert_eq!(
        check_plant(
            &h,
            PlantKind::Tree,
            [4600., 1800.],
            [3300., 5200.],
            Some(metadata)
        ),
        tree
    );
    assert_no_root_guides(&mut h);
    show_catalog(&mut h);
    h.click_label("Generic shrub");
    assert_root_depth_is_painted(&mut h, tree, 1250.);
    assert!(h.texts().iter().any(|label| label == "Spread"));
    assert!(!h.texts().iter().any(|label| label == "Trunk diameter"));
    h.type_into_field("Height", "950");
    h.type_into_field("Spread", "1800");
    place_in_view(&mut h, [8600., 1800.], false);
    let shrub = check_plant(&h, PlantKind::Shrub, [8600., 1800.], [1800., 950.], None);

    edit_plant(&mut h, tree);
    h.type_into_field("Height", "5750");
    h.type_into_field("Root-space depth", "1650");
    h.click_label("Move in view");
    place_in_view(&mut h, [5000., 2800.], false);
    let updated_root = PlantTreeDimensions {
        root_depth_mm: 1650.,
        ..metadata
    };
    assert_eq!(
        check_plant(
            &h,
            PlantKind::Tree,
            [5000., 2800.],
            [3300., 5750.],
            Some(updated_root)
        ),
        tree
    );
    assert_no_root_guides(&mut h);
    show_catalog(&mut h);
    h.click_label("Generic tree");
    assert_root_depth_is_painted(&mut h, tree, 1650.);
    h.click_label("Cancel");
    assert_no_root_guides(&mut h);
    h.click_label("3D");
    assert_eq!(
        check_plant(
            &h,
            PlantKind::Tree,
            [5000., 2800.],
            [3300., 5750.],
            Some(updated_root)
        ),
        tree
    );
    edit_plant(&mut h, shrub);
    h.type_into_field("Spread", "2200");
    h.click_label("Move in view");
    place_in_view(&mut h, [9000., 2800.], true);
    assert_eq!(
        check_plant(&h, PlantKind::Shrub, [9000., 2800.], [2200., 950.], None),
        shrub
    );

    let saved = h.app.current().session.document();
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(saved.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let mut reopened = Harness::new(reopened);
    assert_no_root_guides(&mut reopened);
    assert_eq!(
        check_plant(
            &reopened,
            PlantKind::Tree,
            [5000., 2800.],
            [3300., 5750.],
            Some(updated_root)
        ),
        tree
    );
    assert_eq!(
        check_plant(
            &reopened,
            PlantKind::Shrub,
            [9000., 2800.],
            [2200., 950.],
            None
        ),
        shrub
    );
}

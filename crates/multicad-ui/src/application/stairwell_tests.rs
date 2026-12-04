use super::{ui_harness::Harness, *};
use crate::{
    camera::Camera,
    viewport::{Ray, Scene},
};
use multicad_core::model;

#[path = "../../../multicad-model/tests/support/stairwell.rs"]
mod fixture;

fn staged_stair(document: Document) -> Harness {
    let mut h = Harness::with_size(document, egui::vec2(1440., 960.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    if !h.app.current().sketch.architecture_recall().plan {
        h.click_label("3D");
    }
    h.click_label("Ground · 0 mm");
    h.click_label("Stairs");
    assert!(h.modeling());
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [3300., 2400., 0.],
        scale: 0.10,
        ..Default::default()
    };
    h.frame(vec![]);
    for [x, y] in [fixture::START, fixture::DIRECTION_POINT] {
        let sketch = &h.app.current().sketch;
        let rect = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project([x as f32, y as f32, 0.], rect);
        let point = egui::pos2(x, y);
        assert!(rect.contains(point));
        h.click_at(point);
    }
    h.until("a current native stair preview", |app| {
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
        "stair preview: {:?}",
        project.sketch.model_for_tests().error()
    );
    h
}

fn hit_at_opening(scene: &Scene, floor: usize) -> Option<EntityId> {
    let [x, y] = fixture::OPENING_POINT;
    let ray = Ray::new([x, y, fixture::ELEVATIONS[floor] + 400.], [0., 0., -1.]).unwrap();
    scene.pick_face(ray).map(|hit| hit.instance)
}

fn draft_scene(h: &Harness) -> std::sync::Arc<Scene> {
    let project = h.app.current();
    project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)
        .unwrap()
}

#[test]
fn stairwell_is_visible_while_previewing_the_upper_plan_and_applies_to_the_same_slab() {
    let (mut session, [base, upper, higher]) = fixture::levels();
    let upper_slab = fixture::add_slab(&mut session, upper, "Mezzanine slab", 0.);
    let higher_slab = fixture::add_slab(&mut session, higher, "Upper slab", 0.);
    let before = session.document().clone();
    let mut h = staged_stair(before.clone());
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Next floor: Mezzanine")
    );
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), &before);

    h.click_label("Mezzanine · 2850 mm");
    assert_eq!(
        h.app.current().sketch.architecture_recall().level,
        Some(upper)
    );
    assert!(h.app.current().sketch.architecture_recall().plan);
    assert_ne!(hit_at_opening(&draft_scene(&h), 1), Some(upper_slab));
    assert_eq!(hit_at_opening(&draft_scene(&h), 2), Some(higher_slab));
    h.click_label("2D");
    assert!(!h.app.current().sketch.architecture_recall().plan);
    assert_ne!(hit_at_opening(&draft_scene(&h), 1), Some(upper_slab));

    h.click_label("Apply");
    h.until("the applied stair and rebuilt slab", |app| {
        let project = app.current();
        project.session.revision() == 1
            && project.scene.is_current(project.session.document().id(), 1)
    });
    let project = h.app.current();
    let document = project.session.document();
    let feature = document
        .entities()
        .find(|entity| model::read_stair(document, entity.id).is_ok())
        .unwrap()
        .id;
    let stair = model::read_stair(document, feature).unwrap();
    assert_eq!((stair.level, stair.to_level), (base, Some(upper)));
    assert!(stair.automatic_stairwell);
    let scene = project.scene.visible().unwrap();
    assert_ne!(hit_at_opening(scene, 1), Some(upper_slab));
    assert_eq!(hit_at_opening(scene, 2), Some(higher_slab));
}

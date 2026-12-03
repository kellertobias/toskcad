use super::ui_harness::Harness;
use super::*;
use crate::{
    camera::Camera,
    viewport::{Ray, Scene, Selection},
};
use multicad_core::model::{self, BodyInput, ThreadMode, ThreadRepresentation};

const LEFT: &str = "Left receiver";
const RIGHT: &str = "Right receiver";
const THREAD_LENGTH_MM: f64 = 12.5;

fn receivers() -> (Document, [BodyInput; 2]) {
    let mut session = Session::new(Document::new("Thread receivers").unwrap()).unwrap();
    let parts = [(LEFT, -50.), (RIGHT, 0.)].map(|(name, center_x)| {
        let block = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: [20.; 3].map(model::length),
                frame: model::PrimitiveFrame {
                    origin: [center_x - 10., -10., 0.].map(model::length),
                    ..Default::default()
                },
            },
        );
        let prepared = model::prepare_primitive(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            &block,
        )
        .unwrap()
        .prepared;
        session.commit(prepared).unwrap();
        BodyInput {
            body: block.body,
            producer: block.feature,
        }
    });
    (session.document().clone(), parts)
}

fn pick_receiving_part(h: &mut Harness, x: f32) {
    h.click_label("Pick in the model");
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Cancel picking"),
        "{labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|label| label == "Click the receiving Part in the model."),
        "{labels:?}"
    );
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([x, 0., 20.], viewport);
    let at = egui::pos2(x, y);
    assert!(viewport.contains(at));
    h.click_at(at);
}

fn assert_receiving_part(h: &mut Harness, name: &str, body: EntityId) {
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Receiving Part"),
        "{labels:?}"
    );
    assert!(
        labels.iter().any(|label| label == "Pick in the model"),
        "{labels:?}"
    );
    let named_choice = format!("{name} · ");
    assert!(
        labels.iter().any(|label| label.starts_with(&named_choice)),
        "{labels:?}"
    );
    let p = h.app.current();
    let scene = p.scene.visible().unwrap();
    let highlight = p.sketch.model_for_tests().tool_highlight(scene);
    assert!(
        matches!(highlight, Some(Selection::Parts(parts)) if parts.len() == 1 && parts.contains(&body))
    );
}

fn underside(scene: &Scene, x: f64, part: EntityId) -> f64 {
    let hit = scene
        .pick_face(Ray::new([x, 0., -30.], [0., 0., 1.]).unwrap())
        .expect("a native face facing the underside probe");
    assert_eq!(hit.instance, part);
    hit.point_mm[2]
}

fn thread_preview_ready(app: &Application) -> bool {
    let p = app.current();
    p.sketch.model_can_apply(&p.session, &p.resources)
}

#[test]
fn thread_receiving_part_can_be_picked_repicked_and_applied_in_the_viewport() {
    let (before, [left, right]) = receivers();
    let mut h = Harness::new(before.clone());
    let source = h.app.current().scene.visible().unwrap();
    assert_eq!(source.instances().len(), 2);
    assert_eq!(underside(source, -50., left.body), 0.);
    assert_eq!(underside(source, 0., right.body), 0.);
    h.click_label("Mechanical");
    h.click_label("Thread");
    h.click_label("New threaded shaft");
    h.click_label("Cut internal thread");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 4.,
        target: [-25., 0., 0.],
        ..Default::default()
    };
    h.frame(vec![]);
    assert!(!thread_preview_ready(&h.app));
    let original_selection = h.app.current().sketch.tree_selection_for_tests().clone();

    pick_receiving_part(&mut h, 0.);
    assert_receiving_part(&mut h, RIGHT, right.body);
    h.click_label("Pick in the model");
    h.key(egui::Key::Escape);
    assert!(
        h.modeling(),
        "Escape cancels the pick while retaining the Thread draft"
    );
    assert_receiving_part(&mut h, RIGHT, right.body);

    pick_receiving_part(&mut h, -50.);
    assert_receiving_part(&mut h, LEFT, left.body);
    pick_receiving_part(&mut h, 0.);
    assert_receiving_part(&mut h, RIGHT, right.body);
    assert_eq!(
        h.app.current().sketch.tree_selection_for_tests(),
        &original_selection
    );
    assert_eq!(h.app.current().session.document(), &before);

    h.until("the checked thread preview on the right receiver", |app| {
        thread_preview_ready(app) || app.current().sketch.model_for_tests().error().is_some()
    });
    let p = h.app.current();
    assert!(
        thread_preview_ready(&h.app),
        "native Thread preview failed: {:?}",
        p.sketch.model_for_tests().error()
    );
    let preview = p
        .sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap();
    h.click_label("Pick in the model");
    assert!(!thread_preview_ready(&h.app));
    h.key(egui::Key::Enter);
    assert!(h.modeling());
    assert!(h.texts().iter().any(|label| label == "Cancel picking"));
    assert!(!h.app.enabled(Command::Apply));
    assert_eq!(h.app.current().session.document(), &before);
    let sketch = &h.app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([-25., 35., 20.], viewport);
    let empty = egui::pos2(x, y);
    assert!(viewport.contains(empty));
    h.click_at(empty);
    assert!(!thread_preview_ready(&h.app));
    h.click_label("Cancel picking");
    assert_receiving_part(&mut h, RIGHT, right.body);
    assert!(thread_preview_ready(&h.app));
    let p = h.app.current();
    let retained = p
        .sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap();
    assert!(std::sync::Arc::ptr_eq(&preview, &retained));

    let assert_thread_cut = |scene: &Scene| {
        assert_eq!(scene.instances().len(), 2);
        assert_eq!(scene.source_producer(left.body), Some(left.producer));
        assert_eq!(underside(scene, -50., left.body), 0.);
        assert!((underside(scene, 0., right.body) - THREAD_LENGTH_MM).abs() < 1e-5);
    };
    assert_thread_cut(&preview);
    let feature = preview
        .source_producer(right.body)
        .expect("the staged receiving thread feature");
    assert_ne!(feature, right.producer);
    assert_eq!(p.session.document(), &before);

    let revision = h.revision();
    h.click_label("Apply");
    h.until("one applied native receiving-thread transaction", |app| {
        let p = app.current();
        p.session.revision() == revision + 1
            && !p.sketch.model_active()
            && p.scene
                .is_current(p.session.document().id(), p.session.revision())
    });
    let p = h.app.current();
    let applied = p.scene.visible().unwrap();
    assert_thread_cut(applied);
    assert_eq!(applied.source_producer(right.body), Some(feature));
    let document = p.session.document();
    assert_eq!(document.get(left.body), before.get(left.body));
    assert_eq!(document.get(left.producer), before.get(left.producer));
    let saved = model::read_thread(document, feature).unwrap();
    assert_eq!(saved.mode, ThreadMode::CutInternal);
    assert_eq!(saved.target.as_ref(), Some(&right));
    assert_eq!(saved.output.body, right.body);
    assert_eq!(saved.parameters.length, model::length(THREAD_LENGTH_MM));
    assert_eq!(
        saved.parameters.representation,
        ThreadRepresentation::Modeled
    );
}

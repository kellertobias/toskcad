use super::{ui_harness::Harness, *};
use crate::{
    assembly::AssemblyTool,
    modeling::native_fixture::NativeBackend,
    viewport::{SceneBackend, SceneReply, SceneStamp},
};
use multicad_core::model;
use std::sync::{Arc, Mutex};

fn models(placed: bool) -> (Document, Option<EntityId>) {
    let mut session = Session::new(Document::new("Prerequisite fixture").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let mut parts = Vec::new();
    for (name, x) in [("Source box", 0.), ("Receiving box", 70.)] {
        let request = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: [45., 30., 12.].map(model::length),
                frame: model::PrimitiveFrame {
                    origin: [x, 0., 0.].map(model::length),
                    ..Default::default()
                },
            },
        );
        parts.push(request.body);
        let edit =
            model::prepare_primitive(&session, session.revision(), actor(), &request).unwrap();
        session.commit(edit.prepared).unwrap();
    }
    let instance = placed.then(|| {
        let mut place = model::ComponentPlacementRequest::new(parts[0], Default::default());
        place.name = "Moving box".into();
        let placed =
            model::prepare_place_component(&session, session.revision(), actor(), &place).unwrap();
        let instance = placed.instances[0];
        session.commit(placed.prepared).unwrap();
        instance
    });
    (session.document().clone(), instance)
}

fn begin_relationship(h: &mut Harness) {
    h.app
        .invoke(Command::Mode(Mode::Motion), &[], Channel::Ui)
        .unwrap();
    h.app
        .invoke(
            Command::Assembly(AssemblyTool::Relationship),
            &[],
            Channel::Ui,
        )
        .unwrap();
    h.frame(vec![]);
}

fn begin_transfer(h: &mut Harness) {
    h.app.invoke(Command::Transfer, &[], Channel::Ui).unwrap();
    h.frame(vec![]);
}

fn click_menu_choice(h: &mut Harness, name: &str) {
    let out = h.render(vec![]);
    let point = out
        .shapes
        .iter()
        .rev()
        .find_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            let caption = text.galley.text();
            let point = text.visual_bounding_rect().center();
            ((caption == name || caption.starts_with(&format!("{name} · ")))
                && shape.clip_rect.contains(point))
            .then_some(point)
        })
        .unwrap_or_else(|| panic!("menu choice {name}"));
    out.drop_without_applying_deltas();
    h.click_at(point);
}

#[test]
fn empty_tools_offer_model_recovery_and_transfer_does_not_confuse_loading_with_empty() {
    #[derive(Default)]
    struct ModelResponses {
        requests: Vec<SceneStamp>,
        reply: Option<SceneReply>,
    }
    struct WaitingModel(Arc<Mutex<ModelResponses>>);
    impl SceneBackend for WaitingModel {
        fn request(&mut self, _: &Document, stamp: SceneStamp) -> Result<(), String> {
            self.0.lock().unwrap().requests.push(stamp);
            Ok(())
        }
        fn poll(&mut self) -> Option<SceneReply> {
            self.0.lock().unwrap().reply.take()
        }
    }
    let document = Document::new("No modeling inputs").unwrap();
    for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
        let mut h = Harness::with_size(document.clone(), size);
        begin_relationship(&mut h);
        let texts = h.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "Place a Part or Assembly in Model to create a relationship.")
        );
        assert!(!texts.iter().any(|text| text == "Relationship type"));
        assert!(!h.app.enabled(Command::Preview));
        h.click_label("Go to Model");
        assert_eq!(h.app.mode, Mode::Model);
        assert!(!h.modeling());

        let responses = Arc::new(Mutex::new(ModelResponses::default()));
        h.app
            .current_mut()
            .scene
            .set_backend(Box::new(WaitingModel(responses.clone())));
        h.until("the pending model", |app| app.current().scene.pending());
        begin_transfer(&mut h);
        let texts = h.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "Loading model occurrences…")
        );
        assert!(
            !texts
                .iter()
                .any(|text| text == "Go to Model" || text == "Choose Part occurrence…")
        );
        assert!(!h.app.enabled(Command::Preview));

        let first = responses.lock().unwrap().requests[0];
        responses.lock().unwrap().reply = Some(SceneReply {
            stamp: first,
            result: Err("Restore the referenced project before rebuilding.".into()),
        });
        h.until("the failed occurrence catalog", |app| {
            app.current().scene.error().is_some()
        });
        let texts = h.texts();
        assert_eq!(
            texts
                .iter()
                .filter(|text| *text == "Retry model load")
                .count(),
            1
        );
        assert!(
            texts
                .iter()
                .any(|text| text == "Model occurrences could not load")
        );
        assert!(
            !texts
                .iter()
                .any(|text| text == "Go to Model" || text == "Loading model occurrences…")
        );
        h.click_label("Retry model load");
        h.until("the retried occurrence catalog", |_| {
            responses.lock().unwrap().requests.len() == 2
        });
        assert!(
            h.texts()
                .iter()
                .any(|text| text == "Loading model occurrences…")
        );

        h.app
            .current_mut()
            .scene
            .set_backend(Box::new(NativeBackend::new()));
        h.until("the current empty model", |app| {
            let p = app.current();
            p.scene
                .is_current(p.session.document().id(), p.session.revision())
        });
        let texts = h.texts();
        assert!(
            texts
                .iter()
                .any(|text| text == "Create a Part in Model before transferring features.")
        );
        assert!(
            !texts
                .iter()
                .any(|text| text == "Loading model occurrences…"
                    || text == "Choose Part occurrence…")
        );
        assert!(!h.app.enabled(Command::Preview));
        h.click_label("Go to Model");
        assert_eq!(h.app.mode, Mode::Model);
        assert!(!h.modeling());
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), &document);
    }
}

#[test]
fn relationship_moves_from_choosing_to_checked_preview_without_losing_invalid_text() {
    let (document, instance) = models(true);
    let instance = instance.unwrap();
    let mut h = Harness::new(document.clone());
    begin_relationship(&mut h);
    assert!(
        h.texts()
            .iter()
            .any(|text| text == "Choose the moving occurrence. World is a valid target.")
    );
    assert!(!h.app.enabled(Command::Preview));
    h.click_label("Choose…");
    click_menu_choice(&mut h, "Moving box");
    assert!(h.texts().iter().any(|text| text == "Relationship type"));
    assert!(h.app.enabled(Command::Preview));
    h.click_label("Fixed");
    click_menu_choice(&mut h, "Slider");
    h.click_label("Inclusive motion limits");
    h.click_label("Z travel");
    h.type_into_field("Minimum", "abc");
    assert!(!h.app.enabled(Command::Preview));
    h.click_label("Inclusive motion limits");
    for _ in 0..15 {
        h.frame(vec![]);
    }
    let collapsed = h.texts();
    assert!(
        collapsed
            .iter()
            .any(|text| text.starts_with("Minimum · Enter a number")),
        "collapsed motion limit feedback: {collapsed:?}"
    );
    assert!(!h.app.enabled(Command::Preview));
    h.click_label("Inclusive motion limits");
    assert!(h.texts().iter().any(|text| text == "abc"));
    h.type_into_field("Minimum", "0");
    h.type_into_field("Local Z", "101");
    h.click_label("Preview");
    assert!(
        h.texts()
            .iter()
            .any(|text| text.contains("outside its inclusive limits"))
    );
    assert!(!h.app.enabled(Command::Apply));
    assert_eq!(h.revision(), 0);
    h.type_into_field("Local Z", "25");
    h.click_label("Preview");
    h.until("the checked relationship", |app| {
        app.enabled(Command::Apply)
    });
    h.click_label("Apply");
    let project = h.app.current();
    assert_eq!(project.session.revision(), 1);
    assert!(
        model::joint_driver(project.session.document(), instance)
            .unwrap()
            .is_some()
    );
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &document);
}

#[test]
fn transfer_with_available_solids_waits_for_explicit_picks() {
    let (document, _) = models(false);
    let mut h = Harness::new(document.clone());
    begin_transfer(&mut h);
    let texts = h.texts();
    assert!(
        texts
            .iter()
            .any(|text| text == "Choose the source occurrence")
    );
    assert!(texts.iter().any(|text| text == "Source occurrence"));
    assert!(texts.iter().any(|text| text == "Receiving Part 1"));
    h.click_label("Choose Part occurrence…");
    click_menu_choice(&mut h, "Source box");
    assert!(
        h.texts()
            .iter()
            .any(|text| text == "Select at least one source circle or cylindrical face")
    );
    assert!(!h.app.enabled(Command::Preview));
    assert!(!h.app.enabled(Command::Apply));
    assert_eq!(h.app.current().session.document(), &document);
}

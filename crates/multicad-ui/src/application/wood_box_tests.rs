use super::{ui_harness::Harness, *};
use multicad_core::{model, project_file};

fn choose(h: &mut Harness, current: &str, choice: &str) {
    h.click_label(current);
    h.click_label(choice);
}

fn preview(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    h.until("the checked Wood Box preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    let project = h.app.current();
    project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)
        .unwrap()
}

#[test]
fn wood_box_joint_choices_preview_apply_and_reopen_with_the_saved_seam() {
    let (session, _) = crate::modeling::panel_fixture::stocked();
    let document = session.document().clone();
    let open = |document| {
        let mut h = Harness::with_size(document, egui::vec2(1360., 1060.));
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.click_label("Wood");
        h
    };
    let mut h = open(document.clone());
    h.click_label("Assistance");
    h.click_label("Box");
    choose(&mut h, "Butt", "Mitre");
    let mitre = preview(&mut h);
    h.click_label("Choose a seam");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Left / Front"));
    assert!(!labels.iter().any(|label| label == "Left / Top"));
    h.click_label("Left / Front");
    choose(&mut h, "Box default (Mitre)", "Finger joint");
    let labels = h.texts();
    for label in [
        "Default joint",
        "Mitre",
        "Left / Front",
        "Finger joint",
        "A = Left",
        "B = Front",
    ] {
        assert!(
            labels.iter().any(|text| text == label),
            "missing {label} in {labels:?}"
        );
    }
    let mixed = preview(&mut h);
    assert!(!std::sync::Arc::ptr_eq(&mitre, &mixed));
    assert_eq!(h.app.current().session.document(), &document);
    h.click_label("Apply");
    h.until("the applied Wood Box", |app| {
        !app.current().sketch.model_active()
    });

    let saved = h.app.current().session.document();
    let id = model::wood_boxes(saved).next().unwrap().id;
    let recipe = model::read_wood_box(saved, id).unwrap();
    assert_eq!(recipe.joint, model::WoodBoxJoint::Mitre);
    assert_eq!(
        recipe.seam_overrides.into_iter().collect::<Vec<_>>(),
        [(model::WoodBoxSeam::LeftFront, model::WoodBoxJoint::Finger)]
    );
    assert!(!recipe.faces.contains(&model::WoodBoxFace::Top));

    let file = project_file::ProjectFile::new(saved.clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let group = reopened.get(recipe.group).unwrap().name.clone();
    let mut reopened = open(reopened);
    reopened.click_label(&group);
    reopened.click_label("Edit wood box");
    let labels = reopened.texts();
    for label in ["Mitre", "Left / Front", "Finger joint"] {
        assert!(
            labels.iter().any(|text| text == label),
            "missing {label} in {labels:?}"
        );
    }
    preview(&mut reopened);
    choose(&mut reopened, "Finger joint", "Use box default (Mitre)");
    assert!(
        reopened
            .texts()
            .iter()
            .any(|text| text == "Box default (Mitre)")
    );
    assert_eq!(reopened.revision(), 0);
}

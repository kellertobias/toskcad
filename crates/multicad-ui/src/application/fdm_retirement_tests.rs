use super::{ui_harness::Harness, *};
use multicad_core::{
    model::{
        self, AidDefinition, AidKind, AidRequest, AidShape, BodyOutput, PrimitiveFrame,
        PrimitiveParameters, PrimitiveRequest, angle, length,
    },
    project_file,
};

fn finished_parts(lift: f64, with_partner: bool) -> (Session, EntityId, Option<EntityId>) {
    let mut session = Session::new(Document::new("FDM aid compatibility").unwrap()).unwrap();
    let mut add_part = |name, size: [f64; 3], origin: [f64; 3]| {
        let part = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: size.map(length),
                frame: PrimitiveFrame {
                    origin: origin.map(length),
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
    };
    let target = add_part("Finished block", [40., 20., 10.], [0., 0., lift]);
    let partner = with_partner.then(|| add_part("Second finished block", [10.; 3], [60., 0., 0.]));
    (session, target, partner)
}

fn reopen_source(document: &Document) -> Document {
    let project = ProjectFile::new(document.clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document
}

fn native_model(h: &Harness) -> multicad_model::Model {
    multicad_model::Compiler::default()
        .compile(h.app.current().session.document(), h.revision())
        .unwrap()
}

fn apply_aid(h: &mut Harness) {
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    h.until("a native aid preview", |app| {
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
        "aid preview: {:?}",
        project.sketch.model_for_tests().error()
    );
    assert_eq!(project.session.document(), &before);
    h.click_label("Apply");
    h.until("the saved aid and rebuilt scene", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
}

fn open_inspector_section(h: &mut Harness, name: &str) {
    let label = h
        .texts()
        .into_iter()
        .find(|candidate| candidate.starts_with(name))
        .unwrap_or_else(|| panic!("missing {name}"));
    h.click_label(&label);
}

fn select_menu_part(h: &mut Harness, name: &str) {
    let out = h.render(vec![]);
    let point = out
        .shapes
        .iter()
        .filter_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let center = text.visual_bounding_rect().center();
            (text.galley.text() == name && clipped.clip_rect.contains(center)).then_some(center)
        })
        .max_by(|a, b| a.x.total_cmp(&b.x));
    out.drop_without_applying_deltas();
    h.click_at(point.unwrap_or_else(|| panic!("missing {name} in the Part menu")));
}

#[test]
fn remaining_fdm_tools_create_reopen_and_preserve_the_finished_parts() {
    for (kind, tool, lift, section, dimensions) in [
        (
            AidKind::Bridge,
            "Thin bridge",
            0.,
            "Anchors",
            &[
                ("Start X", "39"),
                ("Start Y", "10"),
                ("Start Z", "0.2"),
                ("End X", "61"),
                ("End Y", "5"),
                ("End Z", "0.2"),
            ][..],
        ),
        (
            AidKind::Support,
            "Removable support",
            15.,
            "Footprint position",
            &[("Corner X", "5"), ("Corner Y", "5")][..],
        ),
    ] {
        let bridge = kind == AidKind::Bridge;
        let (source, target, partner) = finished_parts(lift, bridge);
        let mut h = Harness::with_size(source.document().clone(), egui::vec2(1440., 1150.));
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.click_label("Finished block");
        h.click_label("Other");
        assert!(!h.texts().iter().any(|label| label == "Breakaway tab"));
        h.click_label(tool);
        if bridge {
            h.click_label("None · same Part");
            select_menu_part(&mut h, "Second finished block");
        }
        h.click_label("Use coordinates");
        if !bridge {
            h.type_into_field("Length", "30");
        }
        h.type_into_field("Width", if bridge { "2" } else { "10" });
        open_inspector_section(&mut h, section);
        for &(label, value) in dimensions {
            h.type_into_field(label, value);
        }
        apply_aid(&mut h);
        let document = h.app.current().session.document();
        let feature = model::aids(document).next().unwrap().id;
        let definition = model::read_aid(document, feature).unwrap();
        assert_eq!(definition.shape.kind(), kind);
        assert_eq!(definition.target, target);
        if let AidShape::Bridge { other, .. } = definition.shape {
            assert_eq!(other, partner);
        }
        let mut reopened = Harness::new(reopen_source(document));
        let saved = model::read_aid(reopened.app.current().session.document(), feature).unwrap();
        assert_eq!(saved, definition);
        let native = native_model(&reopened);
        let target_volume = native.solid(target).unwrap().volume_mm3().unwrap();
        assert!((target_volume - 8000.).abs() < 1e-6);
        let expected = if bridge { 0.8 * 509_f64.sqrt() } else { 4440. };
        let volume = native
            .solid(saved.output.body)
            .unwrap()
            .volume_mm3()
            .unwrap();
        assert!((volume - expected).abs() < 1e-5, "{kind:?} volume {volume}");
        let inspections = native
            .fdm_aids(reopened.app.current().session.document())
            .unwrap();
        assert!(inspections[0].contact_issues.is_empty());
        let document = reopened.app.current().session.document();
        let name = document.get(saved.output.body).unwrap().name.clone();
        let operation = crate::model_tree::feature_operation(document, feature);
        reopened.click_label(&name);
        reopened.click_label(&format!("Edit {operation}"));
        assert_eq!(
            reopened
                .app
                .current()
                .sketch
                .model_for_tests()
                .fdm_aid_kind(),
            Some(kind)
        );
        reopened.click_label("Cancel");
    }
}

#[test]
fn a_saved_breakaway_tab_rebuilds_and_tree_delete_preserves_the_finished_part() {
    let (mut source, target, _) = finished_parts(0., false);
    // Construct the legacy document shape, then load it through the current file codec.
    let legacy = AidRequest::new(
        "Old breakaway tab",
        AidDefinition {
            output: BodyOutput {
                body: Default::default(),
            },
            target,
            shape: AidShape::Tab {
                origin: [0., 10., 0.].map(length),
                angle: angle(180.),
                length: length(8.),
                width: length(6.),
                thickness: length(0.4),
                overlap: length(2.),
            },
            process: None,
        },
    );
    let prepared = model::prepare_aid(
        &source,
        source.revision(),
        Actor::local(Channel::Ui),
        &legacy,
    )
    .unwrap();
    source.commit(prepared.prepared).unwrap();
    let mut h = Harness::new(reopen_source(source.document()));
    assert!(
        h.app
            .current()
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(legacy.body)
            .is_some()
    );
    let saved = model::read_aid(h.app.current().session.document(), legacy.feature).unwrap();
    assert_eq!(saved, legacy.aid);
    let again = reopen_source(h.app.current().session.document());
    assert_eq!(&again, h.app.current().session.document());
    let before = native_model(&h);
    let volume = before.solid(legacy.body).unwrap().volume_mm3().unwrap();
    assert!((volume - 24.).abs() < 1e-6);
    let target_shape = before.solid(target).unwrap();
    let bounds = target_shape.bounds().unwrap();
    let part = h
        .app
        .current()
        .session
        .document()
        .get(target)
        .unwrap()
        .clone();

    h.right_click_label("Old breakaway tab");
    h.click_label("Delete");
    h.until("the rebuilt model after removing the old tab", |app| {
        let project = app.current();
        project.session.revision() > 0
            && project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
    });
    let document = h.app.current().session.document();
    assert!(document.get(legacy.feature).is_none());
    assert!(document.get(legacy.body).is_none());
    assert_eq!(document.get(target), Some(&part));
    let after = native_model(&h);
    let finished = after.solid(target).unwrap();
    assert_eq!(finished.bounds().unwrap(), bounds);
    assert!((finished.volume_mm3().unwrap() - 8000.).abs() < 1e-6);
}

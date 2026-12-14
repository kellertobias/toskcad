//! CAD-410: Enter applies the active modelling tool exactly as Apply does,
//! Escape cancels it, and an invalid value in a focused field is not applied.
//! Every step runs through the full application key handling.
use super::ui_harness::Harness;
use super::*;
use crate::modeling::ModelingTool;
use multicad_core::{
    constraint_sketch::source::Source,
    model::{self, PrimitiveParameters, PrimitiveRequest},
    references::{GeometryIntent, TopologyKind},
    sketch::Datum,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

fn box_document() -> (Document, model::BodyInput) {
    let mut session = Session::new(Document::new("Enter applies Fillet").unwrap()).unwrap();
    let request = PrimitiveRequest::new(
        "Stock",
        PrimitiveParameters::Box {
            size: [model::length(30.), model::length(20.), model::length(10.)],
            frame: Default::default(),
        },
    );
    session
        .commit(
            model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &request)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let body = model::BodyInput {
        body: request.body,
        producer: request.feature,
    };
    (session.document().clone(), body)
}
fn rectangle_sketch() -> (Document, EntityId) {
    let (sketch, edits) = Source::create(Datum::Xy, "Rectangle").unwrap();
    let document = Document::new("Enter applies Extrude")
        .unwrap()
        .edited(&edits)
        .unwrap();
    let (mut source, _, _) = Source::read(&document, sketch).unwrap();
    source.add_rectangle([0., 0.], [30., 20.]).unwrap();
    let document = document
        .edited(&source.replace(&document, sketch).unwrap())
        .unwrap();
    (document, sketch)
}
fn last_extrusion(document: &Document) -> model::ExtrudeDefinition {
    document
        .entities()
        .filter_map(|entity| model::read_extrude(document, entity.id).ok())
        .last()
        .expect("an applied extrusion")
}
fn distance_mm(definition: &model::ExtrudeDefinition) -> f64 {
    let model::Extent::OneSided {
        end: model::Termination::Distance { distance },
    } = &definition.parameters.extent
    else {
        panic!("one-sided distance extrusion expected")
    };
    match distance {
        multicad_core::constraint_sketch::Dimension::Literal { value, unit } if unit == "mm" => {
            *value
        }
        other => panic!("literal millimetres expected, got {other:?}"),
    }
}

#[test]
fn enter_applies_fillet_with_picked_edges_like_apply_and_escape_cancels() {
    let (document, body) = box_document();
    let mut h = Harness::new(document);
    let open = |h: &mut Harness| {
        h.app
            .current_mut()
            .sketch
            .set_tree_selection_for_tests(BTreeSet::from([body.body]));
        h.app
            .invoke(
                Command::Modeling(ModelingTool::EdgeTreatment),
                &[],
                Channel::Ui,
            )
            .unwrap();
        h.frame(vec![]);
        assert!(
            h.app
                .current()
                .sketch
                .model_for_tests()
                .edge_treatment_active()
        );
    };
    open(&mut h);
    // Picking is live: there is no separate control to finish it.
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .edge_treatment_picking()
    );
    let texts = h.texts();
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("Finish picking") || t.contains("reselect edges")),
        "{texts:?}"
    );
    // Enter with nothing picked does not apply.
    h.key(egui::Key::Enter);
    assert_eq!(h.revision(), 0);
    assert!(!h.modeling());
    open(&mut h);
    // Pick one edge; the preview builds while picking stays active.
    let p = h.app.current_mut();
    let scene = p.scene.visible().unwrap().clone();
    let topology = scene.geometry_snapshot(body.producer).unwrap();
    let edge = topology
        .elements
        .iter()
        .find(|e| e.key.kind == TopologyKind::Edge)
        .unwrap();
    let capture = GeometryIntent::capture(&topology, edge.key).unwrap();
    p.sketch
        .model_for_tests_mut()
        .set_edge_treatment_edges(&p.session, &p.resources, &scene, vec![capture])
        .unwrap();
    h.until("the fillet preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .edge_treatment_picking()
    );
    // Enter commits exactly what Apply would.
    h.key(egui::Key::Enter);
    h.until("Enter to apply the fillet", |app| {
        app.current().session.revision() == 1
    });
    assert!(!h.modeling());
    let document = h.app.current().session.document().clone();
    let EntityData::Part { features, .. } = &document.get(body.body).unwrap().data else {
        panic!("Part expected")
    };
    let (saved, _) = model::read_edge_treatment(&document, *features.last().unwrap()).unwrap();
    assert_eq!(
        saved.parameters.profile,
        model::EdgeTreatmentProfile::Fillet
    );
    // Escape cancels a reopened tool without touching the document.
    h.until("the applied model", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    open(&mut h);
    h.key(egui::Key::Escape);
    assert!(!h.modeling());
    assert_eq!(h.app.current().session.document(), &document);
    assert_eq!(h.revision(), 1);
}

#[test]
fn enter_applies_extrude_and_an_invalid_focused_value_shows_its_error_instead() {
    let (document, sketch) = rectangle_sketch();
    let mut h = Harness::new(document);
    let open = |h: &mut Harness| {
        h.app
            .current_mut()
            .sketch
            .set_tree_selection_for_tests(BTreeSet::from([sketch]));
        h.app
            .invoke(Command::Modeling(ModelingTool::Extrude), &[], Channel::Ui)
            .unwrap();
        h.until("the extrude preview", |app| {
            let p = app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
    };
    open(&mut h);
    // Invalid text in the focused Distance field: Enter shows the error and
    // nothing is applied, however long the preview is given.
    h.type_into_field_and_enter("Distance", "abc");
    let deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < deadline {
        h.frame(vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(h.revision(), 0);
    assert!(h.modeling());
    let texts = h.texts();
    assert!(
        texts.iter().any(|t| t.starts_with("Enter a number")),
        "the invalid value's error is shown: {texts:?}"
    );
    // A valid value typed into the focused field: Enter commits it and applies.
    h.type_into_field_and_enter("Distance", "12");
    h.until("Enter to apply the extrusion", |app| {
        app.current().session.revision() == 1
    });
    assert!(!h.modeling());
    let applied = h.app.current().session.document().clone();
    assert!((distance_mm(&last_extrusion(&applied)) - 12.).abs() < 1e-9);
    // Enter with no text field focused applies the reopened tool too.
    h.until("the applied model", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    open(&mut h);
    h.key(egui::Key::Enter);
    h.until("Enter to apply the second extrusion", |app| {
        app.current().session.revision() == 2
    });
    assert!(!h.modeling());
}

#[test]
fn extrude_surface_normal_picks_the_side_previews_and_edits_on_the_same_part() {
    let (doc, sketch) = rectangle_sketch();
    let mut session = Session::new(doc).unwrap();
    let cylinder = PrimitiveRequest::new(
        "Roll",
        PrimitiveParameters::Cylinder {
            radius: model::length(25.),
            height: model::length(60.),
            frame: Default::default(),
        },
    );
    session
        .commit(
            model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &cylinder)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let mut h = Harness::with_size(session.document().clone(), egui::vec2(1440., 960.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.app.current_mut().sketch.camera = crate::camera::Camera {
        target: [0., 0., 30.],
        scale: 5.,
        pitch: 0.,
        ..Default::default()
    };
    h.frame(vec![]);
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([sketch]));
    h.app
        .invoke(Command::Modeling(ModelingTool::Extrude), &[], Channel::Ui)
        .unwrap();
    // Distance is drawn even while profile evaluation is pending. The
    // cylinder picker is disabled until the extrude has a profile.
    let ready = |app: &Application| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    };
    h.until("the selected rectangle's extrusion preview", ready);
    assert!(h.texts().iter().any(|label| label == "Distance"));
    h.click_label("Surface Normal");
    h.click_label("Pick cylinder side");
    h.frame(vec![]);
    assert!(
        h.app
            .current()
            .sketch
            .model_for_tests()
            .termination_picking(),
        "{:?}",
        h.texts()
    );
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let [x, y, _] = h
        .app
        .current()
        .sketch
        .camera
        .project([0., 0., 30.], viewport);
    h.click_at(egui::pos2(x, y));
    h.frame(vec![]);
    assert!(
        !h.app
            .current()
            .sketch
            .model_for_tests()
            .termination_picking(),
        "{:?}",
        h.texts()
    );
    h.type_into_field("Axial offset", "3");
    h.type_into_field("Around cylinder", "32");
    h.until("a raised surface preview", ready);
    assert_eq!(h.revision(), 0);
    h.type_into_field_and_enter("Signed depth", "2");
    h.until("joined cylinder", |app| {
        app.current().session.revision() == 1
    });
    let doc = h.app.current().session.document();
    let request = doc
        .entities()
        .find_map(|e| model::read_surface_extrude(doc, e.id).ok())
        .unwrap();
    assert_eq!(request.input.body, cylinder.body);
    let [angle, shift, depth] = request
        .resolve(h.app.current().session.parameters())
        .unwrap();
    assert!((angle.to_degrees() - 32.).abs() < 1e-7);
    assert_eq!([shift, depth], [3., 2.]);
    h.until("rebuilt cylinder", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let p = h.app.current_mut();
    p.sketch
        .begin_feature_edit(
            &p.session,
            &p.resources,
            &p.scene,
            request.feature,
            Channel::Ui,
        )
        .unwrap();
    h.until("reopened emboss", ready);
    h.type_into_field_and_enter("Signed depth", "-2");
    h.until("deboss", |app| app.current().session.revision() == 2);
    let session = &h.app.current().session;
    let revised = model::read_surface_extrude(session.document(), request.feature).unwrap();
    assert_eq!(revised.resolve(session.parameters()).unwrap()[2], -2.);
    assert_eq!(revised.face, request.face);
}

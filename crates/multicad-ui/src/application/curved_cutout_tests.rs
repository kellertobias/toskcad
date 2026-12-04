use super::{ui_harness::Harness, *};
use crate::{camera::Camera, viewport::Ray};
use multicad_core::{
    model::{self, CompoundCutoutDefinition, WallRoute},
    sketch::Geometry,
};

#[path = "../../../multicad-model/tests/support/compound_cutout_outlines.rs"]
mod fixture;

fn open_cutout(document: Document) -> Harness {
    let mut h = Harness::with_size(document, egui::vec2(1440., 960.));
    h.app.set_sketch_queries(std::sync::Arc::new(|| {
        let queries = multicad_kernel::NativeRegionQueries::analytic(Default::default())
            .map_err(|error| error.to_string())?;
        Ok(Box::new(queries))
    }));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    if !h.app.current().sketch.architecture_recall().plan {
        h.click_label("3D");
    }
    assert!(h.app.current().sketch.architecture_recall().plan);
    h.click_label("Cutout");
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [4050., 3350., 0.],
        scale: 0.12,
        ..Default::default()
    };
    h.frame(vec![]);
    assert!(h.modeling());
    h.until("the current native sketch presentations", |app| {
        let project = app.current();
        project
            .session
            .document()
            .entities()
            .filter(|entity| matches!(entity.data, EntityData::Sketch { .. }))
            .all(|entity| project.sketch.solved_for_tests(entity.id).is_some())
    });
    h
}

fn click_plan(h: &mut Harness, [x, y]: [f64; 2]) {
    let sketch = &h.app.current().sketch;
    let rect = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([x as f32, y as f32, 0.], rect);
    let click = egui::pos2(x, y);
    assert!(rect.contains(click));
    h.click_at(click);
}

fn click_inspector(h: &mut Harness, label: &str) {
    let start = h.app.current().sketch.viewport_rect.unwrap().max.x;
    let output = h.render(vec![]);
    let location = output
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
            output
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
    output.drop_without_applying_deltas();
    h.click_at(location.unwrap_or_else(|| panic!("missing cutout inspector control {label}")));
}

fn preview_and_apply(h: &mut Harness) {
    let revision = h.revision();
    let before = h.app.current().session.document().clone();
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Cut extent"),
        "{labels:?}"
    );
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked native curved cutout preview", |app| {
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
        "cutout preview: {:?}",
        project.sketch.model_for_tests().error()
    );
    assert_eq!(project.session.document(), &before);
    click_inspector(h, "Apply");
    h.until("the applied cutout and current solid", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
}

fn apply_cutout(h: &mut Harness, body: EntityId) -> CompoundCutoutDefinition {
    preview_and_apply(h);
    let document = h.app.current().session.document();
    let item = model::compound_cutouts(document).next().unwrap();
    let definition = model::read_compound_cutout(document, item.id).unwrap();
    assert!(definition.boxes.is_empty());
    assert_eq!(definition.receivers.len(), 1);
    assert_eq!(definition.receivers[0].target.body, body);
    definition
}

fn hit_from_above(h: &Harness, [x, y]: [f64; 2]) -> Option<EntityId> {
    let ray = Ray::new([x, y, 1000.], [0., 0., -1.]).unwrap();
    h.app
        .current()
        .scene
        .visible()
        .unwrap()
        .pick_face(ray)
        .map(|hit| hit.instance)
}

#[test]
fn cutout_selects_one_circle_from_a_sketch_with_multiple_outlines_and_can_draw_the_same_circle() {
    let (mut session, [main, _]) = fixture::slabs();
    let (sketch, circle, _) = fixture::sketch_with_multiple_outlines(&mut session);
    let [x, y] = fixture::CENTER;
    let rim = [x + fixture::RADIUS, y];
    for selected in [true, false] {
        let mut h = open_cutout(session.document().clone());
        if selected {
            click_inspector(&mut h, "Select sketch outline");
            click_plan(&mut h, rim);
        } else {
            click_inspector(&mut h, "Draw outline");
            click_inspector(&mut h, "Circle");
            click_plan(&mut h, fixture::CENTER);
            click_plan(&mut h, rim);
        }
        click_inspector(&mut h, fixture::MAIN_SLAB);
        let definition = apply_cutout(&mut h, main.body);
        if selected {
            assert_eq!(
                definition.outline,
                Some(WallRoute::Sketch {
                    sketch,
                    curves: vec![circle]
                })
            );
        } else {
            assert!(
                matches!(definition.outline, Some(WallRoute::Drawn { curves }) if matches!(curves.as_slice(), [Geometry::Circle { radius_mm, .. }] if (radius_mm - fixture::RADIUS).abs() < 0.1))
            );
        }
        assert_eq!(hit_from_above(&h, fixture::CENTER), None);
        assert_eq!(hit_from_above(&h, fixture::MIXED_INTERIOR), Some(main.body));
        h.click_label("2D");
        assert!(!h.app.current().sketch.architecture_recall().plan);
        assert_eq!(hit_from_above(&h, fixture::CENTER), None);
    }
}

#[test]
fn cutout_selects_the_whole_authored_line_arc_spline_boundary() {
    let (mut session, [main, _]) = fixture::slabs();
    let (sketch, _, curve_ids) = fixture::sketch_with_multiple_outlines(&mut session);
    let mut chosen = open_cutout(session.document().clone());
    click_inspector(&mut chosen, "Select sketch outline");
    click_plan(&mut chosen, fixture::MIXED_INTERIOR);
    click_inspector(&mut chosen, fixture::MAIN_SLAB);
    let definition = apply_cutout(&mut chosen, main.body);
    let Some(WallRoute::Sketch {
        sketch: source,
        curves,
    }) = definition.outline
    else {
        panic!("the chosen region should retain all and only its authored edges");
    };
    assert_eq!(source, sketch);
    let ids = |curves: Vec<EntityId>| {
        curves
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(ids(curves), ids(curve_ids));
    assert_eq!(hit_from_above(&chosen, fixture::MIXED_INTERIOR), None);
}

#[test]
fn cutout_draws_a_closed_line_arc_spline_outline_from_the_viewport() {
    let (mut session, [main, _]) = fixture::slabs();
    fixture::sketch_with_multiple_outlines(&mut session);
    let mut h = open_cutout(session.document().clone());
    click_inspector(&mut h, "Draw outline");
    click_plan(&mut h, fixture::START);
    click_plan(&mut h, fixture::ARC_START);
    click_inspector(&mut h, "Arc");
    click_plan(&mut h, fixture::ARC_THROUGH);
    click_plan(&mut h, fixture::POLES[0]);
    click_inspector(&mut h, "Spline");
    for pole in fixture::POLES.into_iter().skip(1) {
        click_plan(&mut h, pole);
    }
    click_inspector(&mut h, "Finish spline");
    click_inspector(&mut h, "Line");
    for corner in fixture::CLOSURE {
        click_plan(&mut h, corner);
    }
    click_inspector(&mut h, fixture::MAIN_SLAB);
    let definition = apply_cutout(&mut h, main.body);
    let Some(WallRoute::Drawn { curves }) = definition.outline else {
        panic!("the directly drawn outline should remain editable");
    };
    assert_eq!(curves.len(), fixture::mixed_outline().len());
    assert!(matches!(curves[1], Geometry::Arc { .. }));
    assert!(matches!(curves[2], Geometry::BSpline { .. }));
    assert_eq!(hit_from_above(&h, fixture::MIXED_INTERIOR), None);
    assert_eq!(hit_from_above(&h, fixture::CENTER), Some(main.body));
}

#[test]
fn existing_rectangular_cutout_reopens_and_resizes_the_same_legacy_box() {
    let (mut session, [main, _]) = fixture::slabs();
    let body = main.body;
    let at = [2700., 3000.];
    let box_source = model::CompoundCutoutBox::new(model::PlanRectangle {
        center: at.map(model::length),
        width: model::length(500.),
        depth: model::length(400.),
        rotation_deg: 0.,
    });
    let box_id = box_source.id;
    let request = model::CompoundCutoutRequest::new(
        "Existing rectangular cutout",
        CompoundCutoutDefinition {
            outline: None,
            boxes: vec![box_source],
            receivers: vec![model::CompoundCutoutReceiver::new(main)],
            extent: model::CompoundCutoutExtent::ThroughReceivers,
            levels: None,
        },
    );
    let cutout = request.feature;
    let prepared = model::prepare_compound_cutout(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &model::CompoundCutoutChange::Set(Box::new(request)),
    )
    .unwrap();
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();

    let mut h = Harness::new(session.document().clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([feature].into_iter().collect());
    let title = crate::model_tree::feature_operation(h.app.current().session.document(), feature);
    h.click_label(&format!("Edit {title}"));
    assert!(h.modeling());
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Rectangular boxes"));
    h.click_label("Box dimensions");
    h.type_into_field("Width", "720");
    let affected = [at[0] + 300., at[1]];
    assert_eq!(hit_from_above(&h, affected), Some(body));
    preview_and_apply(&mut h);
    let project = h.app.current();
    let updated = model::read_compound_cutout(project.session.document(), cutout).unwrap();
    assert_eq!(updated.outline, None);
    assert_eq!(updated.boxes[0].id, box_id);
    assert_eq!(updated.boxes[0].rectangle.width, model::length(720.));
    assert_eq!(hit_from_above(&h, affected), None);
}

use super::{ui_harness::Harness, *};
use crate::{
    camera::Camera,
    viewport::{Ray, Scene},
};
use multicad_core::{
    commands::Request,
    constraint_sketch::source::Source,
    document::Mutation,
    model::{self, PedestalFootprint, SlabKind, length},
    sketch::Datum,
};

const OUTLINE: [[f64; 2]; 6] = [
    [2600., -500.],
    [3600., -500.],
    [3600., -100.],
    [3000., -100.],
    [3000., 500.],
    [2600., 500.],
];

fn project() -> (Document, EntityId, EntityId, EntityId) {
    let material = |name, color| {
        multicad_core::document::Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: color,
                section_hatch: None,
            },
        )
    };
    let top = material("Buff limestone", [202, 177, 115, 255]);
    let side = material("Blue plaster", [61, 93, 124, 255]);
    let document = Document::new("Pedestal and steps")
        .unwrap()
        .edited(&[
            Mutation::Insert(top.clone()),
            Mutation::Insert(side.clone()),
        ])
        .unwrap();
    let mut session = Session::new(document).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let (_, ground) = model::prepare_level(
        &session,
        0,
        actor(),
        "Ground",
        &model::LevelDefinition {
            elevation: length(0.),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(ground).unwrap();
    let (sketch, edits) = Source::create(Datum::Xy, "L-shaped platform outline").unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Create the source sketch".into(),
            edits,
        })
        .unwrap();
    let mut source = Source::read(session.document(), sketch).unwrap().0;
    let corners = OUTLINE.map(|point| source.add_point(point));
    for (a, b) in corners.into_iter().zip(corners.into_iter().cycle().skip(1)) {
        source.add_line(a, b);
    }
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Draw the L-shaped outline".into(),
            edits,
        })
        .unwrap();
    (session.document().clone(), sketch, top.id, side.id)
}

fn set_plan_camera(h: &mut Harness) {
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [1700., 0., 0.],
        scale: 0.17,
        ..Default::default()
    };
    h.frame(vec![]);
}

fn click_plan(h: &mut Harness, [x, y]: [f32; 2]) {
    let sketch = &h.app.current().sketch;
    let rect = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project([x, y, 0.], rect);
    let point = egui::pos2(x, y);
    assert!(rect.contains(point));
    h.click_at(point);
}

fn inspector_text<'a>(
    output: &'a egui::FullOutput,
    viewport: egui::Rect,
    caption: &'a str,
) -> impl Iterator<Item = egui::Pos2> + 'a {
    output.shapes.iter().filter_map(move |clipped| {
        let egui::Shape::Text(text) = &clipped.shape else {
            return None;
        };
        let center = text.visual_bounding_rect().center();
        (text.galley.text() == caption
            && center.x > viewport.max.x
            && clipped.clip_rect.contains(center))
        .then_some(center)
    })
}

fn choose_inspector_option(h: &mut Harness, label: &str, selected: &str, choice: &str) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    for _ in 0..8 {
        let output = h.render(vec![]);
        let option = inspector_text(&output, viewport, label)
            .next()
            .and_then(|caption| {
                inspector_text(&output, viewport, selected)
                    .find(|point| point.y > caption.y && point.y - caption.y < 44.)
            });
        output.drop_without_applying_deltas();
        if let Some(option) = option {
            h.click_at(option);
            let output = h.render(vec![]);
            let location = inspector_text(&output, viewport, choice).next();
            output.drop_without_applying_deltas();
            h.click_at(location.unwrap_or_else(|| panic!("missing {choice} in the {label} menu")));
            return;
        }
        h.frame(vec![
            egui::Event::PointerMoved(egui::pos2(viewport.max.x + 120., viewport.center().y)),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -100.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        h.frame(vec![]);
    }
    panic!("{label} selector was not visible in the inspector");
}

fn ready(h: &mut Harness) -> std::sync::Arc<Scene> {
    h.until("a checked native Architecture preview", |app| {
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
        "{:?}",
        project.sketch.model_for_tests().error()
    );
    project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)
        .unwrap()
}

fn apply(h: &mut Harness) {
    let revision = h.revision();
    h.click_label("Apply");
    h.until("the native rebuilt scene", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
}

fn hit(scene: &Scene, [x, y]: [f64; 2]) -> Option<(EntityId, f64)> {
    scene
        .pick_face(Ray::new([x, y, 1000.], [0., 0., -1.]).unwrap())
        .map(|hit| (hit.instance, hit.point_mm[2]))
}

#[test]
fn create_rectangular_and_sketch_pedestals_then_preview_a_short_stair_fit() {
    let (document, sketch, top, side) = project();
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
    h.click_label("Ground · 0 mm");
    h.click_label("Structure");
    h.click_label("Pedestal");
    h.type_into_field("Width", "1000");
    h.type_into_field("Depth", "1400");
    h.type_into_field("Pedestal height", "600");
    h.click_label("Place center in view");
    set_plan_camera(&mut h);
    click_plan(&mut h, [1300., 0.]);
    choose_inspector_option(&mut h, "Top material", "Part material", "Buff limestone");
    choose_inspector_option(&mut h, "Side material", "Part material", "Blue plaster");
    ready(&mut h);
    apply(&mut h);
    let document = h.app.current().session.document();
    let rectangle = model::slabs(document).next().unwrap();
    let rectangle_id = rectangle.id;
    let rectangle_source = model::read_slab(document, rectangle_id).unwrap();
    let rectangle_name = document
        .get(rectangle_source.output.body)
        .unwrap()
        .name
        .clone();
    assert_eq!(rectangle_source.kind, SlabKind::Pedestal);
    let finish = rectangle_source.pedestal.as_ref().unwrap();
    assert_eq!(
        (finish.top_material, finish.side_material),
        (Some(top), Some(side))
    );
    let Some(PedestalFootprint::Rectangle { width, depth, .. }) = &finish.footprint else {
        panic!("the pedestal should use rectangular dimensions")
    };
    assert_eq!((width, depth), (&length(1000.), &length(1400.)));
    let scene = h.app.current().scene.visible().unwrap();
    assert_eq!(
        hit(scene, [805., 0.]),
        Some((rectangle_source.output.body, 600.))
    );
    assert!(hit(scene, [1795., 695.]).is_some());
    assert!(hit(scene, [1805., 0.]).is_none());
    assert!(hit(scene, [1300., 705.]).is_none());

    h.click_label("Structure");
    h.click_label("Pedestal");
    h.type_into_field("Pedestal height", "360");
    h.click_label("Select sketch outline");
    set_plan_camera(&mut h);
    h.until("the current closed sketch outline", |app| {
        app.current().sketch.solved_for_tests(sketch).is_some()
    });
    click_plan(&mut h, [3100., -500.]);
    ready(&mut h);
    apply(&mut h);
    let project = h.app.current();
    let document = project.session.document();
    let selected_loop = model::slabs(document)
        .find(|entity| entity.id != rectangle_id)
        .unwrap()
        .id;
    let selected_loop = model::read_slab(document, selected_loop).unwrap();
    assert!(matches!(
        selected_loop.pedestal.unwrap().footprint,
        Some(PedestalFootprint::Sketch { sketch: source, curves })
            if source == sketch && curves.len() == OUTLINE.len()
    ));
    let scene = project.scene.visible().unwrap();
    assert_eq!(
        hit(scene, [2800., 300.]),
        Some((selected_loop.output.body, 360.))
    );
    assert!(hit(scene, [3400., 300.]).is_none());

    h.click_label("Stairs");
    choose_inspector_option(&mut h, "To pedestal", "No pedestal", &rectangle_name);
    h.type_into_field("Width", "600");
    h.type_into_field("Risers", "4");
    set_plan_camera(&mut h);
    click_plan(&mut h, [0., 0.]);
    click_plan(&mut h, [500., 0.]);
    let revision = h.revision();
    let draft = ready(&mut h);
    let at_step = hit(&draft, [805., 0.]).unwrap();
    assert_ne!(at_step.0, rectangle_source.output.body);
    assert!((at_step.1 - 450.).abs() < 1e-6);
    assert_eq!(h.revision(), revision);
    apply(&mut h);
    let project = h.app.current();
    let document = project.session.document();
    let stair_id = model::stairs(document).next().unwrap().id;
    let stair = model::read_stair(document, stair_id).unwrap();
    assert_eq!(stair.to_pedestal, Some(rectangle_id));
    assert_eq!((stair.risers, stair.going), (4, length(270.)));
    assert_eq!(
        hit(project.scene.visible().unwrap(), [805., 0.]),
        Some((stair.output.body, 450.))
    );
}

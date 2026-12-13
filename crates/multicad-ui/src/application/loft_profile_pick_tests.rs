use super::ui_harness::Harness;
use super::*;
use crate::{
    camera::Camera,
    modeling::{AdvancedKind, ModelingTool},
};
use multicad_core::{
    constraint_sketch::source::Source,
    model::{self, AdvancedParameters, AdvancedRequest, LoftParameters, ProfileSource},
    project_file::{self, ProjectFile},
    sketch::Datum,
    sketch_regions,
};

const START: [f32; 3] = [0., 0., 0.];
const MIDDLE_LOW: [f32; 3] = [0., 0., 16.];
const END: [f32; 3] = [0., 0., 48.];
const END_ALTERNATE: [f32; 3] = [30., 0., 48.];

fn sketch_sections(
    document: &mut Document,
    name: &str,
    z: f64,
    centers: &[f64],
    half_size: f64,
) -> Vec<ProfileSource> {
    let (sketch, edits) = Source::create(Datum::Xy, name).unwrap();
    *document = document.edited(&edits).unwrap();
    let (mut source, _, plane) = Source::read(document, sketch).unwrap();
    for &x in centers {
        source
            .add_rectangle([x - half_size, -half_size], [x + half_size, half_size])
            .unwrap();
    }
    let mut plane = document.get(plane).unwrap().clone();
    let EntityData::Plane { origin_mm, .. } = &mut plane.data else {
        unreachable!()
    };
    origin_mm[2] = z;
    let mut edits = source.replace(document, sketch).unwrap();
    edits.push(Mutation::Replace(plane));
    *document = document.edited(&edits).unwrap();
    let regions = sketch_regions::extract(&source);
    centers
        .iter()
        .map(|&x| ProfileSource {
            sketch,
            region: regions
                .regions
                .iter()
                .find(|region| region.contains([x, 0.]).unwrap())
                .unwrap()
                .intent(),
        })
        .collect()
}

fn fixture() -> (Document, [ProfileSource; 5]) {
    let mut document = Document::new("Loft sections in the viewport").unwrap();
    let [start] = sketch_sections(&mut document, "Base outline", 0., &[0.], 9.)
        .try_into()
        .unwrap();
    let [low] = sketch_sections(&mut document, "Lower middle", 16., &[0.], 8.)
        .try_into()
        .unwrap();
    let [high] = sketch_sections(&mut document, "Upper middle", 32., &[0.], 7.)
        .try_into()
        .unwrap();
    let [end, alternate] = sketch_sections(&mut document, "Two end outlines", 48., &[0., 30.], 6.)
        .try_into()
        .unwrap();
    (document, [start, low, high, end, alternate])
}

fn orient(h: &mut Harness) {
    h.app.set_sketch_queries(std::sync::Arc::new(|| {
        Ok(Box::new(multicad_kernel::NativeRegionQueries::default()))
    }));
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: 0.52,
        scale: 8.,
        target: [12., 0., 24.],
        ..Default::default()
    };
    h.frame(vec![]);
    h.until("the current native sketch presentations", |app| {
        let p = app.current();
        p.session
            .document()
            .entities()
            .filter(|entity| matches!(entity.data, EntityData::Sketch { .. }))
            .all(|entity| p.sketch.solved_for_tests(entity.id).is_some())
    });
}

fn point(app: &Application, world: [f32; 3]) -> egui::Pos2 {
    let sketch = &app.current().sketch;
    let viewport = sketch.viewport_rect.unwrap();
    let [x, y, _] = sketch.camera.project(world, viewport);
    let screen = egui::pos2(x, y);
    assert!(viewport.contains(screen), "{screen:?} outside {viewport:?}");
    screen
}

fn profiles(app: &Application) -> Vec<ProfileSource> {
    app.current()
        .sketch
        .model_for_tests()
        .loft_profiles()
        .cloned()
        .collect()
}

fn picking(app: &Application) -> bool {
    app.current()
        .sketch
        .model_for_tests()
        .loft_profile_picking()
}

fn pick(h: &mut Harness, button: &str, world: [f32; 3], expected: &[ProfileSource]) {
    h.click_label(button);
    assert!(picking(&h.app));
    let screen = point(&h.app, world);
    h.click_at(screen);
    h.until("the exact Loft section under the pointer", |app| {
        !picking(app) && profiles(app) == expected
    });
}

fn preview(h: &mut Harness) {
    h.until("the native Loft preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
            || p.sketch.model_for_tests().error().is_some()
    });
    let p = h.app.current();
    assert!(
        p.sketch.model_can_apply(&p.session, &p.resources),
        "Native Loft preview refused the chosen sections: {:?}",
        p.sketch.model_for_tests().error()
    );
    let scene = p
        .sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap();
    assert_eq!(scene.instances().len(), 1);
}

fn assert_outline(h: &mut Harness, corner: [f32; 3], selected: bool) {
    let screen = point(&h.app, corner);
    let output = h.render(vec![]);
    let expected = egui::Color32::from_rgb(255, 195, 80);
    let near = |point: egui::Pos2| point.distance(screen) < 1.;
    let line = output.shapes.iter().any(|clip| match &clip.shape {
        egui::Shape::LineSegment { points, stroke } => {
            stroke.color == expected && points.iter().any(|point| near(*point))
        }
        egui::Shape::Path(path) => {
            path.stroke.color == egui::epaint::ColorMode::Solid(expected)
                && path.points.iter().any(|point| near(*point))
        }
        _ => false,
    });
    output.drop_without_applying_deltas();
    assert_eq!(line, selected, "Loft selection outline at {corner:?}");
}

#[test]
fn loft_profile_pick_names_and_highlights_exact_regions_and_cancel_keeps_end() {
    let (document, [start, _, _, end, alternate]) = fixture();
    let mut h = Harness::new(document.clone());
    h.app
        .invoke(
            Command::Modeling(ModelingTool::Advanced(AdvancedKind::Loft)),
            &[],
            Channel::Ui,
        )
        .unwrap();
    orient(&mut h);
    pick(&mut h, "Select start", START, std::slice::from_ref(&start));
    pick(
        &mut h,
        "Select end",
        END_ALTERNATE,
        &[start.clone(), alternate.clone()],
    );
    let labels = h.texts();
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Base outline · profile "))
    );
    let alternate_caption = labels
        .iter()
        .find(|label| label.starts_with("Two end outlines · profile "))
        .unwrap()
        .clone();
    assert_outline(&mut h, [-9., -9., 0.], true);
    assert_outline(&mut h, [24., -6., 48.], true);
    assert_outline(&mut h, [-6., -6., 48.], false);

    h.click_label("Select end");
    assert!(picking(&h.app));
    h.key(egui::Key::Enter);
    assert!(picking(&h.app));
    h.click_at(point(&h.app, [48., 0., 48.]));
    assert!(picking(&h.app));
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Click inside a visible closed sketch profile.")
    );
    h.key(egui::Key::Escape);
    assert!(h.modeling());
    assert!(!picking(&h.app));
    assert_eq!(profiles(&h.app), [start.clone(), alternate]);
    assert!(h.texts().contains(&alternate_caption));

    pick(&mut h, "Select end", END, &[start.clone(), end.clone()]);
    let labels = h.texts();
    assert!(!labels.contains(&alternate_caption), "{labels:?}");
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Two end outlines · profile "))
    );
    assert_outline(&mut h, [24., -6., 48.], false);
    assert_outline(&mut h, [-6., -6., 48.], true);
    preview(&mut h);
    assert_eq!(h.app.current().session.document(), &document);

    h.click_label("Apply");
    h.until("one applied Loft transaction", |app| {
        app.current().session.revision() == 1
    });
    let saved = h.app.current().session.document();
    let feature = saved
        .entities()
        .find_map(|entity| {
            model::read_advanced(saved, entity.id)
                .ok()
                .map(|(data, _)| data)
        })
        .unwrap();
    assert_eq!(feature.profiles, [start, end]);
}

fn authored_seam(document: &Document, section: &ProfileSource) -> EntityId {
    let (source, _, _) = Source::read(document, section.sketch).unwrap();
    source.sketch.curves[1].id
}

#[test]
fn loft_profile_pick_reopens_saved_seams_and_inserts_and_reorders_an_intermediate() {
    let (document, [start, low, high, end, _]) = fixture();
    let sections = [start.clone(), high.clone(), end.clone()];
    let seams = sections
        .each_ref()
        .map(|section| authored_seam(&document, section));
    let request = AdvancedRequest::new_body(
        "Saved Loft",
        AdvancedParameters::Loft(LoftParameters {
            ruled: true,
            seams: seams.to_vec(),
        }),
        sections.to_vec(),
        None,
    );
    let mut session = Session::new(document).unwrap();
    let prepared = model::prepare_advanced(&session, 0, Actor::local(Channel::Ui), &request)
        .unwrap()
        .prepared;
    session.commit(prepared).unwrap();
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let mut h = Harness::new(opened.clone());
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
    orient(&mut h);
    assert_eq!(profiles(&h.app), sections);
    assert_eq!(
        h.texts()
            .iter()
            .filter(|label| label.as_str() == "Start: Curve 2")
            .count(),
        3
    );
    assert_outline(&mut h, [-7., -7., 32.], true);
    preview(&mut h);

    pick(
        &mut h,
        "Add intermediate section",
        MIDDLE_LOW,
        &[start.clone(), high.clone(), low.clone(), end.clone()],
    );
    h.click_label("Move section earlier");
    assert_eq!(
        profiles(&h.app),
        [start.clone(), low.clone(), high.clone(), end.clone()]
    );
    assert_outline(&mut h, [-8., -8., 16.], true);
    h.click_label("Start: Curve 1");
    h.click_label("Curve 2");
    preview(&mut h);
    assert_eq!(h.app.current().session.document(), &opened);
    h.click_label("Apply");
    h.until("one edited Loft transaction", |app| {
        app.current().session.revision() == 1
    });
    let saved = h.app.current().session.document();
    let (definition, _) = model::read_advanced(saved, request.feature).unwrap();
    assert_eq!(definition.output.body, request.body);
    assert_eq!(definition.profiles, [start, low, high, end]);
    let AdvancedParameters::Loft(parameters) = definition.parameters else {
        unreachable!()
    };
    assert!(parameters.ruled);
    assert_eq!(
        [
            parameters.seams[0],
            parameters.seams[2],
            parameters.seams[3]
        ],
        seams
    );
    assert_eq!(
        parameters.seams[1],
        authored_seam(saved, &definition.profiles[1])
    );
}

#[test]
fn spatial_centerline_can_be_selected_directly_in_loft_and_sweep() {
    use model::spatial;
    let (document, [start, _, _, end, _]) = fixture();
    let mut session = Session::new(document).unwrap();
    let id = EntityId::new();
    let guide = spatial::Sketch {
        start: [0.; 3],
        segments: [[0., 0., 12.], [2., 0., 24.], [2., 2., 36.], [0., 0., 48.]]
            .map(|end| spatial::Segment::new(None, end))
            .to_vec(),
    };
    let prep = spatial::prepare(
        &session,
        0,
        Actor::local(Channel::Ui),
        id,
        "Guide".into(),
        &guide,
    )
    .unwrap();
    session.commit(prep).unwrap();
    for kind in [AdvancedKind::Loft, AdvancedKind::Sweep] {
        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1480., 1100.));
        h.app
            .invoke(
                Command::Modeling(ModelingTool::Advanced(kind)),
                &[],
                Channel::Ui,
            )
            .unwrap();
        orient(&mut h);
        if kind == AdvancedKind::Loft {
            pick(&mut h, "Select start", START, std::slice::from_ref(&start));
            pick(&mut h, "Select end", END, &[start.clone(), end.clone()]);
            h.click_label("No centerline");
        } else {
            h.click_label("Section profile");
            h.click_label("Base outline · profile 1 (4 boundary curves)");
            h.click_label("Choose 3D sketch");
        }
        h.click_label("Guide · 4");
        preview(&mut h);
        h.click_label("Apply");
        h.until("applied guided feature", |a| {
            a.current().session.revision() == 1
        });
        let doc = h.app.current().session.document();
        let data = doc
            .entities()
            .find_map(|e| model::read_advanced(doc, e.id).ok())
            .unwrap()
            .0;
        assert_eq!(data.path, Some(guide.path(id)));
    }
}

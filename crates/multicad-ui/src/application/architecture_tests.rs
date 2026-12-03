use super::*;
use crate::{architecture_navigation::Category, modeling::ModelingTool};

#[test]
fn stair_viewport_snaps_angles_and_wall_clearance_and_applies_its_drawn_footprint() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{model, parameters::Unit, sketch::Datum};
    use multicad_model::Compiler;
    use multicad_precision::PortableMath as _;

    let actor = || Actor::local(Channel::Ui);
    let mut session =
        Session::new(Document::new("Stair placement beside a wall").unwrap()).unwrap();
    let (level, prepared) = model::prepare_level(
        &session,
        0,
        actor(),
        "Ground",
        &model::LevelDefinition {
            elevation: model::length(0.),
            height: model::length(3000.),
            slab_thickness: model::length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let wall_type = model::NewType::new(
        "Wall 200",
        model::NewTypeKind::Wall(model::WallTypeDefinition {
            thickness: model::length(200.),
            height: model::length(2500.),
            justification: model::Justification::Center,
            material: None,
        }),
    );
    let wall = model::WallRequest::new(
        "Clearance wall",
        model::WallDefinition {
            automatic_slab: false,
            layer_placement: None,
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            wall_type: wall_type.id,
            path: [[0., 0.], [8000., 0.]]
                .map(|at| at.map(model::length))
                .to_vec(),
            closed: false,
            level: Some(level),
            base_z: model::length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let prepared = model::prepare_wall_change(
        &session,
        session.revision(),
        actor(),
        &[wall_type],
        &model::WallChange::Create(&wall),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let source = session.document().clone();
    let size = egui::vec2(1360., 860.);
    let open = |document: &Document| {
        let mut h = Harness::with_size(document.clone(), size);
        h.click_label("Architecture");
        h.click_label("3D");
        assert!(h.app.current().sketch.architecture_recall().plan);
        h.click_label("Stairs");
        h.app.current_mut().sketch.camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [3600., 2200., 0.],
            scale: 0.075,
            perspective: false,
        };
        h.frame(vec![]);
        h
    };
    let point = |h: &mut Harness, [x, y]: [f32; 2], shift, clicked| {
        let project = h.app.current();
        let rect = project.sketch.viewport_rect.unwrap();
        let [x, y, _] = project.sketch.camera.project([x, y, 0.], rect);
        let pos = egui::pos2(x, y);
        assert!(rect.contains(pos), "stair pointer {pos:?} outside {rect:?}");
        let modifiers = if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        if clicked {
            for pressed in [true, false] {
                let mut events = vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ];
                if shift && !pressed {
                    // Shift was held on mouse release, even though it is up
                    // when the same frame's event batch finishes.
                    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                }
                paint(&mut h.app, &h.ctx, size, events).drop_without_applying_deltas();
            }
        }
        let live_modifiers = if clicked {
            egui::Modifiers::NONE
        } else {
            modifiers
        };
        paint(
            &mut h.app,
            &h.ctx,
            size,
            vec![
                egui::Event::ModifiersChanged(live_modifiers),
                egui::Event::PointerMoved(pos),
            ],
        )
    };
    let length = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).portable_hypot(a[1] - b[1]);
    let outline = |h: &Harness, output: egui::FullOutput| {
        let project = h.app.current();
        let camera = project.sketch.camera;
        let rect = project.sketch.viewport_rect.unwrap();
        let footprint = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Path(path)
                    if path.points.len() == 5 && path.points.first() == path.points.last() =>
                {
                    Some(std::array::from_fn::<_, 4, _>(|index| {
                        camera
                            .on_plane(path.points[index], rect, Datum::Xy.frame())
                            .unwrap()
                    }))
                }
                _ => None,
            })
            .find(|points| {
                (length(points[0], points[1]) - 4320.).abs() < 0.02
                    && (length(points[1], points[2]) - 1000.).abs() < 0.02
            })
            .expect("the drawn 4320 × 1000 mm stair footprint");
        output.drop_without_applying_deltas();
        footprint
    };
    let close = |actual: f64, expected: f64| {
        assert!(
            (actual - expected).abs() < 0.02,
            "{actual}, expected {expected}"
        );
    };
    let position = |footprint: [[f64; 2]; 4], at: [f64; 2], degrees: f64| {
        for axis in 0..2 {
            close((footprint[0][axis] + footprint[3][axis]) * 0.5, at[axis]);
        }
        let [a, b, _, _] = footprint;
        close(
            (b[1] - a[1]).portable_atan2(b[0] - a[0]).to_degrees(),
            degrees,
        );
    };
    let apply = |h: &mut Harness,
                 before: &Document,
                 footprint: [[f64; 2]; 4],
                 at: [f64; 2],
                 degrees: f64| {
        h.until("an applicable stair preview", |app| {
            let p = app.current();
            assert_eq!(p.sketch.model_for_tests().error(), None, "stair preview");
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), before);
        h.click_label("Apply");
        h.until("the applied stair", |app| {
            app.current().session.revision() == 1
        });
        let document = h.app.current().session.document();
        let feature = document
            .entities()
            .find(|entity| {
                matches!(&entity.data, EntityData::Feature { definition, .. }
                if definition.type_id == model::STAIR_TYPE)
            })
            .unwrap()
            .id;
        let stair = model::read_stair(document, feature).unwrap();
        assert_eq!(stair.level, level);
        close(stair.direction_deg, degrees);
        for (coordinate, expected) in stair.start.iter().zip(at) {
            close(
                coordinate.value_in(Unit::Millimeter, None).unwrap(),
                expected,
            );
        }
        let compiled = Compiler::default().compile(document, h.revision()).unwrap();
        assert_eq!(compiled.snapshot().bodies[&stair.output.body], feature);
        let shape = &compiled.snapshot().shapes[&feature];
        assert_eq!(shape.solid_count, 1);
        for axis in 0..2 {
            let coords = footprint.iter().map(|point| point[axis]);
            close(
                shape.bounds.min[axis],
                coords.clone().fold(f64::INFINITY, f64::min),
            );
            close(
                shape.bounds.max[axis],
                coords.fold(f64::NEG_INFINITY, f64::max),
            );
        }
        close(shape.bounds.min[2], 0.);
        close(shape.bounds.max[2], 3000.);
        let expected = 270. * (3000. / 16.) * 1000. * (1..=16).sum::<u32>() as f64;
        assert!((shape.volume_mm3 - expected).abs() < 1e-2);
    };

    let mut h = open(&source);
    for y in [640., 420.] {
        let output = point(&mut h, [1500., y], false, false);
        let footprint = outline(&h, output);
        position(footprint, [1500., 600.], 0.);
        close(footprint[0][1], 100.);
    }
    let output = point(&mut h, [1534., 423.], true, false);
    position(outline(&h, output), [1534., 423.], 0.);
    let picking_direction = |h: &mut Harness| {
        h.texts()
            .iter()
            .any(|text| text.contains("Click to set the walking direction"))
    };
    point(&mut h, [1500., 420.], false, true).drop_without_applying_deltas();
    point(&mut h, [1500., 420.], false, true).drop_without_applying_deltas();
    assert!(
        picking_direction(&mut h),
        "clicking the same pointer after the first riser snaps does not set a direction"
    );
    let blocked = point(&mut h, [1500., -1000.], false, true);
    assert!(blocked.shapes.iter().any(|entry| matches!(&entry.shape,
        egui::Shape::Text(text) if text.galley.text().contains("Stair footprint overlaps a wall")
    )));
    blocked.drop_without_applying_deltas();
    assert!(picking_direction(&mut h));
    let output = point(&mut h, [2500., 637.], false, false);
    let footprint = outline(&h, output);
    position(footprint, [1500., 600.], 0.);
    point(&mut h, [2500., 637.], false, true).drop_without_applying_deltas();
    apply(&mut h, &source, footprint, [1500., 600.], 0.);

    for (first, at, aim, shift, degrees) in [
        ([2003., 2004.], [2000., 2000.], [3000., 2540.], false, 45.),
        ([2003., 2004.], [2000., 2000.], [2140., 3000.], false, 90.),
        (
            [2033., 2237.],
            [2033., 2237.],
            [3033., 2737.],
            true,
            500_f64.portable_atan2(1000.).to_degrees(),
        ),
    ] {
        let mut h = open(&source);
        point(&mut h, first, shift, true).drop_without_applying_deltas();
        let output = point(&mut h, aim, shift, false);
        let footprint = outline(&h, output);
        position(footprint, at, degrees);
        point(&mut h, aim, shift, true).drop_without_applying_deltas();
        apply(&mut h, &source, footprint, at, degrees);
    }

    let mut placed = Session::new(source.clone()).unwrap();
    let translate_y = |y| model::NumericTransform {
        translation: [0., y, 0.].map(model::length),
        ..Default::default()
    };
    let move_wall = model::TransformRequest::new(
        model::BodyInput {
            body: wall.body,
            producer: wall.feature,
        },
        translate_y(1500.),
    );
    let prepared =
        model::prepare_transform(&placed, placed.revision(), actor(), &move_wall).unwrap();
    placed.commit(prepared.prepared).unwrap();
    let copy_wall = model::InstanceCopyRequest::new(
        model::InstanceCopySource::Part {
            source: model::BodyInput {
                body: wall.body,
                producer: move_wall.feature,
            },
        },
        translate_y(1800.),
    );
    let prepared =
        model::prepare_instance_copies(&placed, placed.revision(), actor(), &[copy_wall]).unwrap();
    placed.commit(prepared.prepared).unwrap();

    let mut h = open(placed.document());
    let old_path = point(&mut h, [1500., 640.], false, false);
    position(outline(&h, old_path), [1500., 640.], 0.);
    for (hover_y, expected_y, wall_face_y) in [(2140., 2100., 1600.), (3940., 3900., 3400.)] {
        let output = point(&mut h, [1500., hover_y], false, false);
        let footprint = outline(&h, output);
        position(footprint, [1500., expected_y], 0.);
        close(footprint[0][1], wall_face_y);
    }
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), placed.document());

    let mut boundary = model::read_wall(session.document(), wall.feature).unwrap();
    boundary.closed = true;
    boundary.path = [[2200., 0.], [4800., 0.], [4800., 6200.], [2200., 6200.]]
        .map(|at| at.map(model::length))
        .to_vec();
    let prepared = model::prepare_wall_edit(
        &session,
        session.revision(),
        actor(),
        wall.feature,
        &boundary,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let narrow = session.document();
    let mut h = open(narrow);
    let output = point(&mut h, [3500., 1500.], true, false);
    let eastward = outline(&h, output);
    position(eastward, [3500., 1500.], 0.);
    assert!(
        eastward[1][0] > 4900.,
        "the default heading crosses the east wall"
    );
    let output = point(&mut h, [3500., 1500.], false, false);
    position(outline(&h, output), [3500., 1500.], 90.);
    point(&mut h, [3500., 1500.], false, true).drop_without_applying_deltas();
    assert!(picking_direction(&mut h));
    let output = point(&mut h, [3500., 2500.], false, false);
    let footprint = outline(&h, output);
    position(footprint, [3500., 1500.], 90.);
    point(&mut h, [3500., 2500.], false, true).drop_without_applying_deltas();
    apply(&mut h, narrow, footprint, [3500., 1500.], 90.);
}

#[test]
fn saved_architecture_views_restore_known_world_and_missing_levels_without_changing_source() {
    use crate::{architecture_view::Recall, recent_projects::RecentView};
    let (session, levels, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    for level in [Some(levels[1]), None, Some(EntityId::new())] {
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.current_mut()
            .sketch
            .restore_architecture_view(Recall { plan: true, level });
        app.tab = app
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
            .unwrap();
        app.current_mut().architecture_category = Some(Category::Electrical);
        app.remember_current_view();
        let saved = app.current().view.clone();
        assert_eq!(saved.architecture, Some(Recall { plan: true, level }));
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.current_mut().view = saved;
        app.restore_current_view();
        let ctx = context(1.);
        paint(&mut app, &ctx, egui::vec2(1360., 860.), vec![]);
        assert_eq!(
            app.current().sketch.architecture_recall(),
            Recall { plan: true, level }
        );
        assert_eq!(
            app.active_architecture_category(),
            Some(Category::Electrical)
        );
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.current_mut().view = RecentView {
        mode: Mode::Model,
        workspace: "Architecture".into(),
        architecture: None,
    };
    app.restore_current_view();
    paint(&mut app, &context(1.), egui::vec2(1360., 860.), vec![]);
    assert_eq!(
        app.current().sketch.architecture_recall(),
        Recall {
            plan: false,
            level: Some(levels[0])
        }
    );
    assert_eq!(app.current().session.document(), &source);
}

#[test]
fn architecture_plan_and_level_buttons_are_source_neutral_at_compact_and_native_scales() {
    for (size, density) in [
        (egui::vec2(1100., 700.), 1.),
        (egui::vec2(1360., 860.), 1.),
        (egui::vec2(1360., 860.), 2.),
    ] {
        let (session, levels, bodies, _) = crate::architecture_view::tests::building();
        let mut app = app();
        *app.current_mut() = Project::new(session.document().clone()).unwrap();
        app.tab = app
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
            .unwrap();
        let ctx = context(density);
        let before = app.current().session.document().clone();
        app.set_scene_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.current().scene.is_current(
            app.current().session.document().id(),
            app.current().session.revision(),
        ) {
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
            assert!(
                std::time::Instant::now() < deadline,
                "native level scene timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for _ in 0..3 {
            paint(&mut app, &ctx, size, vec![]);
        }
        let mut out = paint(&mut app, &ctx, size, vec![]);
        for _ in 0..3 {
            let position = bounds(&out, "3D").center();
            out = click(&mut app, &ctx, size, position);
            assert!(app.current().sketch.architecture_recall().plan);
            let position = bounds(&out, "Upper · 3000 mm").center();
            out = click(&mut app, &ctx, size, position);
            assert_eq!(
                app.current().sketch.architecture_recall().level,
                Some(levels[1])
            );
            assert_eq!(app.current().sketch.camera.target[2], 3000.);
            assert!(!app.current().sketch.camera.perspective);
            out = click(
                &mut app,
                &ctx,
                size,
                bounds(&out, "Floor slab · Upper floor").center(),
            );
            assert_eq!(app.current().sketch.selected_solid(), Some(bodies[1]));
            let position = bounds(&out, "2D").center();
            out = click(&mut app, &ctx, size, position);
            assert!(!app.current().sketch.architecture_recall().plan);
            assert_eq!(
                app.current().sketch.architecture_recall().level,
                Some(levels[1])
            );
            assert_eq!(app.current().sketch.selected_solid(), Some(bodies[1]));
        }
        for label in ["Create level above", "Create level below"] {
            let action = bounds(&out, label);
            assert!(
                action.center().x < 225.,
                "{label} is in the left level list"
            );
            out = click(&mut app, &ctx, size, action.center());
            for label in ["Pick wall top", "Pick wall base"] {
                assert!(bounds(&out, label).is_positive());
            }
            assert!(
                out.shapes
                    .iter()
                    .any(|entry| matches!(&entry.shape, egui::Shape::Text(text)
                if text.galley.text() == "Reference level · Upper"))
            );
            let cancel = bounds(&out, "Cancel").center();
            out = click(&mut app, &ctx, size, cancel);
        }
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
    }
}
#[test]
fn planting_entry_from_upper_plan_explicitly_selects_world_without_reassigning_source() {
    for (size, density, entry) in [
        (egui::vec2(1100., 700.), 1., 0),
        (egui::vec2(1360., 860.), 2., 0),
        (egui::vec2(1100., 700.), 1., 1),
        (egui::vec2(1360., 860.), 2., 1),
        (egui::vec2(1100., 700.), 1., 2),
    ] {
        let (session, levels, _, _) = crate::architecture_view::tests::building();
        let source = session.document().clone();
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        if entry == 0 {
            app.tab = app
                .registry
                .workspace(Mode::Model)
                .tabs
                .iter()
                .position(|tab| tab.title == "Architecture")
                .unwrap();
        }
        if entry != 2 {
            app.current_mut()
                .sketch
                .restore_architecture_view(crate::architecture_view::Recall {
                    plan: true,
                    level: Some(levels[1]),
                });
        }
        let ctx = context(density);
        if entry == 0 {
            let out = paint(&mut app, &ctx, size, vec![]);
            let out = click(&mut app, &ctx, size, bounds(&out, "Landscaping").center());
            click(&mut app, &ctx, size, bounds(&out, "Planting").center())
                .drop_without_applying_deltas();
        } else {
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
            assert_eq!(
                app.registry.workspace(Mode::Model).tabs[app.tab].title,
                "Common"
            );
            app.invoke(Command::Modeling(ModelingTool::Plant), &[], Channel::Ui)
                .unwrap();
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        }
        assert_eq!(
            app.current().sketch.architecture_recall(),
            crate::architecture_view::Recall {
                plan: entry != 2,
                level: None
            }
        );
        if entry != 2 {
            assert_eq!(app.current().sketch.camera.target[2], 0.);
        }
        assert!(app.current().sketch.model_active());
        app.current_mut().sketch.cancel_model();
        assert_eq!(app.current().session.document(), &source);
    }
}
struct Memory;
#[test]
fn pending_model_keeps_its_level_when_the_user_views_another_floor() {
    let (session, levels, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: Some(levels[0]),
        });
    let ctx = context(1.);
    let size = egui::vec2(1100., 700.);
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    click(
        &mut app,
        &ctx,
        size,
        bounds(&out, "Upper · 3000 mm").center(),
    )
    .drop_without_applying_deltas();
    assert_eq!(
        app.current().sketch.architecture_recall().level,
        Some(levels[1])
    );
    assert_eq!(app.current().sketch.camera.target[2], 3000.);
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &source);
    // Wall is a drawing tool (CAD-427): click its two corners, then Enter.
    let viewport = app
        .current()
        .sketch
        .viewport_rect
        .expect("painted viewport");
    for at in [
        viewport.center() + egui::vec2(-150., 40.),
        viewport.center() + egui::vec2(150., 40.),
    ] {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    paint(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    )
    .drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &source);
    app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !app
        .current()
        .sketch
        .model_can_apply(&app.current().session, &app.current().resources)
    {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        assert!(
            std::time::Instant::now() < deadline,
            "native wall preview timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(app.current().session.document(), &source);
    app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    let wall = multicad_core::model::walls(app.current().session.document())
        .next()
        .unwrap();
    assert_eq!(
        multicad_core::model::read_wall(app.current().session.document(), wall.id)
            .unwrap()
            .level,
        Some(levels[0])
    );
    app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &source);
}
impl DocumentStorage for Memory {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("read-only test".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("read-only test".into())
    }
}
fn app() -> Application {
    let mut app = Application::new(Box::new(Memory)).unwrap();
    app.mode = Mode::Model;
    app
}
fn context(density: f32) -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("architecture-test-density"), density));
    ctx
}
fn paint(
    app: &mut Application,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let density = ctx
        .data(|data| data.get_temp::<f32>(egui::Id::new("architecture-test-density")))
        .unwrap_or(1.);
    let mut input = egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(density);
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    assert_eq!(output.pixels_per_point, density);
    output.textures_delta.clear();
    output
}
fn control_bounds(out: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    let tree = out
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("accessible native controls");
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .map(|r| {
            egui::Rect::from_min_max(
                egui::pos2(r.x0 as f32, r.y0 as f32),
                egui::pos2(r.x1 as f32, r.y1 as f32),
            )
        })
        .max_by(|a, b| a.height().total_cmp(&b.height()))
}
fn bounds(out: &egui::FullOutput, label: &str) -> egui::Rect {
    control_bounds(out, label).unwrap_or_else(|| panic!("Missing accessible control {label}"))
}
fn click(
    app: &mut Application,
    ctx: &egui::Context,
    size: egui::Vec2,
    pos: egui::Pos2,
) -> egui::FullOutput {
    for pressed in [true, false] {
        paint(
            app,
            ctx,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        )
        .drop_without_applying_deltas();
    }
    paint(app, ctx, size, vec![])
}
#[test]
fn category_tabs_replace_the_peer_row_and_keep_the_model_viewport_in_place() {
    for (size, density) in [
        (egui::vec2(1024., 600.), 1.),
        (egui::vec2(1360., 860.), 1.),
        (egui::vec2(1360., 860.), 2.),
    ] {
        let ctx = context(density);
        let mut app = app();
        let source = app.current().session.document().clone();
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        let common = paint(&mut app, &ctx, size, vec![]);
        let architecture = bounds(&common, "Architecture");
        let row_y = architecture.center().y;
        let root = click(&mut app, &ctx, size, architecture.center());
        let viewport_y = app.current().sketch.viewport_rect.unwrap().min.y;
        let root_tools = ["Wall", "Door", "Window", "Cutout", "Levels", "Stairs"];
        for label in root_tools {
            let tool = bounds(&root, label);
            assert!(tool.min.y >= architecture.max.y && tool.max.y <= viewport_y);
        }
        let water = bounds(&root, "Water");
        assert!(water.min.y >= architecture.max.y);
        let mut nested = click(&mut app, &ctx, size, water.center());
        for (category, tool) in [
            (Category::Water, "Kitchen sink"),
            (Category::Electrical, "Switch"),
            (Category::Heating, "Radiator"),
            (Category::Furniture, "Add Cabinet"),
            (Category::Landscaping, "Planting"),
        ] {
            if category != Category::Water {
                let target = bounds(&nested, category.label()).center();
                nested = click(&mut app, &ctx, size, target);
            }
            assert_eq!(app.active_architecture_category(), Some(category));
            let parent = bounds(&nested, "Architecture");
            let mut right = parent.max.x;
            assert!((parent.center().y - row_y).abs() < 1.);
            for option in Category::ALL {
                let tab = bounds(&nested, option.label());
                assert!((tab.center().y - row_y).abs() < 1., "{option:?}");
                assert!(tab.min.x >= right && tab.max.x <= size.x, "{option:?}");
                right = tab.max.x;
            }
            for label in [
                "Common",
                "Wood",
                "Metal",
                "Mechanical",
                "Other",
                "Relations",
            ]
            .into_iter()
            .chain(root_tools)
            {
                assert!(control_bounds(&nested, label).is_none(), "{label}");
            }
            let tool = bounds(&nested, tool);
            assert!(tool.min.x >= 0. && tool.max.x <= size.x);
            assert!(tool.min.y >= parent.max.y && tool.max.y <= viewport_y);
            assert!((app.current().sketch.viewport_rect.unwrap().min.y - viewport_y).abs() < 1.);
            assert_eq!(app.current().session.document(), &source);
            assert!(!app.current().sketch.model_interaction_active());
        }
        let parent = bounds(&nested, "Architecture").center();
        let restored = click(&mut app, &ctx, size, parent);
        assert_eq!(app.active_architecture_category(), None);
        assert!((bounds(&restored, "Common").center().y - row_y).abs() < 1.);
        assert!((app.current().sketch.viewport_rect.unwrap().min.y - viewport_y).abs() < 1.);
        for label in root_tools {
            assert!(
                (bounds(&restored, label).center().y - bounds(&root, label).center().y).abs() < 1.
            );
        }
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[test]
fn architecture_ribbon_opens_only_the_chosen_inspector() {
    let (session, _, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    for (width, density) in [(1024., 1.), (1360., 2.)] {
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let ctx = context(density);
        let size = egui::vec2(width, 1520.);
        let out = paint(&mut app, &ctx, size, vec![]);
        click(&mut app, &ctx, size, bounds(&out, "Architecture").center())
            .drop_without_applying_deltas();

        for (tool, group, field) in [
            (ModelingTool::Level, None, "Floor-to-floor height"),
            (ModelingTool::Stair, None, "From level"),
            (ModelingTool::Slab, Some("Floors"), "Slab outline"),
            (ModelingTool::Pedestal, Some("Floors"), "Pedestal height"),
            (
                ModelingTool::DrawingGuide,
                Some("Guides & clearances"),
                "Cut height",
            ),
            (
                ModelingTool::ServiceEnvelope,
                Some("Guides & clearances"),
                "Target Part or Instance",
            ),
            (ModelingTool::Equipment, None, "Floor datum"),
            (ModelingTool::Plant, Some("Landscaping"), "Canopy / spread"),
        ] {
            let mut out = paint(&mut app, &ctx, size, vec![]);
            if let Some(group) = group {
                out = click(&mut app, &ctx, size, bounds(&out, group).center());
            }
            let action = bounds(&out, tool.label()).center();
            out = click(&mut app, &ctx, size, action);
            assert!(app.tool_active(Command::Modeling(tool)), "{tool:?}");
            let viewport = app.current().sketch.viewport_rect.unwrap();
            let inspector_labels: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.pos.x >= viewport.right() => {
                        Some(text.galley.text())
                    }
                    _ => None,
                })
                .collect();
            assert!(
                inspector_labels.contains(&field),
                "{tool:?}: {inspector_labels:?}"
            );
            for other in [
                ModelingTool::Slab,
                ModelingTool::Pedestal,
                ModelingTool::DrawingGuide,
                ModelingTool::ServiceEnvelope,
                ModelingTool::Plant,
                ModelingTool::Equipment,
            ] {
                if other != tool {
                    assert!(
                        !inspector_labels.contains(&other.label()),
                        "{tool:?}: {other:?}"
                    );
                }
            }
            out.drop_without_applying_deltas();
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[test]
fn tab_cycles_architecture_categories_and_shift_tab_from_water_returns_to_root() {
    let mut app = app();
    let source = app.current().session.document().clone();
    let ctx = context(1.);
    let size = egui::vec2(1024., 600.);
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    for (modifiers, expected) in [
        (egui::Modifiers::NONE, Some(Category::Electrical)),
        (egui::Modifiers::SHIFT, Some(Category::Water)),
        (egui::Modifiers::SHIFT, None),
    ] {
        for pressed in [true, false] {
            paint(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(app.active_architecture_category(), expected);
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    let architecture = bounds(&out, "Architecture");
    assert!((bounds(&out, "Common").center().y - architecture.center().y).abs() < 1.);
    assert!(bounds(&out, "Water").min.y >= architecture.max.y);
    assert!(!app.current().sketch.model_interaction_active());
    assert_eq!(app.current().session.document(), &source);
    assert_eq!(app.current().session.revision(), 0);
}

#[test]
fn category_context_is_per_project_and_saved_subpaths_restore_without_running_tools() {
    let mut app = app();
    let first = app.current().session.document().clone();
    app.invoke(
        Command::ArchitectureCategory(Category::Furniture),
        &[],
        Channel::CommandLine,
    )
    .unwrap();
    app.remember_current_view();
    assert_eq!(app.current().view.workspace, "Architecture / Furniture");
    app.projects
        .push(Project::new(Document::new("Second project").unwrap()).unwrap());
    app.activate_project(1);
    assert_eq!(app.current().architecture_category, None);
    app.mode = Mode::Model;
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    app.activate_project(0);
    assert_eq!(
        app.active_architecture_category(),
        Some(Category::Furniture)
    );
    assert_eq!(app.current().session.document(), &first);
    assert!(!app.current().sketch.model_interaction_active());
    for category in Category::ALL {
        app.current_mut().architecture_category = None;
        app.current_mut().view = crate::recent_projects::RecentView {
            mode: Mode::Model,
            workspace: category.workspace().into(),
            ..Default::default()
        };
        app.restore_current_view();
        assert_eq!(app.active_architecture_category(), Some(category));
        assert_eq!(app.current().session.document(), &first);
    }
    app.current_mut().view.workspace = "Architecture / future category".into();
    app.restore_current_view();
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Architecture"
    );
    assert!(
        app.invoke(
            Command::ArchitectureCategory(Category::Electrical),
            &["unexpected"],
            Channel::CommandLine
        )
        .is_err()
    );
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(app.current().session.document(), &first);
}
#[test]
fn preset_commands_open_the_chosen_native_form_and_navigation_preserves_it_until_cancel() {
    use crate::modeling::native_fixture::NativeBackend;
    use multicad_core::equipment::Kind;
    let mut app = app();
    let ctx = context(1.);
    let size = egui::vec2(1360., 860.);
    let before = app.current().session.document().clone();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let preset = app.registry.parse_line("junction-box").unwrap().0;
    assert_eq!(preset, Command::EquipmentPreset(Kind::JunctionBox));
    assert!(app.enabled(preset));
    app.invoke(preset, &[], Channel::CommandLine).unwrap();
    assert!(app.current().sketch.model_active());
    assert!(app.tool_active(preset));
    assert_eq!(
        app.active_architecture_category(),
        Some(Category::Electrical)
    );
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some(Kind::JunctionBox.preset().name)),
        "The actual inspector name must use the chosen family"
    );
    let parent = bounds(&out, "Architecture").center();
    let root = click(&mut app, &ctx, size, parent);
    assert!(app.current().sketch.model_active());
    assert!(app.tool_active(preset));
    assert_eq!(app.current().session.document(), &before);
    let water = bounds(&root, "Water").center();
    click(&mut app, &ctx, size, water).drop_without_applying_deltas();
    assert!(app.current().sketch.model_active());
    assert_eq!(app.active_architecture_category(), Some(Category::Water));
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert!(!app.current().sketch.model_interaction_active());
    assert!(!app.tool_active(preset));
    assert_eq!(app.current().session.document(), &before);
    let stairs = app.registry.parse_line("stairs").unwrap().0;
    assert_eq!(stairs, Command::Modeling(ModelingTool::Stair));
    app.invoke(stairs, &[], Channel::CommandLine).unwrap();
    assert!(app.current().sketch.model_active());
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Architecture"
    );
    assert_eq!(app.current().session.document(), &before);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
}

#[test]
fn saved_feature_edit_does_not_highlight_the_previous_creation_tool() {
    use crate::modeling::native_fixture::NativeBackend;
    let bytes = include_bytes!("../../../../examples/apartment.tcd");
    let project = multicad_core::project_file::read(
        &mut &bytes[..],
        multicad_core::project_file::FileLimits::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let before = project.document;
    let feature = multicad_core::model::walls(&before).next().unwrap().id;
    let mut app = app();
    *app.current_mut() = Project::new(before.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let ctx = context(1.);
    let size = egui::vec2(1100., 700.);
    let window = Command::Modeling(ModelingTool::Window);
    let wall = Command::Modeling(ModelingTool::Wall);
    app.invoke(window, &[], Channel::Ui).unwrap();
    assert!(app.tool_active(window));
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    let project = app.current_mut();
    project
        .sketch
        .begin_feature_edit(
            &project.session,
            &project.resources,
            &project.scene,
            feature,
            Channel::Ui,
        )
        .unwrap();
    assert_eq!(app.current().sketch.model_label(), "Feature edit");
    for _ in 0..3 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let output = paint(&mut app, &ctx, size, vec![]);
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    for label in ["Window", "Wall"] {
        let selected = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.toggled())
                    .flatten()
            })
            .unwrap();
        assert_eq!(selected, egui::accesskit::Toggled::False, "{label}");
    }
    output.drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &before);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(wall, &[], Channel::Ui).unwrap();
    assert!(app.tool_active(wall));
    assert!(!app.tool_active(window));
}

#[test]
fn library_browser_highlight_does_not_revive_a_cancelled_equipment_preset() {
    use crate::modeling::native_fixture::NativeBackend;
    use multicad_core::equipment::Kind;
    let mut app = app();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let ctx = context(1.);
    let size = egui::vec2(1360., 860.);
    let before = app.current().session.document().clone();
    let dishwasher = Command::EquipmentPreset(Kind::Dishwasher);
    let library = Command::Extension("library");
    let assert_selected = |out: &egui::FullOutput, label: &str, selected: bool| {
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let actual = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.toggled())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing selectable ribbon control {label}"));
        assert_eq!(actual, egui::accesskit::Toggled::from(selected), "{label}");
    };
    app.invoke(dishwasher, &[], Channel::Ui).unwrap();
    for _ in 0..3 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", true);
    out.drop_without_applying_deltas();
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    app.invoke(library, &[], Channel::Ui).unwrap();
    for _ in 0..2 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", false);
    assert_selected(&out, "Symbol library", true);
    out.drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Symbol library", true);
    out.drop_without_applying_deltas();
    app.invoke(library, &[], Channel::Ui).unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Symbol library", false);
    out.drop_without_applying_deltas();
    assert!(!app.tool_active(dishwasher));
    assert!(!app.current().sketch.symbol_active());
    app.invoke(dishwasher, &[], Channel::Ui).unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", true);
    assert_selected(&out, "Symbol library", false);
    out.drop_without_applying_deltas();
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
}
#[test]
fn the_wall_start_uses_coordinate_entry_before_model_shortcuts() {
    let mut app = app();
    *app.current_mut() = Project::new(Document::new("Wall keyboard start").unwrap()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: None,
        });
    let ctx = context(1.);
    let size = egui::vec2(1400., 2400.);
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    paint(
        &mut app,
        &ctx,
        size,
        vec![
            egui::Event::Text("100;200".into()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    )
    .drop_without_applying_deltas();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert!(app.current().sketch.model_active());
    assert!(control_bounds(&out, "Finish").is_some());
    let coordinates: Vec<_> = out
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        })
        .collect();
    assert!(coordinates.contains(&"100.000 mm"), "{coordinates:?}");
    assert!(coordinates.contains(&"200.000 mm"), "{coordinates:?}");
    out.drop_without_applying_deltas();
    assert_eq!(app.current().session.revision(), 0);
}

#[test]
fn enter_and_escape_finish_or_cancel_the_wall_path_before_they_apply_or_discard_the_form() {
    let source = Document::new("Wall path keys").unwrap();
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: None,
        });
    let ctx = context(1.);
    let size = egui::vec2(1400., 2400.);
    let key = |app: &mut Application, key: egui::Key| {
        paint(
            app,
            &ctx,
            size,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        )
        .drop_without_applying_deltas();
        paint(app, &ctx, size, vec![])
    };
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    // Wall starts drawing at once (CAD-427): no seeded wall, the path's
    // Finish control is shown before any click.
    let out = paint(&mut app, &ctx, size, vec![]);
    assert!(control_bounds(&out, "Finish").is_some());
    out.drop_without_applying_deltas();
    // Two viewport clicks place the corners of a new path.
    let viewport = app
        .current()
        .sketch
        .viewport_rect
        .expect("painted viewport");
    let points = [
        viewport.center() + egui::vec2(-150., 40.),
        viewport.center() + egui::vec2(150., 40.),
    ];
    for at in points {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    // Enter finishes the path; the form stays open and nothing is applied.
    let out = key(&mut app, egui::Key::Enter);
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &source);
    assert!(control_bounds(&out, "Draw in viewport").is_some());
    assert!(control_bounds(&out, "Finish").is_none());
    out.drop_without_applying_deltas();
    app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !app
        .current()
        .sketch
        .model_can_apply(&app.current().session, &app.current().resources)
    {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        assert!(
            std::time::Instant::now() < deadline,
            "native wall preview timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    let document = app.current().session.document().clone();
    let wall = multicad_core::model::walls(&document).next().unwrap();
    let path = multicad_core::model::read_wall(&document, wall.id)
        .unwrap()
        .path;
    assert_eq!(path.len(), 2);
    assert_ne!(
        path,
        vec![
            [
                multicad_core::model::length(0.),
                multicad_core::model::length(0.)
            ],
            [
                multicad_core::model::length(4000.),
                multicad_core::model::length(0.)
            ]
        ],
        "the clicked corners replaced the seeded path"
    );
    // Escape while drawing ends the chain (CAD-427): the placed segment is
    // kept, the form stays open and nothing is applied.
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    for at in points {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    let out = key(&mut app, egui::Key::Escape);
    assert!(
        app.current().sketch.model_active(),
        "the wall form stays open"
    );
    assert!(control_bounds(&out, "Draw in viewport").is_some());
    out.drop_without_applying_deltas();
    let Some(crate::modeling::ModelRequest::Wall(kept)) = app
        .current()
        .sketch
        .model_for_tests()
        .request_for_tests(&app.current().session)
    else {
        panic!("wall request")
    };
    // Applying the first wall refits the view, so compare corner counts:
    // both clicked corners of the new chain are kept.
    assert_eq!(kept.wall.path.len(), 2, "Escape kept the placed segment");
    assert_ne!(kept.wall.path[0], kept.wall.path[1]);
    assert_eq!(app.current().session.document(), &document);
    // Idle, Escape is no longer the path's; the form's own cancel then
    // discards the open form without touching the document.
    assert_eq!(
        app.current_mut()
            .sketch
            .model_outline_key(crate::modeling::OutlineKey::Cancel),
        None
    );
    app.current_mut().sketch.cancel();
    assert!(!app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &document);
}

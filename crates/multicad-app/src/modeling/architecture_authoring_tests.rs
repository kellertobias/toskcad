//! Production native preview/commit lifecycle; no OS-window interaction claim.
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    model::{self, LevelDefinition, length},
    project_file::ProjectResources,
};
use multicad_ui::{
    camera::Camera,
    egui,
    modeling::{ModelToolController, ModelingTool, TerminationViewport},
};
use std::time::{Duration, Instant};

fn form_frame(
    ctx: &egui::Context,
    controller: &mut ModelToolController,
    session: &mut Session,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900., 2400.),
            )),
            events,
            ..Default::default()
        },
        |ui| {
            controller
                .show(ui, session, &ProjectResources::default())
                .unwrap();
        },
    );
    output.textures_delta.clear();
    output
}
fn click_control(
    ctx: &egui::Context,
    controller: &mut ModelToolController,
    session: &mut Session,
    label: &str,
) {
    let output = form_frame(ctx, controller, session, vec![]);
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.label() == Some(label) || node.value() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("missing painted control: {label}"));
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );
    for pressed in [true, false] {
        form_frame(
            ctx,
            controller,
            session,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
}
fn plan_click(
    ctx: &egui::Context,
    controller: &mut ModelToolController,
    session: &Session,
    scene: Option<&viewport::Scene>,
    point: [f32; 3],
    opening: bool,
) {
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900., 600.));
        let camera = Camera {
            roll: 0.0,
            yaw: 0.,
            pitch: std::f32::consts::FRAC_PI_2,
            scale: 0.1,
            target: [3000., 0., 3000.],
            perspective: false,
        };
        let p = camera.project(point, rect);
        let view = TerminationViewport {
            scene,
            report: None,
            camera,
            rect,
            pointer: Some(egui::pos2(p[0], p[1])),
            clicked: true,
            painter: ui.painter(),
            section: None,
        };
        assert!(if opening {
            controller.opening_viewport(session, view, true)
        } else {
            controller.outline_viewport(session, view)
        });
    });
    output.textures_delta.clear();
}
fn preview(controller: &mut ModelToolController, session: &Session) -> Arc<viewport::Scene> {
    let resources = ProjectResources::default();
    let source = session.document().clone();
    controller
        .preview(session, &resources, Channel::Ui)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    while !controller.can_apply(session, &resources) && Instant::now() < deadline {
        controller.poll(session, &resources);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        controller.can_apply(session, &resources),
        "current native preview must permit Apply"
    );
    assert_eq!(session.document(), &source);
    controller.display_scene(session, &resources).unwrap()
}
fn canonical_scene(session: &Session) -> Arc<viewport::Scene> {
    let mut backend = Backend::new();
    backend
        .request(
            session.document(),
            viewport::SceneStamp {
                document: session.document().id(),
                revision: session.revision(),
                generation: 1,
            },
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(reply) = backend.poll() {
            return reply.result.unwrap();
        }
        assert!(
            Instant::now() < deadline,
            "native canonical scene timed out"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn native_stair_workflow_continues_after_creating_a_missing_base_and_uses_the_selected_rise() {
    use model::{StairForm, Turn};

    let actor = Actor::local(Channel::Ui);
    let resources = ProjectResources::default();
    for (legacy, turn, label, expected_rise) in [
        (false, Turn::Left, "Half turn left", 3150.),
        (true, Turn::Right, "Half turn right", 2750.),
    ] {
        let mut session = Session::new(Document::new("Stair workflow").unwrap()).unwrap();
        let mut controller = ModelToolController::default();
        controller.set_backend(Box::new(Backend::new()));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        multicad_ui::theme::configure(&ctx);

        controller
            .begin_wall(&session, &resources, Channel::Ui)
            .unwrap();
        for point in [[0., 0., 0.], [6000., 0., 0.]] {
            plan_click(&ctx, &mut controller, &session, None, point, false);
        }
        click_control(&ctx, &mut controller, &mut session, "Finish");
        preview(&mut controller, &session);
        let wall = controller.apply(&mut session, &resources).unwrap()[0].feature;
        let original_level = model::levels(session.document()).next().unwrap().id;
        let active = if legacy {
            let mut wall_def = model::read_wall(session.document(), wall).unwrap();
            wall_def.level = None;
            let unhosted = model::prepare_wall_edit(
                &session,
                session.revision(),
                actor.clone(),
                wall,
                &wall_def,
            )
            .unwrap();
            let mut old_source = unhosted.prepared.document().clone();
            old_source.remove(original_level).unwrap();
            session = Session::new(old_source).unwrap();
            None
        } else {
            let (_, upper) = model::prepare_level(
                &session,
                session.revision(),
                actor.clone(),
                "Upper",
                &LevelDefinition {
                    elevation: length(3150.),
                    height: length(2900.),
                    slab_thickness: length(200.),
                },
            )
            .unwrap();
            session.commit(upper).unwrap();
            Some(original_level)
        };

        controller.set_architecture_level(active);
        controller
            .begin_stairs(&session, &resources, Channel::Ui)
            .unwrap();
        if legacy {
            assert!(model::levels(session.document()).next().is_none());
            click_control(&ctx, &mut controller, &mut session, "Create Ground floor");
            let before = session.document().clone();
            preview(&mut controller, &session);
            assert_eq!(session.document(), &before);
            assert!(
                controller
                    .apply(&mut session, &resources)
                    .unwrap()
                    .is_empty()
            );
            assert!(
                controller.active(),
                "Ground floor Apply returns to the same Stair tool"
            );
            assert_eq!(
                model::read_wall(session.document(), wall).unwrap().level,
                None
            );
        } else {
            click_control(
                &ctx,
                &mut controller,
                &mut session,
                "Floor-to-floor height of the base level",
            );
            click_control(&ctx, &mut controller, &mut session, "Upper");
        }
        let base = model::levels(session.document())
            .find(|level| level.name == model::GROUND_FLOOR_NAME)
            .unwrap()
            .id;
        click_control(&ctx, &mut controller, &mut session, label);
        let before = session.document().clone();
        // Keep both handed footprints clear of the wall while testing level setup.
        let start_y = 1800.;
        for point in [[2000., start_y, 0.], [2000., start_y + 1000., 0.]] {
            plan_click(&ctx, &mut controller, &session, None, point, false);
        }
        let candidate = preview(&mut controller, &session);
        assert_eq!(session.document(), &before);
        let stair = controller.apply(&mut session, &resources).unwrap()[0].clone();
        assert!(
            candidate
                .instances()
                .iter()
                .any(|instance| instance.id == stair.body)
        );
        let source = model::read_stair(session.document(), stair.feature).unwrap();
        assert_eq!(source.level, base);
        let destination = source
            .to_level
            .expect("the applied stair has a destination");
        assert_eq!(before.get(destination).is_none(), legacy);
        let upper =
            model::resolve_level(session.document(), session.parameters(), destination).unwrap();
        assert_eq!(upper.elevation_mm, expected_rise);
        assert_eq!(source.start, [length(2000.), length(f64::from(start_y))]);
        assert!((source.direction_deg - 90.).abs() < 1e-9);
        assert_eq!(source.form, StairForm::HalfTurn { turn });
        let resolved =
            model::resolve_stair(session.document(), session.parameters(), &source).unwrap();
        assert_eq!(resolved.check.rise_mm, expected_rise);
        session.undo(session.revision(), actor.clone()).unwrap();
        assert_eq!(session.document(), &before);
    }
}
#[test]
fn graphical_upper_level_wall_and_openings_use_real_native_preview_cancel_apply_and_history() {
    let mut session =
        Session::new(Document::new("Graphical native Architecture").unwrap()).unwrap();
    let actor = Actor::local(Channel::Ui);
    let (level, prepared) = model::prepare_level(
        &session,
        session.revision(),
        actor.clone(),
        "Upper",
        &LevelDefinition {
            elevation: length(3000.),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let initial = session.document().clone();
    let resources = ProjectResources::default();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    multicad_ui::theme::configure(&ctx);
    let mut controller = ModelToolController::default();
    controller.set_backend(Box::new(Backend::new()));
    controller.set_architecture_level(Some(level));
    controller
        .begin_wall(&session, &resources, Channel::Ui)
        .unwrap();
    // Wall starts drawing at once (CAD-427): the first click sets the start.
    for point in [[0., 0., 3000.], [6000., 0., 3000.]] {
        plan_click(&ctx, &mut controller, &session, None, point, false);
    }
    click_control(&ctx, &mut controller, &mut session, "Finish");
    let candidate = preview(&mut controller, &session);
    assert!(candidate.architecture_plan().unwrap().is_ok());
    controller.cancel();
    assert_eq!(session.document(), &initial);
    controller
        .begin_wall(&session, &resources, Channel::Ui)
        .unwrap();
    // Wall starts drawing at once (CAD-427): the first click sets the start.
    for point in [[0., 0., 3000.], [6000., 0., 3000.]] {
        plan_click(&ctx, &mut controller, &session, None, point, false);
    }
    click_control(&ctx, &mut controller, &mut session, "Finish");
    preview(&mut controller, &session);
    let wall = controller.apply(&mut session, &resources).unwrap()[0].clone();
    let definition = model::read_wall(session.document(), wall.feature).unwrap();
    assert_eq!(definition.level, Some(level));
    assert_eq!(
        definition.path,
        vec![[length(0.), length(0.)], [length(6000.), length(0.)]]
    );
    for (tool, x) in [(ModelingTool::Door, 1500.), (ModelingTool::Window, 4000.)] {
        let native = canonical_scene(&session);
        let before = session.document().clone();
        controller
            .begin_opening(&session, &resources, tool, Some(wall.feature), Channel::Ui)
            .unwrap();
        plan_click(
            &ctx,
            &mut controller,
            &session,
            Some(&native),
            [x, 0., 3000.],
            true,
        );
        let checked = preview(&mut controller, &session);
        assert_eq!(
            checked
                .architecture_plan()
                .unwrap()
                .as_ref()
                .unwrap()
                .sources,
            std::collections::BTreeSet::from([wall.body])
        );
        assert_eq!(session.document(), &before);
        controller.apply(&mut session, &resources).unwrap();
        let after = session.document().clone();
        session.undo(session.revision(), actor.clone()).unwrap();
        assert_eq!(session.document(), &before);
        session.redo(session.revision(), actor.clone()).unwrap();
        assert_eq!(session.document(), &after);
    }
    let definition = model::read_wall(session.document(), wall.feature).unwrap();
    assert_eq!(definition.openings.len(), 2);
    assert_eq!(definition.openings[0].offset, length(1050.));
    assert_eq!(definition.openings[1].offset, length(3400.));
    let identities: Vec<_> = definition
        .openings
        .iter()
        .map(|opening| opening.id)
        .collect();
    for (tool, new_label, saved_label, x, offset) in [
        (
            ModelingTool::Door,
            "New door",
            "Door · segment 1 · 1050 mm",
            2000.,
            1550.,
        ),
        (
            ModelingTool::Window,
            "New window",
            "Window · segment 1 · 3400 mm",
            4500.,
            3900.,
        ),
    ] {
        let before = session.document().clone();
        for cancel in [true, false] {
            let scene = canonical_scene(&session);
            controller
                .begin_opening(&session, &resources, tool, Some(wall.feature), Channel::Ui)
                .unwrap();
            click_control(&ctx, &mut controller, &mut session, new_label);
            click_control(&ctx, &mut controller, &mut session, saved_label);
            assert!(!controller.opening_picking());
            click_control(
                &ctx,
                &mut controller,
                &mut session,
                "Pick location in viewport",
            );
            assert!(controller.opening_picking());
            plan_click(
                &ctx,
                &mut controller,
                &session,
                Some(&scene),
                [x, 0., 3000.],
                true,
            );
            preview(&mut controller, &session);
            assert_eq!(session.document(), &before);
            if cancel {
                controller.cancel();
                assert_eq!(session.document(), &before);
            } else {
                controller.apply(&mut session, &resources).unwrap();
            }
        }
        let updated = model::read_wall(session.document(), wall.feature).unwrap();
        assert_eq!(
            updated
                .openings
                .iter()
                .map(|opening| opening.id)
                .collect::<Vec<_>>(),
            identities
        );
        let index = if tool == ModelingTool::Door { 0 } else { 1 };
        assert_eq!(updated.openings[index].offset, length(offset));
        let after = session.document().clone();
        session.undo(session.revision(), actor.clone()).unwrap();
        assert_eq!(session.document(), &before);
        session.redo(session.revision(), actor.clone()).unwrap();
        assert_eq!(session.document(), &after);
    }
    let definition = model::read_wall(session.document(), wall.feature).unwrap();
    let native = canonical_scene(&session);
    assert_eq!(native.reference_instances()[0].id, wall.body);
    assert!(
        native
            .architecture_plan()
            .unwrap()
            .as_ref()
            .unwrap()
            .vectors
            .iter()
            .any(|v| matches!(
                v.curve,
                multicad_core::drawings::VectorCurve::Ellipse { .. }
            ))
    );
    let before_move = session.document().clone();
    let opening_ids: Vec<_> = definition
        .openings
        .iter()
        .map(|opening| opening.id)
        .collect();
    controller
        .begin_existing(&session, &resources, wall.feature, Channel::Ui)
        .unwrap();
    click_control(&ctx, &mut controller, &mut session, "Draw in viewport");
    for point in [[0., 500., 3000.], [6000., 500., 3000.]] {
        plan_click(&ctx, &mut controller, &session, None, point, false);
    }
    click_control(&ctx, &mut controller, &mut session, "Finish");
    preview(&mut controller, &session);
    let edited = controller.apply(&mut session, &resources).unwrap();
    assert_eq!(edited[0].feature, wall.feature);
    assert_eq!(edited[0].body, wall.body);
    let after_move = session.document().clone();
    let moved = model::read_wall(session.document(), wall.feature).unwrap();
    assert_eq!(
        moved.path,
        vec![[length(0.), length(500.)], [length(6000.), length(500.)]]
    );
    assert_eq!(
        moved
            .openings
            .iter()
            .map(|opening| opening.id)
            .collect::<Vec<_>>(),
        opening_ids
    );
    session.undo(session.revision(), actor.clone()).unwrap();
    assert_eq!(session.document(), &before_move);
    session.redo(session.revision(), actor).unwrap();
    assert_eq!(session.document(), &after_move);
    let project = multicad_core::project_file::ProjectFile::new(after_move.clone()).unwrap();
    let mut bytes = Vec::new();
    multicad_core::project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = multicad_core::project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(reopened.document, after_move);
    let mut reopened = Session::new(reopened.document).unwrap();
    let native = canonical_scene(&reopened);
    let bounds = native.instance_bounds(wall.body).unwrap();
    assert_eq!(bounds[0][2], 3000.);
    assert!(bounds[0][1] > 0. && bounds[1][1] < 1000.);
    assert_eq!(
        native
            .architecture_plan()
            .unwrap()
            .as_ref()
            .unwrap()
            .source_hash,
        reopened.source_hash().unwrap()
    );
    // A canonical drawing book consumes the same wall; changing its host level
    // regenerates elevation vectors and revokes the older drawing receipt.
    use multicad_core::drawings::{self, DrawingView, Scale, ViewEvaluation, ViewKind, ViewSource};
    let view = DrawingView {
        id: multicad_core::document::EntityId::new(),
        name: "Wall elevation".into(),
        source: ViewSource::Model {
            entities: vec![wall.body],
        },
        frame: multicad_core::references::ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        },
        kind: ViewKind::Projection,
        position_mm: [20.; 2],
        scale: Scale {
            numerator: 1,
            denominator: 50,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    };
    let view_id = view.id;
    let mut page = drawings::Page::new("1");
    let page_id = page.id;
    page.views.push(view);
    let (book, prepared) = drawings::prepare_create(
        &reopened,
        reopened.revision(),
        Actor::local(Channel::Ui),
        "Linked architecture",
        Some(page),
    )
    .unwrap();
    reopened.commit(prepared).unwrap();
    let before_level_edit = reopened.document().clone();
    let evaluate = |session: &Session| {
        multicad_model::Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap()
            .drawings(
                session.document(),
                session.revision(),
                &multicad_model::DrawingProviders::default(),
            )
            .unwrap()
    };
    let min_elevation = |drawing: &drawings::DrawingEvaluation| {
        let ViewEvaluation::Ready { vectors, .. } = &drawing.views[&view_id] else {
            panic!("linked elevation must resolve")
        };
        assert!(vectors.iter().all(|vector| vector.source == wall.body));
        vectors
            .iter()
            .flat_map(|vector| &vector.preview_mm)
            .map(|point| point[1])
            .fold(f64::INFINITY, f64::min)
    };
    let initial_drawing = evaluate(&reopened);
    assert!((min_elevation(&initial_drawing) - 3000.).abs() < 1e-6);
    assert!(
        initial_drawing
            .checked_page(reopened.document(), reopened.revision(), book, page_id)
            .is_ok()
    );
    let mut value = model::read_level(reopened.document(), level).unwrap();
    value.elevation = length(3500.);
    let prepared = model::prepare_level_edit(
        &reopened,
        reopened.revision(),
        Actor::local(Channel::Ui),
        level,
        &value,
    )
    .unwrap();
    reopened.commit(prepared).unwrap();
    assert!(
        initial_drawing
            .checked_page(reopened.document(), reopened.revision(), book, page_id)
            .is_err()
    );
    let updated = evaluate(&reopened);
    assert!((min_elevation(&updated) - 3500.).abs() < 1e-6);
    assert!(
        updated
            .checked_page(reopened.document(), reopened.revision(), book, page_id)
            .is_ok()
    );
    let native = canonical_scene(&reopened);
    assert_eq!(native.instance_bounds(wall.body).unwrap()[0][2], 3500.);
    assert_eq!(
        model::read_wall(reopened.document(), wall.feature)
            .unwrap()
            .level,
        Some(level)
    );
    reopened
        .undo(reopened.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(reopened.document(), &before_level_edit);
    assert!((min_elevation(&evaluate(&reopened)) - 3000.).abs() < 1e-6);
}

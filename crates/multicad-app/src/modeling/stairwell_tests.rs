use super::{
    architecture_authoring_tests::{plan_click, preview},
    curved_wall_tests::{publish, refresh_scene},
    *,
};
use multicad_core::{
    commands::{Actor, Channel, Session},
    hierarchy::{self, Action},
    model::{self, BodyOutput, StairDefinition, StairForm, length},
};
use multicad_ui::{architecture_view::Levels, egui, modeling::ModelToolController};

#[path = "../../../multicad-model/tests/support/stairwell.rs"]
mod fixture;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn from_above(scene: &viewport::Scene, xy: [f64; 2], elevation: f64) -> Option<EntityId> {
    let ray = viewport::Ray::new([xy[0], xy[1], elevation + 400.], [0., 0., -1.]).unwrap();
    scene.pick_face(ray).map(|hit| hit.instance)
}

fn volume(session: &Session, body: EntityId) -> f64 {
    Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap()
        .solid(body)
        .unwrap()
        .volume_mm3()
        .unwrap()
}

fn uncut_slab_volume() -> f64 {
    fixture::SLAB_SIZE.into_iter().product::<f64>() * fixture::SLAB_DEPTH
}

#[test]
fn production_stair_preview_opens_the_nearest_upper_plan_and_leaves_an_exit() {
    let (mut session, [base, upper, higher]) = fixture::levels();
    let slab = fixture::add_slab(&mut session, upper, "Mezzanine slab", 0.);
    let higher_slab = fixture::add_slab(&mut session, higher, "Higher slab", 0.);
    let other_slab = fixture::add_slab(&mut session, upper, "Detached nearby slab", 12_000.);
    let before = publish(&session);
    assert_eq!(
        from_above(&before, fixture::OPENING_POINT, fixture::ELEVATIONS[1]),
        Some(slab)
    );

    let resources = ProjectResources::default();
    let mut controller = ModelToolController::default();
    controller.set_backend(Box::new(Backend::new()));
    controller.set_architecture_level(Some(base));
    controller
        .begin_stairs(&session, &resources, Channel::Ui)
        .unwrap();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    multicad_ui::theme::configure(&ctx);
    for [x, y] in [fixture::START, fixture::DIRECTION_POINT] {
        plan_click(
            &ctx,
            &mut controller,
            &session,
            Some(&before),
            [x as f32, y as f32, 0.],
            false,
        );
    }
    let candidate = preview(&mut controller, &session);
    let levels = Levels::new(session.document(), session.revision());
    let candidate_plan = levels.plan_scene(&candidate, Some(upper), false).unwrap();
    assert_ne!(
        from_above(
            &candidate_plan,
            fixture::OPENING_POINT,
            fixture::ELEVATIONS[1]
        ),
        Some(slab)
    );
    assert_eq!(
        from_above(&candidate, [12_500., 200.], fixture::ELEVATIONS[1]),
        Some(other_slab)
    );
    assert_eq!(
        from_above(&candidate, fixture::OPENING_POINT, fixture::ELEVATIONS[2]),
        Some(higher_slab)
    );
    let output = controller
        .apply(&mut session, &resources)
        .unwrap()
        .remove(0);
    let source = model::read_stair(session.document(), output.feature).unwrap();
    assert!(source.automatic_stairwell);
    assert_eq!((source.level, source.to_level), (base, Some(upper)));
    let stair = model::resolve_stair(session.document(), session.parameters(), &source).unwrap();
    assert_eq!(stair.check.rise_mm, fixture::ELEVATIONS[1]);

    let [flight] = stair.pieces.as_slice() else {
        panic!("expected a straight stair flight");
    };
    let corners = flight.plan_corners();
    let expected_opening_mm2 = (corners[1][0] - corners[0][0]) * flight.width_mm;
    let expected_material = uncut_slab_volume() - expected_opening_mm2 * fixture::SLAB_DEPTH;
    assert!((volume(&session, slab) - expected_material).abs() < 1e-3);
    assert!((volume(&session, higher_slab) - uncut_slab_volume()).abs() < 1e-3);
    assert!((volume(&session, other_slab) - uncut_slab_volume()).abs() < 1e-3);

    let after = publish(&session);
    let plan = Levels::new(session.document(), session.revision())
        .plan_scene(&after, Some(upper), false)
        .unwrap();
    let [x, y] = *stair.walking_line.last().unwrap();
    let inside_exit = [x - 30., y];
    let landing = [x + 30., y];
    for scene in [&candidate_plan, &plan, &after] {
        assert_ne!(
            from_above(scene, inside_exit, fixture::ELEVATIONS[1]),
            Some(slab)
        );
        assert_eq!(
            from_above(scene, landing, fixture::ELEVATIONS[1]),
            Some(slab)
        );
    }
    assert_eq!(
        from_above(&after, inside_exit, fixture::ELEVATIONS[1]),
        Some(output.body)
    );
}

#[test]
fn late_slab_and_stair_edits_follow_the_live_destination_and_delete_closes_the_opening() {
    let (mut session, [base, upper, higher]) = fixture::levels();
    let higher_slab = fixture::add_slab(&mut session, higher, "Higher slab", 0.);
    let distant = fixture::add_slab(&mut session, upper, "Detached slab", 12_000.);
    let mut stair = StairDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level: base,
        to_level: None,
        to_pedestal: None,
        slab_thickness: None,
        automatic_stairwell: true,
        form: StairForm::Straight,
        start: fixture::START.map(length),
        direction_deg: 0.,
        width: length(1000.),
        risers: 18,
        going: length(250.),
    };
    let prepared = model::prepare_stair(
        &session,
        session.revision(),
        actor(),
        "Moved staircase",
        &stair,
        None,
    )
    .unwrap();
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    stair = model::read_stair(session.document(), feature).unwrap();
    assert_eq!(stair.to_level, Some(upper));
    let mut feed = viewport::SceneFeed::default();
    feed.set_backend(Backend::factory(GeometryBackend::Rust).unwrap()());
    let initial = refresh_scene(&mut feed, &session);
    assert_eq!(
        from_above(&initial, fixture::OPENING_POINT, fixture::ELEVATIONS[2]),
        Some(higher_slab)
    );

    let slab = fixture::add_slab(&mut session, upper, "Slab added after the stair", 0.);
    let mut scene = refresh_scene(&mut feed, &session);
    let [x, _] = fixture::OPENING_POINT;
    let new_point = [x, 4300.];
    assert_ne!(
        from_above(&scene, fixture::OPENING_POINT, fixture::ELEVATIONS[1]),
        Some(slab)
    );
    assert_eq!(
        from_above(&scene, new_point, fixture::ELEVATIONS[1]),
        Some(slab)
    );

    stair.start[1] = length(new_point[1]);
    let moved =
        model::prepare_stair_edit(&session, session.revision(), actor(), feature, &stair).unwrap();
    session.commit(moved.prepared).unwrap();
    scene = refresh_scene(&mut feed, &session);
    assert_eq!(
        from_above(&scene, fixture::OPENING_POINT, fixture::ELEVATIONS[1]),
        Some(slab)
    );
    assert_ne!(
        from_above(&scene, new_point, fixture::ELEVATIONS[1]),
        Some(slab)
    );

    stair.to_level = Some(higher);
    stair.risers = 28;
    let raised =
        model::prepare_stair_edit(&session, session.revision(), actor(), feature, &stair).unwrap();
    session.commit(raised.prepared).unwrap();
    scene = refresh_scene(&mut feed, &session);
    assert_eq!(
        from_above(&scene, new_point, fixture::ELEVATIONS[1]),
        Some(slab)
    );
    assert_ne!(
        from_above(&scene, new_point, fixture::ELEVATIONS[2]),
        Some(higher_slab)
    );

    let delete = hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        Action::Delete {
            id: stair.output.body,
        },
    )
    .unwrap();
    session.commit(delete.prepared).unwrap();
    scene = refresh_scene(&mut feed, &session);
    assert_eq!(
        from_above(&scene, new_point, fixture::ELEVATIONS[2]),
        Some(higher_slab)
    );
    for part in [slab, higher_slab, distant] {
        assert!((volume(&session, part) - uncut_slab_volume()).abs() < 1e-3);
    }
}

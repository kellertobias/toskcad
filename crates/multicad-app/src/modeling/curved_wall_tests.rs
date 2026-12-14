use super::*;
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    constraint_sketch::{CurveKind, source::Source},
    drawings::VectorCurve,
    model::{self, Justification, WallDefinition, WallRequest, WallTypeDefinition, length},
    project_file,
};
use std::time::{Duration, Instant};

#[path = "../../../multicad-model/tests/support/curved_wall.rs"]
pub(super) mod fixture;
use fixture::authored_sketch;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn base() -> (Session, EntityId) {
    let mut session = Session::new(Document::new("Curved Architecture walls").unwrap()).unwrap();
    let (wall_type, prepared) = model::prepare_wall_type(
        &session,
        0,
        actor(),
        "200 mm walls",
        &WallTypeDefinition {
            thickness: length(200.),
            height: length(2400.),
            justification: Justification::Center,
            material: None,
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    (session, wall_type)
}

fn route_wall(
    session: &mut Session,
    wall_type: EntityId,
    route: model::WallRoute,
    justification: Justification,
) -> WallRequest {
    let request = WallRequest::new(
        "Wall on route",
        WallDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            wall_type,
            layer_placement: None,
            path: vec![],
            route: Some(route),
            closed: false,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            level: None,
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: Some(justification),
            openings: vec![],
            cutouts: vec![],
        },
    );
    let prepared = model::prepare_wall_change(
        session,
        session.revision(),
        actor(),
        &[],
        &model::WallChange::Create(&request),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    request
}

pub(super) fn publish(session: &Session) -> Arc<viewport::Scene> {
    let mut feed = viewport::SceneFeed::default();
    feed.set_backend(Backend::factory(GeometryBackend::Rust).unwrap()());
    refresh_scene(&mut feed, session)
}

pub(super) fn refresh_scene(
    feed: &mut viewport::SceneFeed,
    session: &Session,
) -> Arc<viewport::Scene> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        feed.tick(session.document(), session.revision());
        if feed.is_current(session.document().id(), session.revision()) {
            return feed.visible().unwrap().clone();
        }
        assert!(feed.error().is_none(), "native scene: {:?}", feed.error());
        assert!(Instant::now() < deadline, "native scene timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} vs {expected}"
    );
}

#[test]
fn round_sketch_wall_has_exact_cylindrical_boundaries_and_plan_radii_for_every_alignment() {
    let (mut original, wall_type) = base();
    let (sketch, _, _, circle) = authored_sketch(&mut original);
    for (alignment, inner, outer) in [
        (Justification::Left, 800., 1000.),
        (Justification::Center, 900., 1100.),
        (Justification::Right, 1000., 1200.),
    ] {
        let mut session = Session::new(original.document().clone()).unwrap();
        let request = route_wall(
            &mut session,
            wall_type,
            model::WallRoute::Sketch {
                sketch,
                curves: vec![circle],
            },
            alignment,
        );
        let model = Compiler::default()
            .compile(session.document(), session.revision())
            .unwrap();
        let solid = model.solid(request.feature).unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        let volume = std::f64::consts::PI * (outer * outer - inner * inner) * 2400.;
        close(solid.volume_mm3().unwrap(), volume, volume * 1e-9);
        let bounds = solid.bounds().unwrap();
        for (limit, expected) in bounds.min.into_iter().chain(bounds.max).zip([
            6300. - outer,
            4800. - outer,
            0.,
            6300. + outer,
            4800. + outer,
            2400.,
        ]) {
            close(limit, expected, 1e-5);
        }
        let scene = publish(&session);
        let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
        assert!(plan.sources.contains(&request.body));
        for radius in [inner, outer] {
            assert!(plan.vectors.iter().any(|vector| vector.source == request.body
                && matches!(vector.curve, VectorCurve::Ellipse { center, major_mm, minor_mm, .. }
                    if (center[0] - 6300.).abs() < 1e-5 && (center[1] - 4800.).abs() < 1e-5
                    && (major_mm - radius).abs() < 1e-5 && (minor_mm - radius).abs() < 1e-5)),
                "the published plan is missing the exact {radius} mm cylindrical boundary");
        }
        if alignment == Justification::Center {
            let EntityData::Sketch { definition, .. } =
                &session.document().get(sketch).unwrap().data
            else {
                panic!("expected the linked source sketch");
            };
            let mut source = Source::from_definition(definition).unwrap();
            let center = source
                .sketch
                .curves
                .iter()
                .find_map(|curve| match curve.kind {
                    CurveKind::Circle { center, .. } if curve.id == circle => Some(center),
                    _ => None,
                })
                .unwrap();
            source
                .sketch
                .points
                .iter_mut()
                .find(|point| point.id == center)
                .unwrap()
                .position_mm[0] += 350.;
            let edits = source.replace(session.document(), sketch).unwrap();
            session
                .apply(Request {
                    expected_revision: session.revision(),
                    actor: actor(),
                    label: "Move the source circle".into(),
                    edits,
                })
                .unwrap();
            let moved = Compiler::default()
                .compile(session.document(), session.revision())
                .unwrap();
            let new_bounds = moved.solid(request.feature).unwrap().bounds().unwrap();
            close(new_bounds.min[0], bounds.min[0] + 350., 1e-5);
            close(new_bounds.max[0], bounds.max[0] + 350., 1e-5);
            assert_eq!(
                model::read_wall(session.document(), request.feature)
                    .unwrap()
                    .route,
                Some(model::WallRoute::Sketch {
                    sketch,
                    curves: vec![circle]
                })
            );
        }
    }
}

#[test]
fn selected_mixed_route_and_direct_geometry_build_the_same_wall_and_reopen() {
    let (mut original, wall_type) = base();
    let (sketch, ids, direct, _) = authored_sketch(&mut original);
    let [line, arc, spline] = ids;
    let solutions = [
        model::WallRoute::Sketch {
            sketch,
            curves: vec![line, arc, spline],
        },
        model::WallRoute::Drawn { curves: direct },
    ]
    .map(|route| {
        let mut session = Session::new(original.document().clone()).unwrap();
        let request = route_wall(
            &mut session,
            wall_type,
            route.clone(),
            Justification::Center,
        );
        let project = project_file::ProjectFile::new(session.document().clone()).unwrap();
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        assert_eq!(
            model::read_wall(&reopened, request.feature).unwrap().route,
            Some(route)
        );
        let reopened = Session::new(reopened).unwrap();
        let model = Compiler::default()
            .compile(reopened.document(), reopened.revision())
            .unwrap();
        let solid = model.solid(request.feature).unwrap();
        assert_eq!(solid.solid_count().unwrap(), 1);
        let bounds = solid.bounds().unwrap();
        assert!(bounds.min[0] < 501. && bounds.max[0] > 4899. && bounds.max[0] < 5000.);
        assert!(bounds.max[1] > 3199. && bounds.max[1] < 3201.);
        close(bounds.min[2], 0., 1e-5);
        close(bounds.max[2], 2400., 1e-5);
        let scene = publish(&reopened);
        let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
        assert!(
            plan.vectors
                .iter()
                .any(|vector| vector.source == request.body
                    && matches!(vector.curve, VectorCurve::Ellipse { center, .. }
                if (center[0] - 2500.).abs() < 1e-5 && (center[1] - 1500.).abs() < 1e-5))
        );
        (solid.volume_mm3().unwrap(), bounds)
    });
    close(solutions[0].0, solutions[1].0, solutions[0].0 * 1e-8);
    for (a, b) in solutions[0]
        .1
        .min
        .into_iter()
        .chain(solutions[0].1.max)
        .zip(solutions[1].1.min.into_iter().chain(solutions[1].1.max))
    {
        close(a, b, 1e-5);
    }
}

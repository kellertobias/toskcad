use super::curved_wall_tests::fixture as route;
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    model::{self, ModeledFenceRequest, ModeledFenceSection, WallRoute},
    project_file,
    sketch::Geometry,
};
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

#[path = "../../../multicad-model/tests/support/modeled_fence.rs"]
mod section;

fn publish(session: &Session) -> Arc<viewport::Scene> {
    let mut feed = viewport::SceneFeed::default();
    feed.set_backend(Backend::factory(GeometryBackend::Rust).unwrap()());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        feed.tick(session.document(), session.revision());
        if feed.is_current(session.document().id(), session.revision()) {
            return feed.visible().unwrap().clone();
        }
        assert!(
            feed.error().is_none(),
            "native fence scene: {:?}",
            feed.error()
        );
        assert!(Instant::now() < deadline, "native fence scene timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn reopen(session: &Session) -> Session {
    let mut bytes = vec![];
    let project = project_file::ProjectFile::new(session.document().clone()).unwrap();
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let document = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&document, session.document());
    Session::new(document).unwrap()
}

fn add_fence(
    session: &mut Session,
    component: EntityId,
    route: WallRoute,
    curves: Vec<Geometry>,
) -> ModeledFenceRequest {
    let native = Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap();
    let bounds = native.solid(component).unwrap().bounds().unwrap();
    assert_eq!(bounds.min, [0., -80., 0.]);
    assert_eq!(bounds.max, [section::LENGTH, 80., 680.]);
    let section = ModeledFenceSection {
        bounds_min_mm: bounds.min,
        bounds_max_mm: bounds.max,
        base_z_mm: 0.,
    };
    let request = ModeledFenceRequest::new(
        "Fence from the checked source model",
        component,
        route,
        section,
        curves,
    );
    let prepared = model::prepare_modeled_fence(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    request
}

fn check_native_run(session: &Session, request: &ModeledFenceRequest, section_count: usize) {
    let document = session.document();
    assert_eq!(
        model::modeled_fence_for_assembly(document, request.assembly),
        Some(request.id)
    );
    let source = model::read_modeled_fence(document, request.id).unwrap();
    assert_eq!(source.component, request.component);
    assert_eq!(source.route, request.route);
    let EntityData::Assembly { instances } = &document.get(request.assembly).unwrap().data else {
        panic!("the run should retain native member instances");
    };
    assert_eq!(instances.len(), section_count);
    for &instance in instances {
        assert!(
            matches!(document.get(instance).unwrap().data, EntityData::Instance { component, .. } if component == request.component)
        );
    }
    let model = Compiler::default()
        .compile(document, session.revision())
        .unwrap();
    let member = model.solid(request.component).unwrap();
    let run = model.solid(request.assembly).unwrap();
    assert_eq!(
        run.solid_count().unwrap(),
        member.solid_count().unwrap() * u32::try_from(section_count).unwrap()
    );
    let expected_volume = member.volume_mm3().unwrap() * section_count as f64;
    let actual_volume = run.volume_mm3().unwrap();
    assert!((actual_volume - expected_volume).abs() <= expected_volume * 1e-8);
    let scene = publish(session);
    let displayed = scene
        .instances()
        .iter()
        .find(|instance| instance.id == request.assembly)
        .unwrap();
    let geometry = scene.producer_geometry(displayed.geometry).unwrap();
    let colors = geometry
        .triangle_faces()
        .iter()
        .filter_map(|&face| geometry.face_color(face))
        .collect::<BTreeSet<_>>();
    assert!(colors.contains(&[40, 90, 160, 255]));
    assert!(colors.contains(&[170, 95, 40, 255]));
    let bounds = scene.native_instance_bounds(request.assembly).unwrap();
    assert!((bounds[1][2] - 680.).abs() < 1e-5);
}

#[test]
fn modeled_fence_scene_preserves_its_source_assembly_and_closed_route_after_reopen() {
    let mut session = Session::new(Document::new("Closed modeled fence").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    let (sketch, _, _, circle) = route::authored_sketch(&mut session);
    let request = add_fence(
        &mut session,
        component,
        WallRoute::Sketch {
            sketch,
            curves: vec![circle],
        },
        vec![Geometry::Circle {
            id: circle,
            center: route::CIRCLE_CENTER,
            radius_mm: route::CIRCLE_RADIUS,
        }],
    );
    check_native_run(&session, &request, 6);
    check_native_run(&reopen(&session), &request, 6);
}

#[test]
fn modeled_fence_preview_reports_a_short_bay_and_a_corner_without_stretching_sections() {
    let mut session = Session::new(Document::new("Fixed fence section fit").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    let curves = vec![
        Geometry::Line {
            id: EntityId::new(),
            a: [700., 500.],
            b: [2700., 500.],
        },
        Geometry::Line {
            id: EntityId::new(),
            a: [2700., 500.],
            b: [2700., 2000.],
        },
    ];
    let resolved = model::resolve_wall_route(&curves).unwrap();
    let layout = model::layout_modeled_fence_route(
        &resolved,
        ModeledFenceSection {
            bounds_min_mm: [0., -80., 0.],
            bounds_max_mm: [section::LENGTH, 80., 680.],
            base_z_mm: 0.,
        },
    )
    .unwrap();
    assert_eq!(layout.placements.len(), 3);
    assert!(
        layout.fit_issues.len() >= 2,
        "expected short tail and corner fit issues: {:?}",
        layout.fit_issues
    );
    let request = add_fence(
        &mut session,
        component,
        WallRoute::Drawn {
            curves: curves.clone(),
        },
        curves,
    );
    check_native_run(&session, &request, 3);
}

#[test]
fn modeled_fence_preserves_the_existing_ordinary_assembly_occurrence() {
    use multicad_core::{commands::Request, document::Mutation};

    let mut session =
        Session::new(Document::new("Fence from an existing assembly").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    assert!(
        !publish(&session)
            .instances()
            .iter()
            .any(|instance| instance.id == component)
    );

    let reusable_definition = session
        .document()
        .entities()
        .find(|entity| {
            model::read_assembly(session.document(), entity.id)
                .is_ok_and(|source| source.assembly == component)
        })
        .unwrap()
        .id;
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Use the section as an ordinary Assembly".into(),
            edits: vec![Mutation::Remove(reusable_definition)],
        })
        .unwrap();
    let before = publish(&session);
    assert!(
        before
            .instances()
            .iter()
            .any(|instance| instance.id == component)
    );
    let native_bounds = before.native_instance_bounds(component);
    assert!(native_bounds.is_some());

    let request = add_fence(
        &mut session,
        component,
        WallRoute::Drawn {
            curves: vec![Geometry::Line {
                id: EntityId::new(),
                a: [3000., 500.],
                b: [5000., 500.],
            }],
        },
        vec![],
    );
    let after = publish(&session);
    assert!(
        after
            .instances()
            .iter()
            .any(|instance| instance.id == request.assembly)
    );
    assert!(
        after
            .instances()
            .iter()
            .any(|instance| instance.id == component)
    );
    assert_eq!(after.native_instance_bounds(component), native_bounds);
}

#[test]
fn modeled_fence_reopens_a_changed_sketch_and_refreshes_the_same_assembly() {
    use multicad_core::{
        commands::Request,
        constraint_sketch::{CurveKind, source::Source},
    };

    let mut session = Session::new(Document::new("Changed fence route").unwrap()).unwrap();
    let component = section::modeled_section(&mut session);
    let (sketch, _, _, circle) = route::authored_sketch(&mut session);
    let circle_geometry = |radius_mm| Geometry::Circle {
        id: circle,
        center: route::CIRCLE_CENTER,
        radius_mm,
    };
    let mut request = add_fence(
        &mut session,
        component,
        WallRoute::Sketch {
            sketch,
            curves: vec![circle],
        },
        vec![circle_geometry(route::CIRCLE_RADIUS)],
    );
    let before = publish(&session);
    assert_eq!(
        before.modeled_fence_evaluation(request.id).unwrap().stale,
        None
    );
    let original_bounds = before.native_instance_bounds(request.assembly).unwrap();

    let mut source =
        Source::read_for_evaluation(session.document(), sketch, session.revision(), None)
            .unwrap()
            .0;
    let curve = source
        .sketch
        .curves
        .iter_mut()
        .find(|c| c.id == circle)
        .unwrap();
    let CurveKind::Circle { radius_mm, .. } = &mut curve.kind else {
        panic!("Expected the selected circle");
    };
    let new_radius = 1500.;
    *radius_mm = new_radius;
    let edits = source.replace(session.document(), sketch).unwrap();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Resize the selected fence route".into(),
            edits,
        })
        .unwrap();

    let mut reopened = reopen(&session);
    let stale = publish(&reopened);
    assert_eq!(
        stale.native_instance_bounds(request.assembly),
        Some(original_bounds)
    );
    assert!(
        stale
            .modeled_fence_evaluation(request.id)
            .unwrap()
            .stale
            .as_deref()
            .is_some_and(|message| message.contains("route changed"))
    );

    request.route_curves = vec![circle_geometry(new_radius)];
    let refreshed = model::prepare_modeled_fence(
        &reopened,
        reopened.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap();
    reopened.commit(refreshed.prepared).unwrap();
    check_native_run(&reopened, &request, 9);
    let current = publish(&reopened);
    assert!(
        current
            .modeled_fence_evaluation(request.id)
            .unwrap()
            .stale
            .is_none()
    );
    assert_ne!(
        current.native_instance_bounds(request.assembly),
        Some(original_bounds)
    );
}

//! CAD-429: a wall's doors and windows are drawn in the 3D scene inside
//! their openings, not only as an empty cutout, from the same canonical
//! definition as the 2D plan; editing them updates both views.
use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    drawings::VectorCurve,
    model::{
        BodyOutput, Hinge, Justification, NewType, NewTypeKind, Opening, OpeningKind,
        OpeningTypeDefinition, Swing, WallChange, WallDefinition, WallOpeningChange, WallRequest,
        WallTypeDefinition, length, prepare_wall_change, prepare_wall_opening,
    },
};
use std::time::{Duration, Instant};

struct Room {
    session: Session,
    wall: EntityId,
    body: EntityId,
    door: Opening,
    window: EntityId,
}
/// A 4 m wall along +X, 200 mm thick and centered on y = 0, with a 900 ×
/// 2100 door at x = 500 (hinged at its start jamb, opening to the +Y face)
/// and a 1200 × 1200 window at x = 2200 on a 900 mm sill.
fn room() -> Room {
    let mut session = Session::new(Document::new("Door in 3D").unwrap()).unwrap();
    let wall_type = NewType::new(
        "Wall 200",
        NewTypeKind::Wall(WallTypeDefinition {
            thickness: length(200.),
            height: length(2500.),
            justification: Justification::Center,
            material: None,
        }),
    );
    let door_type = NewType::new(
        "Door",
        NewTypeKind::Opening(OpeningTypeDefinition {
            kind: OpeningKind::Door {
                hinge: Hinge::Start,
                swing: Swing::Left,
            },
            width: length(900.),
            height: length(2100.),
            sill: length(0.),
        }),
    );
    let window_type = NewType::new(
        "Window",
        NewTypeKind::Opening(OpeningTypeDefinition {
            kind: OpeningKind::Window,
            width: length(1200.),
            height: length(1200.),
            sill: length(900.),
        }),
    );
    let opening = |ty: EntityId, offset: f64| Opening {
        door_orientation: None,
        id: EntityId::new(),
        opening_type: ty,
        segment: 0,
        offset: length(offset),
        width: None,
        height: None,
        sill: None,
    };
    let door = opening(door_type.id, 500.);
    let window = opening(window_type.id, 2200.);
    let request = WallRequest::new(
        "Wall with door",
        WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type: wall_type.id,
            layer_placement: None,
            path: vec![[length(0.), length(0.)], [length(4000.), length(0.)]],
            closed: false,
            level: None,
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            cutouts: vec![],
            openings: vec![door.clone(), window.clone()],
        },
    );
    let prepared = prepare_wall_change(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &[wall_type, door_type, window_type],
        &WallChange::Create(&request),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    Room {
        session,
        wall: request.feature,
        body: request.body,
        door,
        window: window.id,
    }
}
fn publish(session: &Session) -> Arc<viewport::Scene> {
    let mut backend = Backend::new();
    backend
        .request(
            session.document(),
            SceneStamp {
                document: session.document().id(),
                revision: session.revision(),
                generation: 1,
            },
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(reply) = backend.poll() {
            return reply.result.unwrap();
        }
        assert!(Instant::now() < deadline, "Native backend did not publish");
        std::thread::sleep(Duration::from_millis(2));
    }
}
/// The centroid of every drawn triangle, with the identity that draws it:
/// scene instances and display elements alike.
fn drawn(scene: &viewport::Scene) -> Vec<(EntityId, [f64; 3])> {
    let mut out = vec![];
    let mut add = |id: EntityId, geometry: &viewport::Geometry, transform: viewport::Transform| {
        for t in geometry.indices().chunks(3) {
            let p = t.iter().map(|i| geometry.vertices()[*i as usize]);
            let c = p.fold([0.; 3], |a, v| [a[0] + v[0], a[1] + v[1], a[2] + v[2]]);
            out.push((id, transform.point(c.map(|v| v / 3.))));
        }
    };
    for instance in scene.instances() {
        add(
            instance.id,
            &scene.geometries()[&instance.geometry],
            instance.transform,
        );
    }
    for element in scene.display_elements() {
        add(element.id, &element.geometry, Default::default());
    }
    out
}
fn inside(p: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> bool {
    (0..3).all(|i| p[i] > lo[i] && p[i] < hi[i])
}
/// The extent drawn by one identity.
fn extent(points: &[(EntityId, [f64; 3])], id: EntityId) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for (_, p) in points.iter().filter(|(owner, _)| *owner == id) {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

#[test]
fn configured_window_types_publish_motion_and_keep_reused_and_legacy_openings_on_reopen() {
    use multicad_core::{
        model::{self, WindowPanel, WindowPanelMotion},
        project_file,
    };

    fn reopen(session: &Session) -> Session {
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
        assert_eq!(&reopened, session.document());
        Session::new(reopened).unwrap()
    }

    let legacy = room();
    let mut session = reopen(&legacy.session);
    let legacy_scene = publish(&session);
    let old_window = legacy_scene
        .display_elements()
        .find(|e| e.id == legacy.window)
        .unwrap();
    let old_vertices = old_window.geometry.vertices();
    let old_host = model::opening_host(session.document(), legacy.window).unwrap();
    let wall_type = model::read_wall(session.document(), legacy.wall)
        .unwrap()
        .wall_type;
    let profiles = [
        (
            "Asymmetric casement",
            [400., 900.],
            [
                WindowPanelMotion::Hinged {
                    hinge: Hinge::Start,
                },
                WindowPanelMotion::Hinged { hinge: Hinge::End },
            ],
        ),
        (
            "Two-track slider",
            [650., 550.],
            [
                WindowPanelMotion::Sliding {
                    direction: Hinge::End,
                },
                WindowPanelMotion::Sliding {
                    direction: Hinge::Start,
                },
            ],
        ),
    ];
    let types = profiles.map(|(name, widths, motions)| {
        let panels = widths
            .into_iter()
            .zip(motions)
            .map(|(width_mm, motion)| WindowPanel { width_mm, motion })
            .collect();
        NewType::new(
            name,
            NewTypeKind::Opening(OpeningTypeDefinition {
                kind: OpeningKind::PanelWindow { panels },
                width: length(widths.into_iter().sum()),
                height: length(1000.),
                sill: length(950.),
            }),
        )
    });
    let opening = |opening_type, offset| Opening {
        id: EntityId::new(),
        opening_type,
        segment: 0,
        offset: length(offset),
        width: None,
        height: None,
        sill: None,
        door_orientation: None,
    };
    let hinged = opening(types[0].id, 750.);
    let sliding = opening(types[1].id, 3000.);
    let reused = opening(types[0].id, 1400.);
    let mut host_parts = vec![];
    for (name, y, openings, new_types) in [
        (
            "First host",
            3000.,
            vec![hinged.clone(), sliding.clone()],
            types.as_slice(),
        ),
        ("Second host", 6500., vec![reused.clone()], &[]),
    ] {
        let request = WallRequest::new(
            name,
            WallDefinition {
                route: None,
                output: BodyOutput {
                    body: EntityId::new(),
                },
                wall_type,
                tilt_deg: 0.,
                stair_cut: None,
                automatic_slab: false,
                layer_placement: None,
                path: [0., 5200.].map(|x| [length(x), length(y)]).to_vec(),
                closed: false,
                level: None,
                base_z: length(0.),
                thickness: None,
                height: None,
                justification: None,
                cutouts: vec![],
                openings,
            },
        );
        let prepared = prepare_wall_change(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            new_types,
            &WallChange::Create(&request),
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        host_parts.push((request.feature, request.body));
    }

    let check = |session: &Session| {
        let scene = publish(session);
        let new_legacy = scene
            .display_elements()
            .find(|e| e.id == legacy.window)
            .unwrap();
        assert_eq!(new_legacy.geometry.vertices(), old_vertices);
        assert_eq!(new_legacy.host, old_host.part);

        let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
        for (window, at, y, host, expected) in [
            (&hinged, 750., 3000., host_parts[0], profiles[0]),
            (&sliding, 3000., 3000., host_parts[0], profiles[1]),
            (&reused, 1400., 6500., host_parts[1], profiles[0]),
        ] {
            let source = model::opening_host(session.document(), window.id).unwrap();
            assert_eq!((source.wall, source.part), host);
            let saved = model::read_wall(session.document(), host.0).unwrap();
            assert!(saved.openings.contains(window));
            let definition =
                model::read_opening_type(session.document(), window.opening_type).unwrap();
            let panels = definition.kind.window_panels().unwrap();
            assert_eq!(
                session.document().get(window.opening_type).unwrap().name,
                expected.0
            );
            assert_eq!(
                panels
                    .iter()
                    .map(|panel| panel.width_mm)
                    .collect::<Vec<_>>(),
                expected.1
            );
            assert_eq!(
                panels.iter().map(|panel| panel.motion).collect::<Vec<_>>(),
                expected.2
            );
            let element = scene
                .display_elements()
                .find(|e| e.id == window.id)
                .unwrap();
            assert_eq!(element.host, host.1);
            let mesh = &element.geometry;
            let glazing: BTreeMap<_, Vec<_>> = mesh
                .indices()
                .as_chunks::<3>()
                .0
                .iter()
                .zip(mesh.triangle_faces())
                .filter(|&(_, &face)| {
                    mesh.face_color(face) == Some(super::opening_display::GLAZING_RGBA)
                })
                .fold(BTreeMap::new(), |mut spans, (triangle, &face)| {
                    spans
                        .entry(face)
                        .or_default()
                        .extend(triangle.map(|vertex| mesh.vertices()[vertex as usize]));
                    spans
                });
            assert_eq!(glazing.len(), panels.len());
            let swings: Vec<_> = plan
                .vectors
                .iter()
                .filter_map(|vector| match vector.curve {
                    VectorCurve::Ellipse {
                        center,
                        major_mm,
                        start_rad,
                        end_rad,
                        ..
                    } if vector.source == host.1
                        && (center[1] - y).abs() <= 101.
                        && center[0] >= at - 1.
                        && center[0] <= at + 1301. =>
                    {
                        Some((center, major_mm, start_rad, end_rad))
                    }
                    _ => None,
                })
                .collect();
            let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
            let travel_faces = mesh
                .triangle_faces()
                .iter()
                .copied()
                .filter(|&face| mesh.face_color(face) == Some(super::opening_display::TRAVEL_RGBA))
                .collect::<std::collections::BTreeSet<_>>();
            if window.id == sliding.id {
                assert!(swings.is_empty());
                assert_eq!(travel_faces.len(), 6);
                assert!(glazing.values().flatten().all(|p| (p[1] - y).abs() < 100.));
                for (tail, tip) in [(at + 162.5, at + 487.5), (at + 1062.5, at + 787.5)] {
                    assert!(plan.vectors.iter().any(|vector| vector.source == host.1
                        && matches!(vector.curve, VectorCurve::Line { a, b }
                            if near(a[0], tail) && near(b[0], tip)
                                && near(a[1], b[1]) && a[1] > y && a[1] < y + 100.)));
                }
            } else {
                assert_eq!(swings.len(), 2);
                assert!(travel_faces.is_empty());
                for (hinge, width, start, end) in [
                    (at, 400., 0., std::f64::consts::FRAC_PI_2),
                    (
                        at + 1300.,
                        900.,
                        std::f64::consts::FRAC_PI_2,
                        std::f64::consts::PI,
                    ),
                ] {
                    assert!(swings.iter().any(|&(center, radius, from, to)| near(
                        center[0], hinge
                    ) && near(
                        center[1], y
                    ) && near(
                        radius, width
                    ) && near(
                        from, start
                    ) && near(to, end)));
                }
                for (points, width) in glazing.values().zip([400., 900.]) {
                    assert!(points.iter().any(|p| (p[1] - y).abs() >= width - 51.));
                }
            }
        }
    };
    check(&session);
    check(&reopen(&session));
}

#[test]
fn a_wall_door_and_window_are_drawn_in_3d_inside_their_openings() {
    let r = room();
    let scene = publish(&r.session);
    let points = drawn(&scene);
    // The door opening x 500–1400, through the wall, floor to head; the
    // window opening x 2200–3400, sill 900 to head 2100.
    let door_void = ([501., -99., 1.], [1399., 99., 2099.]);
    let window_void = ([2201., -99., 901.], [3399., 99., 2099.]);
    let in_door: Vec<_> = points
        .iter()
        .filter(|(_, p)| inside(*p, door_void.0, door_void.1))
        .collect();
    assert!(
        !in_door.is_empty(),
        "the door opening is an empty cutout in 3D: nothing is drawn inside it"
    );
    assert!(in_door.iter().all(|(id, _)| *id == r.door.id));
    let in_window: Vec<_> = points
        .iter()
        .filter(|(_, p)| inside(*p, window_void.0, window_void.1))
        .collect();
    assert!(
        !in_window.is_empty(),
        "the window opening is an empty cutout in 3D: nothing is drawn inside it"
    );
    assert!(in_window.iter().all(|(id, _)| *id == r.window));

    // The door leaf stands open on the +Y face at the hinge jamb, a full
    // door width long, as in the plan.
    let leaf = points
        .iter()
        .filter(|(id, p)| *id == r.door.id && p[1] > 100.)
        .map(|(_, p)| *p)
        .collect::<Vec<_>>();
    assert!(!leaf.is_empty(), "the door leaf is drawn open");
    let (lo, hi) = extent(&points, r.door.id);
    assert!(
        (lo[0] - 500.).abs() < 1e-6 && (hi[0] - 1400.).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    assert!(
        (lo[1] + 100.).abs() < 1e-6 && (hi[1] - 1000.).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    assert!(
        lo[2].abs() < 1e-6 && (hi[2] - 2100.).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    let (lo, hi) = extent(&points, r.window);
    assert!(
        (lo[0] - 2200.).abs() < 1e-6 && (hi[0] - 3400.).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    assert!(
        (lo[2] - 900.).abs() < 1e-6 && (hi[2] - 2100.).abs() < 1e-6,
        "{lo:?} {hi:?}"
    );
    // The plan leaf line is the 3D leaf's hinge edge: (500, 100) to (500, 1000).
    let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
    let leaf_line = |plan: &viewport::ArchitecturePlan, end: f64| {
        plan.vectors.iter().any(|v| {
            matches!(v.curve, VectorCurve::Line { a, b }
                if (a[0] - 500.).abs() < 1e-6 && (b[0] - 500.).abs() < 1e-6
                    && (a[1] - 100.).abs() < 1e-6 && (b[1] - end).abs() < 1e-6)
        })
    };
    assert!(leaf_line(plan, 1000.));

    // Display elements share their wall's visibility.
    let hidden = scene
        .visible_subset(&std::collections::BTreeSet::new())
        .unwrap();
    assert_eq!(hidden.display_elements().count(), 0);
    assert_eq!(scene.display_elements().count(), 2);
    assert!(scene.display_elements().all(|e| e.host == r.body));

    // The opening cut is unchanged: the wall solid keeps both voids.
    let native = Compiler::default()
        .compile(r.session.document(), r.session.revision())
        .unwrap();
    let volume = native.snapshot().shapes[&r.wall].volume_mm3;
    let expected = 4000. * 200. * 2500. - 900. * 200. * 2100. - 1200. * 200. * 1200.;
    assert!((volume - expected).abs() < 1e-3, "{volume}");
}

#[test]
fn editing_a_door_updates_its_2d_symbol_and_3d_element_together() {
    let mut r = room();
    let mut wider = r.door.clone();
    wider.width = Some(length(1000.));
    let prepared = prepare_wall_opening(
        &r.session,
        r.session.revision(),
        Actor::local(Channel::Ui),
        r.wall,
        &[],
        &WallOpeningChange::ReplaceOpening(wider),
    )
    .unwrap();
    r.session.commit(prepared.prepared).unwrap();
    let scene = publish(&r.session);
    let points = drawn(&scene);
    let (lo, hi) = extent(&points, r.door.id);
    assert!(
        (hi[0] - 1500.).abs() < 1e-6,
        "3D door is 1000 mm wide: {lo:?} {hi:?}"
    );
    assert!(
        (hi[1] - 1100.).abs() < 1e-6,
        "3D leaf is 1000 mm long: {lo:?} {hi:?}"
    );
    let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
    assert!(
        plan.vectors
            .iter()
            .any(|v| matches!(v.curve, VectorCurve::Line { a, b }
            if (a[0] - 500.).abs() < 1e-6 && (b[1] - 1100.).abs() < 1e-6)),
        "2D leaf line is 1000 mm long"
    );
}

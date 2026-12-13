//! Cabinetry machining: grooves, rabbets, pockets, face and edge drilling and
//! hardware patterns with per-material allowances cut into one or several
//! panels, with measured records, edits, refusals, deletion, Undo and
//! save/reopen. A drawer rail's holes reach a panel through the general
//! source-driven transfer engine.
use multicad_core::{
    commands::{Actor, Channel, Prepared, Request, Session},
    constraint_sketch::Dimension,
    document::{Document, Entity, EntityData, EntityId, Mutation},
    materials::*,
    model::*,
    parameters::BoundExpression,
    project_file::{self, ProjectFile},
    references::{self, AnalyticGeometry, Attachment, GeometryIntent, Resolution},
};
use multicad_kernel::{GeometryPolicy, Solid};
use multicad_model::{Compiler, GeometryBackend, Model};
use multicad_precision::PortableMath as _;
use std::f64::consts::PI;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-3, "{a} != {b}");
}
fn compile(s: &Session) -> Model {
    Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
}
fn checked(s: &mut Session, prepared: Prepared) {
    Compiler::default()
        .compile(prepared.document(), s.revision() + 1)
        .unwrap();
    s.commit(prepared).unwrap();
}
fn volume(m: &Model, part: EntityId) -> f64 {
    let snapshot = m.snapshot();
    let head = snapshot
        .bodies
        .get(&part)
        .or_else(|| snapshot.body_sources.get(&part))
        .unwrap();
    m.solid(*head).unwrap().volume_mm3().unwrap()
}
fn bound(s: &Session, text: &str) -> Dimension {
    Dimension::Expression {
        expression: BoundExpression::bind(s.document(), text, "mm", None).unwrap(),
    }
}

struct Fixture {
    s: Session,
    birch: EntityId,
    mdf: EntityId,
    side: PanelRequest,
    other: PanelRequest,
    door: PanelRequest,
}
fn material(name: &str) -> Entity {
    Entity::new(
        name,
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [200, 180, 150, 255],
            section_hatch: None,
        },
    )
}
fn stock(material: EntityId, name: &str) -> Entity {
    LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2500.,
            width_mm: 1250.,
            grain: Grain::None,
        },
    })
    .entity(EntityId::new(), name)
    .unwrap()
}
fn panel(stock: EntityId, name: &str, origin: [f64; 3]) -> PanelRequest {
    PanelRequest::new(
        name,
        PanelDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            source: PanelSource::Rectangle {
                stock,
                plane: PanelPlane::Xy,
                origin: origin.map(length),
                length: length(600.),
                width: length(400.),
            },
            grain: GrainAxis::U,
            edges: PanelEdges::default(),
            oversize: None,
        },
    )
}
/// Two 600 × 400 × 18 birch sides and an MDF door, each on XY.
fn fixture() -> Fixture {
    let mut s = Session::new(Document::new("Machining").unwrap()).unwrap();
    let (birch, mdf) = (material("Birch plywood"), material("MDF"));
    let (ply, board) = (stock(birch.id, "Ply 18"), stock(mdf.id, "MDF 18"));
    let ids = (birch.id, mdf.id, ply.id, board.id);
    s.commit(prepare_library(&s, 0, actor(), &[birch, mdf, ply, board]).unwrap())
        .unwrap();
    let mut width = Entity::new(
        "groove_offset",
        EntityData::Parameter {
            expression: "20".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    width.description = "Back groove from the rear edge".into();
    s.apply(Request {
        expected_revision: s.revision(),
        actor: actor(),
        label: "Parameter".into(),
        edits: vec![Mutation::Insert(width)],
    })
    .unwrap();
    let side = panel(ids.2, "Left side", [0., 0., 0.]);
    let other = panel(ids.2, "Right side", [0., 0., 100.]);
    let door = panel(ids.3, "Door", [0., 0., 200.]);
    for p in [&side, &other, &door] {
        let prepared = prepare_panel(&s, s.revision(), actor(), p).unwrap();
        checked(&mut s, prepared.prepared);
    }
    Fixture {
        s,
        birch: ids.0,
        mdf: ids.1,
        side,
        other,
        door,
    }
}
const PANEL: f64 = 600. * 400. * 18.;

fn machine(s: &mut Session, name: &str, def: MachiningDefinition) -> MachiningPrepared {
    let p = prepare_machining(s, s.revision(), actor(), name, &def).unwrap();
    let out = p.clone();
    checked(s, p.model.prepared);
    out
}

#[test]
fn rust_drills_per_hole_diameters_and_blind_depths_with_a_through_default() {
    let mut f = fixture();
    let before = f.s.document().clone();
    let revision = f.s.revision();
    let machining = MachiningDefinition {
        generated_by: None,
        face: MachiningFace::Top,
        targets: vec![f.side.body],
        suppressed: false,
        kind: MachiningKind::DrillWithOverrides {
            holes: vec![
                DrillHole {
                    at: [100., 100.].map(length),
                    depth: Some(bound(&f.s, "=$groove_offset / 2")),
                    diameter: Some(length(6.)),
                },
                DrillHole {
                    at: [150., 150.].map(length),
                    depth: Some(length(12.)),
                    diameter: Some(length(8.)),
                },
                DrillHole {
                    at: [200., 200.].map(length),
                    depth: None,
                    diameter: None,
                },
            ],
            diameter: length(5.),
            depth: None,
        },
    };
    let prepared =
        prepare_machining(&f.s, revision, actor(), "Mixed-depth drilling", &machining).unwrap();
    assert_eq!(f.s.document(), &before);
    let cut = prepared.model.outputs[0].feature;
    let operation = prepared.operation;
    let inspect = |document: &Document| {
        let native = Compiler::default()
            .compile_with_backend(document, revision, GeometryBackend::Rust, None)
            .unwrap();
        assert_eq!(native.snapshot().bodies[&f.side.body], cut);
        let solid = native.solid(cut).unwrap();
        assert!(solid.uses_rust_geometry());
        let removed = PI * (3_f64.powi(2) * 10. + 4_f64.powi(2) * 12. + 2.5_f64.powi(2) * 18.);
        near(solid.volume_mm3().unwrap(), PANEL - removed);
        let faces = solid.faces().unwrap();
        for (z, radius) in [(8., 3_f64), (6., 4_f64)] {
            assert!(faces.iter().any(|face| {
                face.plane
                    .is_some_and(|(point, normal)| (point[2] - z).abs() < 1e-6 && normal[2] > 0.99)
                    && (face.area_mm2 - PI * radius.powi(2)).abs() < 1e-3
            }));
        }
        let report = native.machining(document).unwrap();
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].operation, operation);
        assert_eq!(report[0].face, MachiningFace::Top);
        let holes: Vec<_> = report[0]
            .holes
            .iter()
            .map(|hole| (hole.at, hole.diameter_mm, hole.depth_mm, hole.through))
            .collect();
        assert_eq!(
            holes,
            [
                ([100., 100.], 6., 10., false),
                ([150., 150.], 8., 12., false),
                ([200., 200.], 5., 18., true)
            ]
        );
        near(report[0].removed_mm3, removed);
    };
    inspect(prepared.model.prepared.document());
    f.s.commit(prepared.model.prepared).unwrap();
    assert_eq!(f.s.revision(), revision + 1);

    let file = ProjectFile::new(f.s.document().clone()).unwrap();
    assert!(file.capabilities().contains(DRILL_OVERRIDES_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(
        read_machining(&reopened.document, operation).unwrap(),
        machining
    );
    inspect(&reopened.document);
    f.s.undo(f.s.revision(), actor()).unwrap();
    assert_eq!(f.s.document(), &before);
}

#[test]
fn positioned_grooves_cut_the_exact_diagonal_footprint_and_open_at_a_valid_edge() {
    let mut f = fixture();
    let design = |part, start: [f64; 2], end: [f64; 2], width, depth| MachiningDefinition {
        generated_by: None,
        kind: MachiningKind::PositionedGroove {
            start: start.map(length),
            end: end.map(length),
            width: length(width),
            depth: length(depth),
        },
        face: MachiningFace::Top,
        targets: vec![part],
        suppressed: false,
    };
    for (start, end, width, depth, detail) in [
        ([100., 100.], [100., 100.], 10., 8., "distinct endpoints"),
        ([100., 100.], [190., 220.], 0., 8., "positive width"),
        ([0., 100.], [100., 200.], 10., 8., "full groove width"),
        ([100., 100.], [190., 220.], 10., 18., "cut through"),
    ] {
        let definition = design(f.side.body, start, end, width, depth);
        let error = resolve_machining(f.s.document(), f.s.parameters(), &definition, f.side.body)
            .unwrap_err();
        assert!(error.to_string().contains(detail), "{error}");
    }

    let diagonal = design(f.side.body, [100., 100.], [190., 220.], 10., 8.);
    let open = design(f.other.body, [0., 70.], [120., 70.], 8., 4.);
    let diagonal_outline = [[104., 97.], [194., 217.], [186., 223.], [96., 103.]];
    let open_outline = [[0., 66.], [120., 66.], [120., 74.], [0., 74.]];
    for (definition, part, footprint, size, depth) in [
        (&diagonal, f.side.body, diagonal_outline, [150., 10.], 8.),
        (&open, f.other.body, open_outline, [120., 8.], 4.),
    ] {
        let preview =
            resolve_machining(f.s.document(), f.s.parameters(), definition, part).unwrap();
        assert_eq!(preview.prisms.len(), 1);
        let recess = &preview.recesses[0];
        assert_eq!(recess.outline, footprint);
        near(recess.size_mm[0], size[0]);
        near(recess.size_mm[1], size[1]);
        near(recess.depth_mm, depth);
    }
    let open_tool =
        resolve_machining(f.s.document(), f.s.parameters(), &open, f.other.body).unwrap();
    assert!(
        open_tool.prisms[0]
            .polygon
            .iter()
            .any(|point| point[1] < 0.)
    );

    let diagonal = machine(&mut f.s, "Diagonal groove", diagonal).operation;
    let open = machine(&mut f.s, "Open end groove", open).operation;
    let inspect = |document: &Document| {
        let rust = Compiler::default()
            .compile_with_backend(document, 0, GeometryBackend::Rust, None)
            .unwrap();
        let report = rust.machining(document).unwrap();
        for (operation, part, z, area, depth, footprint) in [
            (diagonal, f.side.body, 10., 150. * 10., 8., diagonal_outline),
            (open, f.other.body, 114., 120. * 8., 4., open_outline),
        ] {
            let solid = rust.solid(rust.snapshot().bodies[&part]).unwrap();
            assert!(solid.uses_rust_geometry());
            assert_eq!(solid.solid_count().unwrap(), 1);
            near(solid.volume_mm3().unwrap(), PANEL - area * depth);
            assert!(solid.faces().unwrap().iter().any(|face| {
                face.plane
                    .is_some_and(|(point, normal)| (point[2] - z).abs() < 1e-6 && normal[2] > 0.99)
                    && (face.area_mm2 - area).abs() < 1e-3
            }));
            let groove = report
                .iter()
                .find(|row| row.operation == operation)
                .unwrap();
            assert_eq!(groove.recesses[0].outline, footprint);
            near(groove.removed_mm3, area * depth);
        }
    };
    inspect(f.s.document());
    let file = ProjectFile::new(f.s.document().clone()).unwrap();
    assert!(file.capabilities().contains(POSITIONED_GROOVE_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    inspect(&reopened.document);
}

#[test]
fn positioned_pockets_cut_rotated_sharp_and_analytic_rounded_floors_after_reopen() {
    let mut f = fixture();
    let design = |part, face, center: [f64; 2], size: [f64; 2], radius: Option<f64>, depth| {
        MachiningDefinition {
            generated_by: None,
            kind: MachiningKind::PositionedPocket {
                center: center.map(length),
                size: size.map(length),
                direction: angle(30.),
                radius: radius.map(length),
                depth: length(depth),
            },
            face,
            targets: vec![part],
            suppressed: false,
        }
    };
    for (center, size, radius, depth, detail) in [
        (
            [100., 100.],
            [60., 0.],
            None,
            6.,
            "positive length and width",
        ),
        ([100., 100.], [60., 30.], Some(-1.), 6., "shorter side"),
        ([100., 100.], [60., 30.], Some(16.), 6., "shorter side"),
        (
            [0., 100.],
            [60., 30.],
            Some(10.),
            6.,
            "inside the receiving face",
        ),
        ([100., 100.], [60., 30.], None, 18., "cut through"),
    ] {
        let definition = design(f.side.body, MachiningFace::Top, center, size, radius, depth);
        let error = resolve_machining(f.s.document(), f.s.parameters(), &definition, f.side.body)
            .unwrap_err();
        assert!(error.to_string().contains(detail), "{error}");
    }

    let size = [60., 30.];
    let cases = [
        (&f.side, MachiningFace::Top, [150., 120.], None, 6., 12., 1.),
        (
            &f.side,
            MachiningFace::Top,
            [300., 200.],
            Some(7.),
            8.,
            10.,
            1.,
        ),
        (
            &f.other,
            MachiningFace::Bottom,
            [150., 120.],
            Some(7.),
            8.,
            108.,
            -1.,
        ),
        (
            &f.other,
            MachiningFace::Bottom,
            [300., 200.],
            Some(0.),
            6.,
            106.,
            -1.,
        ),
        (
            &f.door,
            MachiningFace::Top,
            [150., 120.],
            Some(15.),
            4.,
            214.,
            1.,
        ),
    ];
    let mut operations = vec![];
    for (panel, face, center, radius, depth, _, _) in cases {
        let part = panel.body;
        let definition = design(part, face, center, size, radius, depth);
        let preview =
            resolve_machining(f.s.document(), f.s.parameters(), &definition, part).unwrap();
        let recess = &preview.recesses[0];
        let pocket = recess.positioned_pocket.as_ref().unwrap();
        assert_eq!(pocket.center, center);
        near(pocket.direction_deg, 30.);
        assert_eq!(pocket.radius_mm, radius.unwrap_or(0.));
        assert_eq!(recess.size_mm, size);
        let [a, b] = match pocket.boundary[0] {
            CutProfileEdge::Line { a, b } => [a, b],
            _ => panic!("a pocket with one longer side starts with a straight segment"),
        };
        let run = size[0] - 2. * radius.unwrap_or(0.);
        near(b[0] - a[0], run * 3_f64.sqrt() / 2.);
        near(b[1] - a[1], run / 2.);
        let operation = machine(&mut f.s, "Positioned pocket", definition.clone()).operation;
        operations.push((operation, definition, recess.clone()));
    }
    // The existing general round Boolean can still use the same Part's
    // undisturbed flat face after adding a sharp and a rounded pocket.
    let panel = f.side.body;
    let previous = compile(&f.s).snapshot().bodies[&panel];
    let cutter = PrimitiveRequest::new(
        "Round cutter",
        PrimitiveParameters::Cylinder {
            radius: length(5.),
            height: length(11.),
            frame: PrimitiveFrame {
                origin: [450., 280., 8.].map(length),
                ..PrimitiveFrame::default()
            },
        },
    );
    let tool = prepare_primitive(&f.s, f.s.revision(), actor(), &cutter).unwrap();
    checked(&mut f.s, tool.prepared);
    let round_cut = BooleanRequest::new(
        Operation::Cut,
        BodyInput {
            body: panel,
            producer: previous,
        },
        vec![BodyInput {
            body: cutter.body,
            producer: cutter.feature,
        }],
    );
    let prepared = prepare_boolean(&f.s, f.s.revision(), actor(), &round_cut).unwrap();
    checked(&mut f.s, prepared.prepared);

    let drill = |kind| MachiningDefinition {
        generated_by: None,
        kind,
        face: MachiningFace::Top,
        targets: vec![panel],
        suppressed: false,
    };
    let standard = machine(
        &mut f.s,
        "Standard blind drill",
        drill(MachiningKind::Drill {
            holes: vec![[470., 130.].map(length)],
            diameter: length(10.),
            depth: Some(length(5.)),
        }),
    )
    .operation;
    let batch = machine(
        &mut f.s,
        "Mixed blind and through drill",
        drill(MachiningKind::DrillWithOverrides {
            holes: vec![
                DrillHole {
                    at: [100., 320.].map(length),
                    diameter: None,
                    depth: None,
                },
                DrillHole {
                    at: [260., 310.].map(length),
                    diameter: Some(length(12.)),
                    depth: Some(length(7.)),
                },
            ],
            diameter: length(8.),
            depth: None,
        }),
    )
    .operation;
    let before = f.s.document().clone();
    let revision = f.s.revision();
    let rejected = prepare_machining(
        &f.s,
        revision,
        actor(),
        "Hole starting in an existing recess",
        &drill(MachiningKind::Drill {
            holes: vec![[350., 320.].map(length), [300., 200.].map(length)],
            diameter: length(2.),
            depth: Some(length(12.)),
        }),
    )
    .unwrap();
    let failed = Compiler::default().compile_with_backend(
        rejected.model.prepared.document(),
        revision + 1,
        GeometryBackend::Rust,
        None,
    );
    let error = failed
        .err()
        .expect("drilling from a recessed floor must fail");
    assert!(
        error.to_string().contains("overlaps an existing cut"),
        "{error}"
    );
    assert_eq!(f.s.document(), &before);
    assert_eq!(f.s.revision(), revision);

    let inspect = |document: &Document| {
        let model = Compiler::default()
            .compile_with_backend(document, 0, GeometryBackend::Rust, None)
            .unwrap();
        let report = model.machining(document).unwrap();
        let snapshot = model.snapshot();
        for ((operation, definition, recess), (panel, _, _, radius, depth, floor_z, normal_z)) in
            operations.iter().zip(cases)
        {
            assert_eq!(read_machining(document, *operation).unwrap(), *definition);
            let radius = radius.unwrap_or(0.);
            let area = size[0] * size[1] - (4. - PI) * radius.powi(2);
            let row = report
                .iter()
                .find(|row| row.operation == *operation)
                .unwrap();
            let feature = row.feature;
            let before = read_machining_cut(document, feature)
                .unwrap()
                .input
                .producer;
            let previous_volume = model.solid(before).unwrap().volume_mm3().unwrap();
            let solid = model.solid(feature).unwrap();
            assert!(solid.uses_rust_geometry());
            assert_eq!(solid.solid_count().unwrap(), 1);
            near(solid.volume_mm3().unwrap(), previous_volume - area * depth);
            assert!(solid.faces().unwrap().iter().any(|face| {
                face.plane.is_some_and(|(point, normal)| {
                    (point[2] - floor_z).abs() < 1e-6 && normal[2] * normal_z > 0.99
                }) && (face.area_mm2 - area).abs() < 1e-3
            }));
            let result_topology = &snapshot.shapes[&feature].topology;
            let source_topology = &snapshot.shapes[&panel.feature].topology;
            for original in source_topology
                .elements
                .iter()
                .filter(|element| element.key.kind == references::TopologyKind::Face)
            {
                assert!(
                    result_topology.elements.iter().any(|retained| {
                        retained.key.kind == references::TopologyKind::Face
                            && original.origins.is_subset(&retained.origins)
                    }),
                    "missing stock face origins {:?}",
                    original.origins
                );
            }
            let floor_arcs: Vec<_> = result_topology
                .elements
                .iter()
                .filter_map(|element| match element.geometry.as_ref() {
                    Some(AnalyticGeometry::CircularArc {
                        frame, radius_mm, ..
                    }) if (frame.origin_mm[2] - floor_z).abs() < 1e-6 => Some(*radius_mm),
                    _ => None,
                })
                .collect();
            if radius == 0. {
                assert!(floor_arcs.is_empty());
            } else {
                assert!(floor_arcs.len() >= 2, "{floor_arcs:?}");
                for actual in floor_arcs {
                    near(actual, radius);
                }
            }
            assert_eq!(row.recesses.as_slice(), std::slice::from_ref(recess));
            near(row.removed_mm3, area * depth);
        }
        let before = model.solid(previous).unwrap().volume_mm3().unwrap();
        let after = model
            .solid(round_cut.feature)
            .unwrap()
            .volume_mm3()
            .unwrap();
        near(after, before - PI * 5_f64.powi(2) * 10.);
        let standard = report.iter().find(|row| row.operation == standard).unwrap();
        near(standard.removed_mm3, PI * 5_f64.powi(2) * 5.);
        let batch = report.iter().find(|row| row.operation == batch).unwrap();
        near(
            batch.removed_mm3,
            PI * (4_f64.powi(2) * 18. + 6_f64.powi(2) * 7.),
        );
        assert_eq!(snapshot.bodies[&panel], batch.feature);
        let topology = &snapshot.shapes[&batch.feature].topology;
        for ([x, y, z], radius) in [
            ([470., 130., 13.], 5.),
            ([100., 320., 0.], 4.),
            ([100., 320., 18.], 4.),
            ([260., 310., 11.], 6.),
        ] {
            assert!(topology.elements.iter().any(|element| {
                matches!(element.geometry, Some(AnalyticGeometry::CircularArc { frame, radius_mm, .. })
                    if (frame.origin_mm[0] - x).abs() < 1e-6
                        && (frame.origin_mm[1] - y).abs() < 1e-6
                        && (frame.origin_mm[2] - z).abs() < 1e-6
                        && (radius_mm - radius).abs() < 1e-6
                )
            }), "missing drilled rim at ({x}, {y}, {z}) with radius {radius}");
        }
    };
    inspect(f.s.document());
    let file = ProjectFile::new(f.s.document().clone()).unwrap();
    assert!(file.capabilities().contains(POSITIONED_POCKET_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    inspect(&reopened.document);
}

#[test]
fn a_separate_rounded_pocket_keeps_a_previous_blind_or_through_bore() {
    let f = fixture();
    let part = f.side.body;
    let pocket_area = 60. * 30. - (4. - PI) * 7_f64.powi(2);
    let pocket = |center: [f64; 2]| MachiningDefinition {
        generated_by: None,
        suppressed: false,
        face: MachiningFace::Top,
        targets: vec![part],
        kind: MachiningKind::PositionedPocket {
            center: center.map(length),
            size: [60., 30.].map(length),
            direction: angle(30.),
            radius: Some(length(7.)),
            depth: length(6.),
        },
    };

    for blind_depth in [Some(5.), None] {
        let depth = blind_depth.unwrap_or(18.);
        let mut session = Session::new(f.s.document().clone()).unwrap();
        let drill_definition = MachiningDefinition {
            generated_by: None,
            suppressed: false,
            face: MachiningFace::Top,
            targets: vec![part],
            kind: MachiningKind::Drill {
                holes: vec![[450., 300.].map(length)],
                diameter: length(8.),
                depth: blind_depth.map(length),
            },
        };
        let drill = machine(&mut session, "Existing drill", drill_definition.clone());
        let drill_feature = drill.model.outputs[0].feature;
        let drilled = session.document().clone();
        let revision = session.revision();
        let compiler = Compiler::default();
        let bore_area = PI * 4_f64.powi(2);
        let drilled_volume = PANEL - bore_area * depth;
        near(volume(&compile(&session), part), drilled_volume);

        let overlap_valid = prepare_machining(
            &session,
            revision,
            actor(),
            "Pocket over existing bore",
            &pocket([450., 300.]),
        )
        .is_ok_and(|overlap| {
            compiler
                .compile(overlap.model.prepared.document(), revision + 1)
                .is_ok()
        });
        assert!(
            !overlap_valid,
            "the overlapping preview must not apply as a full-depth pocket"
        );
        assert_eq!(session.document(), &drilled);
        assert_eq!(session.revision(), revision);

        let pocket_definition = pocket([150., 120.]);
        let prepared = prepare_machining(
            &session,
            revision,
            actor(),
            "Separate rounded pocket",
            &pocket_definition,
        )
        .unwrap();
        let pocket_operation = prepared.operation;
        let pocket_feature = prepared.model.outputs[0].feature;
        let inspect = |document: &Document, revision| {
            let model = compiler.compile(document, revision).unwrap();
            let snapshot = model.snapshot();
            assert_eq!(snapshot.bodies[&part], pocket_feature);
            assert_eq!(snapshot.bodies[&f.other.body], f.other.feature);
            near(volume(&model, f.other.body), PANEL);
            assert_eq!(document.get(f.side.feature), drilled.get(f.side.feature));
            assert_eq!(document.get(drill_feature), drilled.get(drill_feature));
            assert_eq!(
                read_machining(document, drill.operation).unwrap(),
                drill_definition
            );
            assert_eq!(
                read_machining(document, pocket_operation).unwrap(),
                pocket_definition
            );
            assert_eq!(
                read_machining_cut(document, pocket_feature).unwrap().input,
                BodyInput {
                    body: part,
                    producer: drill_feature
                }
            );

            let solid = model.solid(pocket_feature).unwrap();
            assert!(solid.uses_rust_geometry());
            assert_eq!(solid.solid_count().unwrap(), 1);
            near(
                solid.volume_mm3().unwrap(),
                drilled_volume - pocket_area * 6.,
            );
            let faces = solid.faces().unwrap();
            let cap_area = |z: f64, outward: f64| {
                faces
                    .iter()
                    .filter(|face| {
                        face.plane.is_some_and(|(point, normal)| {
                            (point[2] - z).abs() < 1e-6 && normal[2] * outward > 0.99
                        })
                    })
                    .map(|face| face.area_mm2)
                    .sum::<f64>()
            };
            near(cap_area(18., 1.), 600. * 400. - bore_area - pocket_area);
            near(cap_area(12., 1.), pocket_area);
            if blind_depth.is_some() {
                near(cap_area(13., 1.), bore_area);
                near(cap_area(0., -1.), 600. * 400.);
            } else {
                near(cap_area(0., -1.), 600. * 400. - bore_area);
            }

            let topology = &snapshot.shapes[&pocket_feature].topology;
            let has_arc = |at: [f64; 3], radius: f64| {
                topology.elements.iter().any(|element| {
                    matches!(element.geometry, Some(AnalyticGeometry::CircularArc { frame, radius_mm, .. })
                        if (radius_mm - radius).abs() < 1e-6
                        && frame.origin_mm.into_iter().zip(at).all(|(a, b)| (a - b).abs() < 1e-6))
                })
            };
            assert!(has_arc([450., 300., 18.], 4.));
            assert!(has_arc([450., 300., 18. - depth], 4.));
            let (sin, cos) = 30_f64.to_radians().portable_sin_cos();
            for [u, v] in [[-23., -8.], [-23., 8.], [23., -8.], [23., 8.]] {
                assert!(has_arc(
                    [150. + u * cos - v * sin, 120. + u * sin + v * cos, 12.],
                    7.
                ));
            }

            let cuts = model.cut_list(document).unwrap();
            let panel = cuts.iter().find(|row| row.part == part).unwrap();
            assert_eq!(panel.operations.len(), 2);
            assert!(panel.operations.contains(&drill.operation));
            assert!(panel.operations.contains(&pocket_operation));
            let machining = model.machining(document).unwrap();
            let bore = machining
                .iter()
                .find(|row| row.operation == drill.operation)
                .unwrap();
            let [hole] = bore.holes.as_slice() else {
                panic!("one retained bore")
            };
            assert_eq!(hole.center, [450., 300., 18.]);
            assert_eq!(hole.axis, [0., 0., -1.]);
            assert_eq!(
                (hole.diameter_mm, hole.depth_mm, hole.through),
                (8., depth, blind_depth.is_none())
            );
            near(bore.removed_mm3, bore_area * depth);
            let recess = machining
                .iter()
                .find(|row| row.operation == pocket_operation)
                .unwrap();
            let [pocket] = recess.recesses.as_slice() else {
                panic!("one rounded pocket")
            };
            assert_eq!((pocket.size_mm, pocket.depth_mm), ([60., 30.], 6.));
            let profile = pocket.positioned_pocket.as_ref().unwrap();
            assert_eq!(profile.center, [150., 120.]);
            assert_eq!(profile.radius_mm, 7.);
            near(profile.direction_deg, 30.);
            near(recess.removed_mm3, pocket_area * 6.);
        };
        inspect(prepared.model.prepared.document(), revision + 1);
        assert_eq!(session.document(), &drilled);
        session.commit(prepared.model.prepared).unwrap();
        let applied = session.document().clone();
        session.undo(session.revision(), actor()).unwrap();
        assert_eq!(session.document(), &drilled);
        near(volume(&compile(&session), part), drilled_volume);
        session.redo(session.revision(), actor()).unwrap();
        assert_eq!(session.document(), &applied);
        inspect(session.document(), session.revision());

        let file = ProjectFile::new(applied.clone()).unwrap();
        let mut bytes = vec![];
        project_file::write(&file, &mut bytes, Default::default()).unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        assert_eq!(reopened.document, applied);
        inspect(&reopened.document, 0);
    }
}

#[test]
fn stopped_groove_and_angled_elongated_hole_keep_their_native_floors_and_save() {
    let mut f = fixture();
    let groove = |end_inset, part| MachiningDefinition {
        generated_by: None,
        suppressed: false,
        face: MachiningFace::Top,
        targets: vec![part],
        kind: MachiningKind::StoppedGroove {
            along: PanelAxis::U,
            offset: length(20.),
            width: length(6.),
            depth: length(5.),
            start_inset: Some(length(30.)),
            end_inset,
        },
    };
    let bounded = groove(Some(length(505.)), f.side.body);
    let one_open = groove(None, f.other.body);
    let machined =
        resolve_machining(f.s.document(), f.s.parameters(), &bounded, f.side.body).unwrap();
    assert_eq!(machined.recesses[0].size_mm, [65., 6.]);
    assert_eq!(machined.recesses[0].outline[0], [30., 20.]);
    assert_eq!(machined.recesses[0].outline[2], [95., 26.]);
    assert!(
        resolve_machining(
            f.s.document(),
            f.s.parameters(),
            &groove(Some(length(580.)), f.side.body),
            f.side.body
        )
        .is_err()
    );
    machine(&mut f.s, "Both stopped", bounded);
    machine(&mut f.s, "Open end", one_open);
    let native = compile(&f.s);
    near(volume(&native, f.side.body), PANEL - 65. * 6. * 5.);
    near(volume(&native, f.other.body), PANEL - 570. * 6. * 5.);
    let head = native.snapshot().bodies[&f.side.body];
    let faces = native.solid(head).unwrap().faces().unwrap();
    for (x, sign) in [(30., 1.), (95., -1.)] {
        let wall = faces
            .iter()
            .find(|face| {
                face.plane.is_some_and(|(point, normal)| {
                    (point[0] - x).abs() < 1e-6 && sign * normal[0] > 0.99
                })
            })
            .expect("native end wall leaves material outside the cut");
        near(wall.area_mm2, 6. * 5.);
    }

    let elongated = MachiningDefinition {
        generated_by: None,
        suppressed: false,
        face: MachiningFace::Top,
        targets: vec![f.side.body],
        kind: MachiningKind::ElongatedHole {
            center: [length(200.), length(90.)],
            length: length(28.),
            width: length(8.),
            depth: length(5.),
            direction: angle(35.),
        },
    };
    let resolved =
        resolve_machining(f.s.document(), f.s.parameters(), &elongated, f.side.body).unwrap();
    let (a, b, r) = resolved.prisms[0].slot.expect("analytic rounded slot");
    // On the top face, the inward tool uses V then U for a right-handed frame.
    let (sin, cos) = 35_f64.to_radians().portable_sin_cos();
    near(b[0] - a[0], 20. * sin);
    near(b[1] - a[1], 20. * cos);
    near(r, 4.);
    machine(&mut f.s, "Angled elongated hole", elongated);

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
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
    .project;
    assert!(opened.capabilities().contains(STOPPED_GROOVE_CAPABILITY));
    assert!(opened.capabilities().contains(ELONGATED_HOLE_CAPABILITY));
    assert_eq!(&opened.document, f.s.document());
    for required in [STOPPED_GROOVE_CAPABILITY, ELONGATED_HOLE_CAPABILITY] {
        let mut supported = project_file::supported_capabilities();
        supported.remove(required);
        let refused = project_file::read(&mut bytes.as_slice(), Default::default(), &supported)
            .expect_err("older builds must refuse the unknown operation");
        assert!(refused.to_string().contains(required));
    }
    let rebuilt = Compiler::default()
        .compile_with_backend(&opened.document, 0, GeometryBackend::Rust, None)
        .unwrap();
    let slot_area = 8. * 20. + PI * 4_f64.powi(2);
    near(
        volume(&rebuilt, f.side.body),
        PANEL - (65. * 6. + slot_area) * 5.,
    );
    let head = rebuilt.snapshot().bodies[&f.side.body];
    let faces = rebuilt.solid(head).unwrap().faces().unwrap();
    assert!(faces.iter().any(|face| {
        face.plane
            .is_some_and(|(point, normal)| (point[2] - 13.).abs() < 1e-6 && normal[2] > 0.99)
            && (face.area_mm2 - slot_area).abs() < 1e-3
    }));
}

#[test]
fn rust_machines_a_blind_rectangular_pocket_with_the_bottom_material_intact() {
    let mut f = fixture();
    let pocket = machine(
        &mut f.s,
        "Rectangular pocket",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Pocket {
                center: [length(100.), length(200.)],
                size: [length(40.), length(30.)],
                depth: length(5.),
            },
            face: MachiningFace::Top,
            targets: vec![f.side.body],
        },
    );
    let rust = Compiler::default()
        .compile_with_backend(f.s.document(), f.s.revision(), GeometryBackend::Rust, None)
        .unwrap();
    let feature = pocket.model.outputs[0].feature;
    let solid = rust.solid(feature).unwrap();
    assert!(solid.uses_rust_geometry());
    assert_eq!(solid.solid_count().unwrap(), 1);
    near(volume(&rust, f.side.body), PANEL - 40. * 30. * 5.);
    let native = compile(&f.s);
    near(volume(&rust, f.side.body), volume(&native, f.side.body));
    let source = &native.snapshot().shapes[&f.side.feature].topology;
    let cap = source
        .elements
        .iter()
        .find_map(|face| {
            let anchor = face.frames.iter().find(|f| f.origin.role == "cap.end")?;
            Some((face, anchor))
        })
        .expect("source panel has an authored top face");
    let mut intent = GeometryIntent::capture(source, cap.0.key).unwrap();
    intent.attachment = Some(Attachment {
        outward: false,
        anchor: cap.1.origin.clone(),
        offset_mm: [0.; 3],
        angle_rad: 0.,
    });
    let result = &rust.snapshot().shapes[&feature].topology;
    let Resolution::Resolved {
        frame: Some(frame), ..
    } = references::resolve(&intent, result, f.s.revision())
    else {
        panic!("saved top attachment did not survive the pocket");
    };
    assert_eq!(frame, cap.1.frame);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pocket.step");
    solid.write_step(&path).unwrap();
    let exchanged = Solid::read_step(&path, GeometryPolicy::default()).unwrap();
    let project = ProjectFile::new(f.s.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(&reopened.document, f.s.document());
    let rebuilt = Compiler::default()
        .compile_with_backend(&reopened.document, 0, GeometryBackend::Rust, None)
        .unwrap();
    for checked in [solid, &exchanged, rebuilt.solid(feature).unwrap()] {
        assert_eq!(checked.solid_count().unwrap(), 1);
        near(checked.volume_mm3().unwrap(), PANEL - 40. * 30. * 5.);
        let floor = checked
            .faces()
            .unwrap()
            .into_iter()
            .find(|face| {
                face.plane.is_some_and(|(point, normal)| {
                    (point[2] - 13.).abs() < 1e-6 && normal[2] > 0.99
                })
            })
            .expect("blind pocket leaves a genuine floor at z = 13 mm");
        near(floor.area_mm2, 40. * 30.);
    }
}

#[test]
fn grooves_rabbets_pockets_and_holes_cut_every_target_panel() {
    let mut f = fixture();
    let both = vec![f.side.body, f.other.body];
    let offset = bound(&f.s, "=$groove_offset");
    // A 6 × 8 mm back groove along U, 20 mm (a parameter) from the v start.
    let groove = machine(
        &mut f.s,
        "Back groove",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Groove {
                along: PanelAxis::U,
                offset,
                width: length(6.),
                depth: length(8.),
            },
            face: MachiningFace::Top,
            targets: both.clone(),
        },
    );
    assert_eq!(groove.model.outputs.len(), 2);
    let m = compile(&f.s);
    near(volume(&m, f.side.body), PANEL - 600. * 6. * 8.);
    near(volume(&m, f.other.body), PANEL - 600. * 6. * 8.);
    // A 10 × 9 rabbet on the bottom face along the u end edge.
    machine(
        &mut f.s,
        "Top rabbet",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Rabbet {
                edge: PanelEdgeName::UEnd,
                width: length(10.),
                depth: length(9.),
            },
            face: MachiningFace::Bottom,
            targets: vec![f.side.body],
        },
    );
    // A pocket and blind and through holes.
    machine(
        &mut f.s,
        "Hinge cup",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Pocket {
                center: [length(100.), length(200.)],
                size: [length(40.), length(30.)],
                depth: length(5.),
            },
            face: MachiningFace::Top,
            targets: vec![f.side.body],
        },
    );
    machine(
        &mut f.s,
        "Shelf pins",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Drill {
                holes: vec![[length(300.), length(100.)], [length(300.), length(300.)]],
                diameter: length(5.),
                depth: Some(length(10.)),
            },
            face: MachiningFace::Top,
            targets: vec![f.side.body],
        },
    );
    let through = machine(
        &mut f.s,
        "Cable hole",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Drill {
                holes: vec![[length(450.), length(200.)]],
                diameter: length(20.),
                depth: None,
            },
            face: MachiningFace::Top,
            targets: vec![f.side.body],
        },
    );
    // Dowel holes into the v-start edge, centered in the thickness.
    machine(
        &mut f.s,
        "Dowels",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Drill {
                holes: vec![[length(50.), length(9.)], [length(550.), length(9.)]],
                diameter: length(8.),
                depth: Some(length(15.)),
            },
            face: MachiningFace::Edge {
                edge: PanelEdgeName::VStart,
            },
            targets: vec![f.side.body],
        },
    );
    let m = compile(&f.s);
    let pin = PI * 2.5 * 2.5 * 10.;
    let dowel = PI * 4. * 4. * 15.;
    let cable = PI * 10. * 10. * 18.;
    // The rabbet is on the bottom face, so it does not meet the top groove.
    near(
        volume(&m, f.side.body),
        PANEL - 600. * 6. * 8. - 400. * 10. * 9. - 40. * 30. * 5. - 2. * pin - cable - 2. * dowel,
    );
    // Records: every cut, its holes and recesses, measured removal.
    let records = m.machining(f.s.document()).unwrap();
    assert_eq!(records.len(), 7);
    let cable_rec = records
        .iter()
        .find(|r| r.operation == through.operation)
        .unwrap();
    assert!(cable_rec.holes[0].through);
    near(cable_rec.holes[0].depth_mm, 18.);
    near(cable_rec.removed_mm3, cable);
    assert_eq!(cable_rec.material, Some(f.birch));
    let dowels = records.iter().find(|r| r.name == "Dowels").unwrap();
    assert_eq!(dowels.holes.len(), 2);
    assert_eq!(dowels.holes[0].axis, [0., 1., 0.]);
    near(dowels.holes[0].center[2], 9.);
    near(dowels.removed_mm3, 2. * dowel);
    let groove_rec = records
        .iter()
        .find(|r| r.name == "Back groove" && r.part == f.side.body)
        .unwrap();
    assert_eq!(groove_rec.recesses[0].size_mm, [600., 6.]);
    let list = m.cut_list(f.s.document()).unwrap();
    let side = list.iter().find(|r| r.part == f.side.body).unwrap();
    assert_eq!(side.operations.len(), 6);
    near(side.cut.finished_mm[0], 600.);

    // A parameter moves the groove in both panels; Undo restores it.
    let before = f.s.document().clone();
    let param =
        f.s.document()
            .entities()
            .find(|e| e.name == "groove_offset")
            .unwrap()
            .clone();
    let mut edited = param.clone();
    if let EntityData::Parameter { expression, .. } = &mut edited.data {
        *expression = "394".into();
    }
    let p =
        f.s.prepare(Request {
            expected_revision: f.s.revision(),
            actor: actor(),
            label: "Move groove".into(),
            edits: vec![Mutation::Replace(edited)],
        })
        .unwrap();
    // 394 + 6 = 400 is the far edge: still inside the face.
    checked(&mut f.s, p);
    let m = compile(&f.s);
    let rec = m
        .machining(f.s.document())
        .unwrap()
        .into_iter()
        .find(|r| r.name == "Back groove" && r.part == f.other.body)
        .unwrap();
    near(rec.removed_mm3, 600. * 6. * 8.);
    f.s.undo(f.s.revision(), actor()).unwrap();
    assert_eq!(f.s.document(), &before);

    // Editing an operation rebuilds every target; deleting restores them.
    let mut deeper = read_machining(f.s.document(), groove.operation).unwrap();
    let MachiningKind::Groove { depth, .. } = &mut deeper.kind else {
        unreachable!()
    };
    *depth = length(10.);
    let p =
        prepare_machining_edit(&f.s, f.s.revision(), actor(), groove.operation, &deeper).unwrap();
    checked(&mut f.s, p.model.prepared);
    near(
        volume(&compile(&f.s), f.other.body),
        PANEL - 600. * 6. * 10.,
    );
    let p = prepare_machining_delete(&f.s, f.s.revision(), actor(), groove.operation).unwrap();
    checked(&mut f.s, p);
    let m = compile(&f.s);
    near(volume(&m, f.other.body), PANEL);
    assert_eq!(m.machining(f.s.document()).unwrap().len(), 5);

    // Save and reopen keep the operations and their solids.
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.s.document().clone()).unwrap(),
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
    .project;
    assert!(opened.capabilities().contains(MACHINING_CAPABILITY));
    // Top/bottom/edge grooves, pockets and holes stay readable by builds
    // that predate shelf-pin rows and the inside face.
    assert!(!opened.capabilities().contains(SHELF_PIN_CAPABILITY));
    assert!(!opened.capabilities().contains(INSIDE_FACE_CAPABILITY));
    assert_eq!(&opened.document, f.s.document());
    let reopened = Compiler::default().compile(&opened.document, 0).unwrap();
    near(volume(&reopened, f.side.body), volume(&m, f.side.body));
}

#[test]
fn hardware_patterns_follow_their_source_and_material_allowances() {
    let mut f = fixture();
    // A hinge-plate pattern: two 5 mm holes 32 mm apart, 12 deep; MDF gets
    // 0.5 mm larger and 1 mm deeper holes.
    let pattern = HardwarePatternDefinition {
        holes: vec![
            HardwareHole {
                at: [length(0.), length(-16.)],
                diameter: length(5.),
                depth: Some(length(12.)),
            },
            HardwareHole {
                at: [length(0.), length(16.)],
                diameter: length(5.),
                depth: Some(length(12.)),
            },
        ],
        allowances: vec![MaterialAllowance {
            material: f.mdf,
            diameter: length(0.5),
            depth: length(1.),
        }],
    };
    let (hinge, p) =
        prepare_hardware(&f.s, f.s.revision(), actor(), "Hinge plate", &pattern).unwrap();
    checked(&mut f.s, p);
    machine(
        &mut f.s,
        "Hinge plates",
        MachiningDefinition {
            generated_by: None,
            suppressed: false,
            kind: MachiningKind::Hardware {
                pattern: hinge,
                at: [length(100.), length(37.)],
                quarter_turns: 1,
            },
            face: MachiningFace::Top,
            targets: vec![f.side.body, f.door.body],
        },
    );
    let m = compile(&f.s);
    let birch = 2. * PI * 2.5 * 2.5 * 12.;
    let mdf = 2. * PI * 2.75 * 2.75 * 13.;
    near(volume(&m, f.side.body), PANEL - birch);
    near(volume(&m, f.door.body), PANEL - mdf);
    let records = m.machining(f.s.document()).unwrap();
    let door = records.iter().find(|r| r.part == f.door.body).unwrap();
    assert_eq!(door.material, Some(f.mdf));
    near(door.holes[0].diameter_mm, 5.5);
    // A quarter turn lays the pattern along u: holes at u = 100 ± 16.
    let mut us: Vec<f64> = door.holes.iter().map(|h| h.center[0]).collect();
    us.sort_by(f64::total_cmp);
    near(us[0], 84.);
    near(us[1], 116.);
    near(door.holes[0].center[1], 37.);

    // Editing the pattern rebuilds every placement.
    let mut wider = pattern.clone();
    wider.holes[1].at[1] = length(32.);
    let p = prepare_hardware_edit(&f.s, f.s.revision(), actor(), hinge, &wider).unwrap();
    checked(&mut f.s, p);
    let records = compile(&f.s).machining(f.s.document()).unwrap();
    let side = records.iter().find(|r| r.part == f.side.body).unwrap();
    let mut us: Vec<f64> = side.holes.iter().map(|h| h.center[0]).collect();
    us.sort_by(f64::total_cmp);
    near(us[1], 116.);
    near(us[0], 68.);
}

#[test]
fn unreachable_or_impossible_machining_is_refused() {
    let f = fixture();
    let refuse = |kind: MachiningKind, face: MachiningFace| {
        prepare_machining(
            &f.s,
            f.s.revision(),
            actor(),
            "Bad",
            &MachiningDefinition {
                generated_by: None,
                suppressed: false,
                kind,
                face,
                targets: vec![f.side.body],
            },
        )
        .unwrap_err()
        .message
    };
    let top = MachiningFace::Top;
    let e = refuse(
        MachiningKind::Groove {
            along: PanelAxis::U,
            offset: length(10.),
            width: length(6.),
            depth: length(18.),
        },
        top,
    );
    assert!(e.contains("cut through"), "{e}");
    let e = refuse(
        MachiningKind::Groove {
            along: PanelAxis::V,
            offset: length(598.),
            width: length(6.),
            depth: length(8.),
        },
        top,
    );
    assert!(e.contains("does not fit"), "{e}");
    let e = refuse(
        MachiningKind::Drill {
            holes: vec![[length(2.), length(100.)]],
            diameter: length(8.),
            depth: None,
        },
        top,
    );
    assert!(e.contains("leaves the"), "{e}");
    let e = refuse(
        MachiningKind::Drill {
            holes: vec![[length(50.), length(9.)]],
            diameter: length(20.),
            depth: Some(length(20.)),
        },
        MachiningFace::Edge {
            edge: PanelEdgeName::VStart,
        },
    );
    assert!(e.contains("leaves the"), "{e}");
    let e = refuse(
        MachiningKind::Pocket {
            center: [length(10.), length(10.)],
            size: [length(40.), length(40.)],
            depth: length(5.),
        },
        top,
    );
    assert!(e.contains("leaves the face"), "{e}");
    let e = refuse(
        MachiningKind::Pocket {
            center: [length(100.), length(100.)],
            size: [length(40.), length(40.)],
            depth: length(5.),
        },
        MachiningFace::Edge {
            edge: PanelEdgeName::UStart,
        },
    );
    assert!(e.contains("top or bottom"), "{e}");
    let e = refuse(
        MachiningKind::Rabbet {
            edge: PanelEdgeName::VEnd,
            width: length(400.),
            depth: length(5.),
        },
        top,
    );
    assert!(e.contains("does not leave"), "{e}");
}

/// The drawer-rail example: a rail's holes reach a cabinetry panel through
/// the general transfer engine rather than a cabinetry-specific copy.
#[test]
fn rail_holes_transfer_into_a_cabinet_side_panel() {
    let f = fixture();
    let mut s = f.s;
    let rail = PrimitiveRequest::new(
        "Drawer rail",
        PrimitiveParameters::Box {
            size: [130., 20., 4.].map(length),
            frame: Default::default(),
        },
    );
    let p = prepare_primitive(&s, s.revision(), actor(), &rail).unwrap();
    checked(&mut s, p.prepared);
    let seed = PrimitiveRequest::new(
        "Rail hole",
        PrimitiveParameters::Cylinder {
            radius: length(3.),
            height: length(6.),
            frame: PrimitiveFrame {
                origin: [20., 10., -1.].map(length),
                ..Default::default()
            },
        },
    );
    let p = prepare_primitive(&s, s.revision(), actor(), &seed).unwrap();
    checked(&mut s, p.prepared);
    let cut = BooleanRequest::new(
        Operation::Cut,
        BodyInput {
            body: rail.body,
            producer: rail.feature,
        },
        vec![BodyInput {
            body: seed.body,
            producer: seed.feature,
        }],
    );
    let p = prepare_boolean(&s, s.revision(), actor(), &cut).unwrap();
    checked(&mut s, p.prepared);
    let mut members = vec![];
    for (body, z) in [(rail.body, 18.), (f.side.body, 0.)] {
        let member = ComponentPlacementRequest::new(
            body,
            NumericTransform {
                translation: [length(0.), length(0.), length(z)],
                ..Default::default()
            },
        );
        let p = prepare_place_component(&s, s.revision(), actor(), &member).unwrap();
        s.commit(p.prepared).unwrap();
        members.push(member);
    }
    let assembly = AssemblyRequest::new(
        "Drawer side",
        members.iter().map(|m| m.instance).collect(),
        vec![rail.body, f.side.body],
    );
    s.commit(
        prepare_assembly(&s, s.revision(), actor(), &assembly)
            .unwrap()
            .prepared,
    )
    .unwrap();
    let outer = ComponentPlacementRequest::new(assembly.assembly, NumericTransform::default());
    s.commit(
        prepare_place_component(&s, s.revision(), actor(), &outer)
            .unwrap()
            .prepared,
    )
    .unwrap();
    let m = compile(&s);
    let top = |producer: EntityId, owner: EntityId, z: f64| {
        let mut snapshot = m.snapshot().shapes[&producer].topology.clone();
        snapshot.owner = owner;
        let selected = snapshot
            .elements
            .iter()
            .find(|e| matches!(e.geometry, Some(AnalyticGeometry::Plane { frame }) if frame.normal()[2] > 0.999 && (frame.origin_mm[2] - z).abs() < 1e-7))
            .unwrap();
        AlignmentInput {
            source: owner,
            intent: GeometryIntent::capture(&snapshot, selected.key).unwrap(),
        }
    };
    let source = top(cut.feature, rail.body, 4.);
    let mut request = TransferRequest::new(
        "Rail screws",
        TransferSource {
            component: rail.body,
            path: OccurrencePath {
                root: outer.instance,
                members: vec![members[0].instance],
            },
            selection: TransferSelection::FaceHoles {
                face: source.intent.id,
            },
        },
    );
    request.references.push(source);
    let face = top(f.side.feature, f.side.feature, 18.);
    request.targets.push(TransferTarget::new(
        BodyInput {
            body: f.side.body,
            producer: f.side.feature,
        },
        OccurrencePath {
            root: outer.instance,
            members: vec![members[1].instance],
        },
        face.intent.id,
        TransferTargetParameters {
            diameter: Some(length(4.)),
            depth: TransferDepth::Blind { depth: length(12.) },
            ..Default::default()
        },
    ));
    request.references.push(face);
    let p = prepare_transfer(&s, s.revision(), actor(), &request).unwrap();
    checked(&mut s, p.prepared);
    let m = compile(&s);
    near(volume(&m, f.side.body), PANEL - PI * 2. * 2. * 12.);
    // The panel is still a cut-list panel with its stock.
    let list = m.cut_list(s.document()).unwrap();
    let side = list.iter().find(|r| r.part == f.side.body).unwrap();
    assert!(side.issues.is_empty(), "{:?}", side.issues);
    near(side.cut.finished_mm[0], 600.);
}

#[test]
fn drawing_callouts_follow_drill_edits_and_detach_on_deletion() {
    use multicad_core::drawings::AnnotationEvaluation;
    let mut f = fixture();
    let mut def = MachiningDefinition {
        generated_by: None,
        face: MachiningFace::Top,
        targets: vec![f.side.body],
        suppressed: false,
        kind: MachiningKind::DrillWithOverrides {
            holes: vec![
                DrillHole {
                    at: [100., 100.].map(length),
                    depth: Some(length(10.)),
                    diameter: Some(length(6.)),
                },
                DrillHole {
                    at: [200., 200.].map(length),
                    depth: None,
                    diameter: None,
                },
            ],
            diameter: length(5.),
            depth: None,
        },
    };
    let op = machine(&mut f.s, "Holes", def.clone()).operation;
    let ids =
        super::drawing_annotations::callouts(&mut f.s, f.side.body, &["Ø6 10 DEEP", "Ø5 THRU"], 4);
    let MachiningKind::DrillWithOverrides {
        holes, diameter, ..
    } = &mut def.kind
    else {
        unreachable!()
    };
    holes[0].depth = Some(length(8.));
    *diameter = length(7.);
    let p = prepare_machining_edit(&f.s, f.s.revision(), actor(), op, &def).unwrap();
    checked(&mut f.s, p.model.prepared);
    let evaluate = |s: &Session| {
        compile(s)
            .drawings(s.document(), s.revision(), &Default::default())
            .unwrap()
    };
    let e = evaluate(&f.s);
    for (id, label) in ids.iter().zip(["Ø6 8 DEEP", "Ø7 THRU"]) {
        assert!(
            matches!(&e.annotations[id],AnnotationEvaluation::Ready{graphic} if graphic.text==label),
            "{:?}",
            e.annotations[id]
        );
    }
    let p = prepare_machining_delete(&f.s, f.s.revision(), actor(), op).unwrap();
    checked(&mut f.s, p);
    let e = evaluate(&f.s);
    assert!(
        ids.iter()
            .all(|id| matches!(&e.annotations[id], AnnotationEvaluation::Detached { .. }))
    );
}

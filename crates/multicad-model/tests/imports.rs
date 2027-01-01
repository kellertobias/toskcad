//! STEP and KiCad imports: located exact solids with source identities,
//! reimport matching that keeps Parts, a board with outline, cutout and
//! mounting holes, components from linked STEP models or courtyard
//! envelopes with missing-model diagnostics, board reimport, mounting holes
//! driving a panel cutout through the transfer engine, and save/reopen.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityData, EntityId, Mutation},
    model::{imports::*, *},
    project_file::{self, ProjectFile},
    references::{AnalyticGeometry, GeometryIntent},
};

use multicad_kernel::{
    Solid,
    rust_kernel::{Rational, step::write_box},
};

use multicad_model::{
    Compiler, GeometryBackend, Model,
    imports::{KicadOptions, read_kicad_file_with_backend, read_step_file_with_backend},
};
use std::f64::consts::PI;

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() <= 1e-3, "{a} != {b}");
}

fn compile_with_backend(s: &Session, backend: GeometryBackend) -> Model {
    Compiler::default()
        .compile_with_backend(s.document(), s.revision(), backend, None)
        .unwrap()
}

fn commit_with_backend(s: &mut Session, p: ModelPrepared, backend: GeometryBackend) {
    Compiler::default()
        .compile_with_backend(p.prepared.document(), s.revision() + 1, backend, None)
        .unwrap();
    s.commit(p.prepared).unwrap();
}
fn solid(m: &Model, part: EntityId) -> &Solid {
    let s = m.snapshot();
    let head = s
        .bodies
        .get(&part)
        .or_else(|| s.body_sources.get(&part))
        .unwrap();
    m.solid(*head).unwrap()
}
fn top(m: &Model, producer: EntityId, owner: EntityId, z: f64) -> AlignmentInput {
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
}
/// The Part's current head producer.
fn transfer_head(m: &Model, part: EntityId) -> EntityId {
    let s = m.snapshot();
    *s.bodies
        .get(&part)
        .or_else(|| s.body_sources.get(&part))
        .unwrap()
}

#[test]
fn named_solids_match_by_name_when_their_geometry_changes() {
    let sig = |v: f64| SolidSignature {
        volume_mm3: v,
        min: [0.; 3],
        max: [1.; 3],
    };
    let source = StepSource {
        file_name: "a.step".into(),
        path: None,
        content: multicad_core::project_file::ContentHash::of(b"a"),
        encoding: StepEncoding::OpenCascadeBrep,
        solids: vec![ImportedSolid {
            id: "solid-1".into(),
            name: "Lid".into(),
            signature: sig(10.),
            brep: String::new(),
            missing: false,
        }],
        surfaces: vec![],
        surface_text: None,
    };
    let file = StepFile {
        file_name: "a.step".into(),
        path: None,
        content: multicad_core::project_file::ContentHash::of(b"b"),
        encoding: StepEncoding::OpenCascadeBrep,
        solids: vec![("Lid".into(), String::new(), sig(12.))],
        surfaces: vec![],
        surface_text: None,
    };
    let plan = plan_step_update(&source, &file);
    assert_eq!(plan.matched, vec![("solid-1".to_string(), 0, true)]);
    assert!(plan.added.is_empty() && plan.missing.is_empty());
}

fn rust_box_step(x: i64) -> String {
    write_box(
        [x, 20, 30].map(|dimension| Rational::new(dimension, 1).unwrap()),
        [5., 6., 7.],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap()
}

#[test]
fn rust_step_reimport_and_reopen_preserve_the_part_and_exact_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("solid.step");
    std::fs::write(&path, rust_box_step(10)).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let mut session = Session::new(Document::new("Rust STEP").unwrap()).unwrap();
    let prepared = prepare_step_import(&session, 0, actor(), &file).unwrap();
    let source = prepared.source;
    let part = prepared.model.outputs[0].body;
    session.commit(prepared.model.prepared).unwrap();

    let changed = rust_box_step(15);
    std::fs::write(&path, &changed).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let (plan, prepared) =
        prepare_step_update(&session, session.revision(), actor(), source, &file).unwrap();
    assert_eq!(plan.matched, vec![("solid-1".into(), 0, true)]);
    assert!(plan.added.is_empty() && plan.missing.is_empty());
    session.commit(prepared.model.prepared).unwrap();
    std::fs::remove_file(&path).unwrap();

    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let mut supported = project_file::supported_capabilities();
    assert!(supported.remove(RUST_STEP_SOURCE_CAPABILITY));
    assert!(
        project_file::read(&mut bytes.as_slice(), Default::default(), &supported)
            .expect_err("older readers must reject the new source schema")
            .contains(RUST_STEP_SOURCE_CAPABILITY)
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(&opened.document, session.document());
    assert!(opened.capabilities().contains(RUST_STEP_SOURCE_CAPABILITY));
    assert!(!opened.capabilities().contains(STEP_SOURCE_CAPABILITY));
    let saved = read_step_source(&opened.document, source).unwrap();
    assert_eq!(saved.encoding, StepEncoding::RustStep);
    assert_eq!(saved.solids[0].brep, changed);

    let verify = |backend| {
        let model = Compiler::default()
            .compile_with_backend(&opened.document, 0, backend, None)
            .unwrap();
        let rebuilt = solid(&model, part);
        near(rebuilt.volume_mm3().unwrap(), 9000.);
        assert_eq!(rebuilt.bounds().unwrap().min, [5., 6., 7.]);
        assert_eq!(rebuilt.bounds().unwrap().max, [20., 26., 37.]);
    };
    verify(GeometryBackend::Rust);
}

#[test]
fn rust_step_rejects_malformed_text() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("solid.step");
    std::fs::write(&path, b"bad STEP data").unwrap();
    assert!(read_step_file_with_backend(&path, GeometryBackend::Rust).is_err());
    std::fs::write(&path, [0xff]).unwrap();
    let invalid_text = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap_err();
    assert!(invalid_text.to_string().contains("UTF-8"));
}

#[test]
fn rust_step_rejects_inconsistent_saved_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("solid.step");
    std::fs::write(&path, rust_box_step(10)).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let mut session = Session::new(Document::new("Rust STEP").unwrap()).unwrap();
    let prepared = prepare_step_import(&session, 0, actor(), &file).unwrap();
    let source = prepared.source;
    session.commit(prepared.model.prepared).unwrap();
    let mut source = session.document().get(source).unwrap().clone();
    let EntityData::Extension { definition, .. } = &mut source.data else {
        panic!("expected an embedded STEP source");
    };
    definition.schema_version = 1;
    let refused = session
        .document()
        .edited(&[Mutation::Replace(source.clone())])
        .unwrap_err();
    assert!(refused.to_string().contains("encoding"), "{refused}");

    let EntityData::Extension { definition, .. } = &mut source.data else {
        unreachable!();
    };
    definition.schema_version = 2;
    definition.data["solids"][0]["brep"] = rust_box_step(15).into();
    let tampered = session
        .document()
        .edited(&[Mutation::Replace(source)])
        .unwrap();
    let refused = Compiler::default()
        .compile_with_backend(&tampered, 0, GeometryBackend::Rust, None)
        .err()
        .expect("geometry different from the stored signature must be rejected");
    assert!(
        refused.to_string().contains("saved solid signature"),
        "{refused}"
    );
}

const BOARD: &str = r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (general (thickness 1.6))
  (gr_line (start 0 0) (end 95 0) (layer "Edge.Cuts") (stroke (width 0.1)))
  (gr_arc (start 95 0) (mid 98.5355339 1.4644661) (end 100 5) (layer "Edge.Cuts"))
  (gr_line (start 100 5) (end 100 60) (layer "Edge.Cuts"))
  (gr_line (start 100 60) (end 0 60) (layer "Edge.Cuts"))
  (gr_line (start 0 60) (end 0 0) (layer "Edge.Cuts"))
  (gr_circle (center 50 30) (end 55 30) (layer "Edge.Cuts"))
  (gr_text "rev A" (at 10 10) (layer "F.SilkS"))
  (via (at 10 10) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu"))
  (footprint "MountingHole:MountingHole_3.2mm_M3" (layer "F.Cu") (at 5 5)
    (property "Reference" "H1" (at 0 0) (layer "F.SilkS"))
    (property "Value" "M3" (at 0 0) (layer "F.Fab"))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu")))
  (footprint "MountingHole:MountingHole_3.2mm_M3" (layer "F.Cu") (at 5 55)
    (property "Reference" "H2" (at 0 0) (layer "F.SilkS"))
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu")))
  (footprint "Package:SOIC" (layer "F.Cu") (at 30 20 90)
    (property "Reference" "U1" (at 0 0) (layer "F.SilkS"))
    (property "Value" "MCU" (at 0 0) (layer "F.Fab"))
    (fp_rect (start -5 -4) (end 5 4) (layer "F.CrtYd"))
    (pad "1" thru_hole circle (at -3 0) (size 1.5 1.5) (drill 0.8) (layers "*.Cu"))
    (model "${KIPRJMOD}/u1.step" (offset (xyz 0 0 0)) (scale (xyz 1 1 1)) (rotate (xyz 0 0 0))))
  (footprint "Connector:J" (layer "F.Cu") (at 70 40)
    (property "Reference" "J1" (at 0 0) (layer "F.SilkS"))
    (fp_line (start -3 -2) (end 3 -2) (layer "F.CrtYd"))
    (fp_line (start 3 -2) (end 3 2) (layer "F.CrtYd"))
    (fp_line (start 3 2) (end -3 2) (layer "F.CrtYd"))
    (fp_line (start -3 2) (end -3 -2) (layer "F.CrtYd"))
    (model "${MULTICAD_TEST_UNSET_DIR}/Connector.3dshapes/J.wrl"))
  (footprint "Resistor:R" (layer "B.Cu") (at 60 10)
    (property "Reference" "R1" (at 0 0) (layer "B.SilkS"))
    (fp_rect (start -1 -0.5) (end 1 0.5) (layer "B.CrtYd")))
)"#;
fn board_area() -> f64 {
    6000. - (25. - PI * 25. / 4.) - PI * 25. - 2. * PI * 1.6 * 1.6
}

mod drawings;

fn board_fixture(backend: GeometryBackend) -> (tempfile::TempDir, std::path::PathBuf, KicadImport) {
    let dir = tempfile::tempdir().unwrap();
    let footprint_file = dir.path().join("u1.step");
    let step = write_box(
        [10, 8, 3].map(|n| Rational::new(n, 1).unwrap()),
        [-5., -4., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    std::fs::write(&footprint_file, step).unwrap();
    let board_path = dir.path().join("control.kicad_pcb");
    std::fs::write(&board_path, BOARD).unwrap();
    let board_path = board_path.canonicalize().unwrap();
    let import =
        read_kicad_file_with_backend(&board_path, &KicadOptions::default(), backend).unwrap();
    assert_eq!(import.board.holes.len(), 2, "only the M3 mounting holes");
    assert_eq!(import.models.len(), 1);
    assert!(import.board.unsupported.iter().any(|u| u.contains("vias")));
    (dir, board_path, import)
}

#[test]
fn rust_kicad_board_components_and_reimport() {
    kicad_board_components_and_reimport(GeometryBackend::Rust);
}

fn kicad_board_components_and_reimport(backend: GeometryBackend) {
    let (dir, board_path, import) = board_fixture(backend);
    let footprint_file = dir.path().join("u1.step");
    let mut s = Session::new(Document::new("KiCad").unwrap()).unwrap();
    let p = prepare_kicad_import(&s, 0, actor(), &import).unwrap();
    assert_eq!(p.missing_models.len(), 1);
    assert_eq!(p.missing_models[0].0, "J1");
    let board = p.board.clone();
    let parts: std::collections::BTreeMap<_, _> = p
        .components
        .iter()
        .map(|(r, o, m)| (r.clone(), (o.clone(), *m)))
        .collect();
    assert!(parts["U1"].1.is_some() && parts["J1"].1.is_none());
    commit_with_backend(&mut s, p.model, backend);
    let m = compile_with_backend(&s, backend);
    near(
        solid(&m, board.body).volume_mm3().unwrap(),
        board_area() * 1.6,
    );
    // U1 is its STEP model, turned 90° and standing on the board top.
    let u1 = solid(&m, parts["U1"].0.body);
    near(u1.volume_mm3().unwrap(), 240.);
    let b = u1.bounds().unwrap();
    for (v, e) in b
        .min
        .iter()
        .zip([26., -25., 1.6])
        .chain(b.max.iter().zip([34., -15., 4.6]))
    {
        near(*v, e);
    }
    // J1's model is missing: a 6 × 4 courtyard envelope 5 mm high.
    let j1 = solid(&m, parts["J1"].0.body);
    near(j1.volume_mm3().unwrap(), 120.);
    near(j1.bounds().unwrap().min[1], -42.);
    // R1 is on the back, below the board.
    let r1 = solid(&m, parts["R1"].0.body).bounds().unwrap();
    near(r1.min[2], -5.);
    near(r1.max[2], 0.);

    // Reimport with U1 moved and J1 removed: Parts are kept.
    let moved = BOARD
        .replace("(at 30 20 90)", "(at 40 20 90)")
        .replace("\"Connector:J\"", "\"Connector:Gone\"")
        .replace("\"Reference\" \"J1\"", "\"Reference\" \"J9\"");
    std::fs::write(&board_path, moved).unwrap();
    let mut again =
        read_kicad_file_with_backend(&board_path, &KicadOptions::default(), backend).unwrap();
    again.components = Some(vec!["U1".into(), "R1".into()]);
    let (plan, p) = prepare_kicad_update(&s, s.revision(), actor(), board.feature, &again).unwrap();
    assert_eq!(plan.moved, vec!["U1".to_string()]);
    assert_eq!(plan.missing, vec!["J1".to_string()]);
    assert!(plan.added.is_empty());
    assert!(!plan.outline_changed && !plan.holes_changed);
    commit_with_backend(&mut s, p, backend);
    let m = compile_with_backend(&s, backend);
    near(solid(&m, parts["U1"].0.body).bounds().unwrap().min[0], 36.);
    near(solid(&m, parts["J1"].0.body).volume_mm3().unwrap(), 120.);

    // A replacement model for the missing connector.
    let file = read_step_file_with_backend(&footprint_file, backend).unwrap();
    let p = prepare_step_import(&s, s.revision(), actor(), &file).unwrap();
    let replacement = p.source;
    commit_with_backend(&mut s, p.model, backend);
    let j1 = components(s.document())
        .find(|e| {
            read_component(s.document(), e.id)
                .unwrap()
                .footprint
                .reference
                == "J1"
        })
        .unwrap()
        .id;
    let p = prepare_component_model(&s, s.revision(), actor(), j1, Some(replacement)).unwrap();
    // The replacement takes the missing model's place at J1's position.
    commit_with_backend(&mut s, p, backend);
    let m = compile_with_backend(&s, backend);
    let j1 = solid(&m, parts["J1"].0.body);
    near(j1.volume_mm3().unwrap(), 240.);
    near(j1.bounds().unwrap().min[0], 65.);
    near(j1.bounds().unwrap().min[2], 1.6);

    // A replacement for a footprint without any original model record
    // uses the footprint origin and the back-side placement.
    let r1 = parts["R1"].0.feature;
    let p = prepare_component_model(&s, s.revision(), actor(), r1, Some(replacement)).unwrap();
    commit_with_backend(&mut s, p, backend);
    let linked = compile_with_backend(&s, backend);
    let back = solid(&linked, parts["R1"].0.body);
    near(back.volume_mm3().unwrap(), 240.);
    near(back.bounds().unwrap().min[2], -3.);
    near(back.bounds().unwrap().max[2], 0.);

    // Save and reopen keep the imports.
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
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
    assert!(opened.capabilities().contains(BOARD_CAPABILITY));
    let step_capability = if backend == GeometryBackend::Rust {
        RUST_STEP_SOURCE_CAPABILITY
    } else {
        STEP_SOURCE_CAPABILITY
    };
    assert!(opened.capabilities().contains(step_capability));
    assert_eq!(&opened.document, s.document());
    std::fs::remove_file(&board_path).unwrap();
    std::fs::remove_file(&footprint_file).unwrap();
    let reopened = compile_with_backend(&Session::new(opened.document).unwrap(), backend);
    assert_eq!(
        solid(&reopened, board.body).uses_rust_geometry(),
        backend == GeometryBackend::Rust
    );
    near(
        solid(&reopened, parts["U1"].0.body).volume_mm3().unwrap(),
        240.,
    );
    near(
        solid(&reopened, board.body).volume_mm3().unwrap(),
        board_area() * 1.6,
    );
}

#[test]
fn malformed_boards_are_refused_with_reasons() {
    assert!(
        kicad::read_board("(not_a_board)", 2.)
            .unwrap_err()
            .contains("Not a KiCad board")
    );
    let open = r#"(kicad_pcb (gr_line (start 0 0) (end 10 0) (layer "Edge.Cuts")))"#;
    assert!(
        kicad::read_board(open, 2.)
            .unwrap_err()
            .contains("not closed")
    );
    let none = r#"(kicad_pcb (general (thickness 1.6)))"#;
    assert!(
        kicad::read_board(none, 2.)
            .unwrap_err()
            .contains("no closed")
    );
}

#[test]
fn rust_kicad_mounting_holes_transfer_into_a_panel() {
    board_mounting_holes_transfer_into_a_mounting_panel(GeometryBackend::Rust);
}

fn board_mounting_holes_transfer_into_a_mounting_panel(backend: GeometryBackend) {
    let dir = tempfile::tempdir().unwrap();
    let board_path = dir.path().join("control.kicad_pcb");
    std::fs::write(&board_path, BOARD).unwrap();
    let import = read_kicad_file_with_backend(
        &board_path,
        &KicadOptions {
            components: Some(vec!["J1".into()]),
            ..Default::default()
        },
        backend,
    )
    .unwrap();
    let mut s = Session::new(Document::new("Mounting").unwrap()).unwrap();
    let p = prepare_kicad_import(&s, 0, actor(), &import).unwrap();
    let board = p.board.clone();
    let j1 = p.components[0].1.clone();
    commit_with_backend(&mut s, p.model, backend);
    let plate = PrimitiveRequest::new(
        "Mounting plate",
        PrimitiveParameters::Box {
            size: [120., 80., 3.].map(length),
            frame: PrimitiveFrame {
                origin: [-10., -70., 0.].map(length),
                ..Default::default()
            },
        },
    );
    let p = prepare_primitive(&s, s.revision(), actor(), &plate).unwrap();
    commit_with_backend(&mut s, p, backend);
    let mut members = vec![];
    for (body, z) in [(board.body, 10.), (plate.body, 0.), (j1.body, 10.)] {
        let member = ComponentPlacementRequest::new(
            body,
            NumericTransform {
                translation: [length(0.), length(0.), length(z)],
                ..Default::default()
            },
        );
        s.commit(
            prepare_place_component(&s, s.revision(), actor(), &member)
                .unwrap()
                .prepared,
        )
        .unwrap();
        members.push(member);
    }
    let assembly = AssemblyRequest::new(
        "Board on plate",
        members.iter().map(|m| m.instance).collect(),
        vec![board.body, plate.body, j1.body],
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
    let m = compile_with_backend(&s, backend);
    let source = top(&m, board.feature, board.body, 1.6);
    let mut request = TransferRequest::new(
        "Board standoffs",
        TransferSource {
            component: board.body,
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
    let face = top(&m, plate.feature, plate.feature, 3.);
    request.targets.push(TransferTarget::new(
        BodyInput {
            body: plate.body,
            producer: plate.feature,
        },
        OccurrencePath {
            root: outer.instance,
            members: vec![members[1].instance],
        },
        face.intent.id,
        TransferTargetParameters::default(),
    ));
    request.references.push(face);
    let p = prepare_transfer(&s, s.revision(), actor(), &request).unwrap();
    commit_with_backend(&mut s, p, backend);
    let m = compile_with_backend(&s, backend);
    // The board's 50 mm-diameter cutout is also a hole in its top face, so it
    // transfers with the two M3 holes.
    let removed = (PI * 1.6 * 1.6 * 2. + PI * 25.) * 3.;
    near(
        solid(&m, plate.body).volume_mm3().unwrap(),
        120. * 80. * 3. - removed,
    );

    // The connector's envelope outline cuts a 6 × 4 mm opening for it.
    let source = top(&m, j1.feature, j1.body, 6.6);
    let mut request = TransferRequest::new(
        "Connector opening",
        TransferSource {
            component: j1.body,
            path: OccurrencePath {
                root: outer.instance,
                members: vec![members[2].instance],
            },
            selection: TransferSelection::FaceBoundary {
                face: source.intent.id,
            },
        },
    );
    request.references.push(source);
    let head = transfer_head(&m, plate.body);
    let face = top(&m, head, head, 3.);
    request.targets.push(TransferTarget::new(
        BodyInput {
            body: plate.body,
            producer: transfer_head(&m, plate.body),
        },
        OccurrencePath {
            root: outer.instance,
            members: vec![members[1].instance],
        },
        face.intent.id,
        TransferTargetParameters::default(),
    ));
    request.references.push(face);
    let p = prepare_transfer(&s, s.revision(), actor(), &request).unwrap();
    commit_with_backend(&mut s, p, backend);
    let m = compile_with_backend(&s, backend);
    near(
        solid(&m, plate.body).volume_mm3().unwrap(),
        120. * 80. * 3. - removed - 6. * 4. * 3.,
    );
}

/// A Rust STEP file over the 8 MiB stored-source budget (and within the 64 MiB
/// read cap) is kept in the versioned compact form; approved 2026-11-26.
#[test]
fn compact_rust_step_source_saves_reopens_migrates_and_keeps_the_stored_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.step");
    let padded = |x: i64| {
        let text = rust_box_step(x);
        let at = text.find("ENDSEC;\nEND-ISO").unwrap();
        let mut large = text.clone();
        large.insert_str(at, &format!("/* {} */\n", "x".repeat(9 * 1024 * 1024)));
        large
    };
    let original = padded(10);
    assert!(original.len() > MAX_STEP_BREP_BYTES);
    std::fs::write(&path, &original).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    assert_eq!(file.encoding, StepEncoding::RustStepCompact);
    assert!(file.solids[0].1.len() <= MAX_STEP_BREP_BYTES);
    assert_eq!(
        compact::expand_step_text(&file.solids[0].1).unwrap(),
        original
    );
    let mut session = Session::new(Document::new("Compact STEP").unwrap()).unwrap();
    let prepared = prepare_step_import(&session, 0, actor(), &file).unwrap();
    let source = prepared.source;
    let part = prepared.model.outputs[0].body;
    session.commit(prepared.model.prepared).unwrap();
    std::fs::remove_file(&path).unwrap();
    let save = |session: &Session| {
        let mut bytes = Vec::new();
        project_file::write(
            &ProjectFile::new(session.document().clone()).unwrap(),
            &mut bytes,
            Default::default(),
        )
        .unwrap();
        bytes
    };
    let bytes = save(&session);
    // Older readers refuse the new versioned source schema.
    let mut supported = project_file::supported_capabilities();
    assert!(supported.remove(RUST_STEP_COMPACT_SOURCE_CAPABILITY));
    assert!(
        project_file::read(&mut bytes.as_slice(), Default::default(), &supported)
            .expect_err("older readers must reject the compact source schema")
            .contains(RUST_STEP_COMPACT_SOURCE_CAPABILITY)
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(&opened.document, session.document());
    assert!(
        opened
            .capabilities()
            .contains(RUST_STEP_COMPACT_SOURCE_CAPABILITY)
    );
    let saved = read_step_source(&opened.document, source).unwrap();
    assert_eq!(saved.encoding, StepEncoding::RustStepCompact);
    assert_eq!(
        compact::expand_step_text(&saved.solids[0].brep).unwrap(),
        original
    );
    let rebuild = |document: &Document| {
        let model = Compiler::default()
            .compile_with_backend(document, 0, GeometryBackend::Rust, None)
            .unwrap();
        solid(&model, part).volume_mm3().unwrap()
    };
    near(rebuild(&opened.document), 6000.);
    // Migration both ways: a plain reimport replaces the compact text, and a
    // large reimport compacts a plain source; the Part is kept each time.
    let mut session = Session::new(opened.document.clone()).unwrap();
    let plain = rust_box_step(15);
    std::fs::write(&path, &plain).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    assert_eq!(file.encoding, StepEncoding::RustStep);
    let (plan, prepared) =
        prepare_step_update(&session, session.revision(), actor(), source, &file).unwrap();
    assert_eq!(plan.matched, vec![("solid-1".into(), 0, true)]);
    session.commit(prepared.model.prepared).unwrap();
    let saved = read_step_source(session.document(), source).unwrap();
    assert_eq!(saved.encoding, StepEncoding::RustStep);
    assert_eq!(saved.solids[0].brep, plain);
    near(rebuild(session.document()), 9000.);
    let large = padded(15);
    std::fs::write(&path, &large).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let (plan, prepared) =
        prepare_step_update(&session, session.revision(), actor(), source, &file).unwrap();
    assert_eq!(plan.matched, vec![("solid-1".into(), 0, true)]);
    session.commit(prepared.model.prepared).unwrap();
    let saved = read_step_source(session.document(), source).unwrap();
    assert_eq!(saved.encoding, StepEncoding::RustStepCompact);
    assert_eq!(
        compact::expand_step_text(&saved.solids[0].brep).unwrap(),
        large
    );
    let reopened = project_file::read(
        &mut save(&session).as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    near(rebuild(&reopened.document), 9000.);
    // The stored budget still refuses an oversize compact source, and the
    // compact encoding needs its versioned form.
    let mut oversize = saved.clone();
    oversize.solids[0].brep = format!(
        "{}{}",
        compact::COMPACT_STEP_PREFIX,
        "A".repeat(MAX_STEP_BREP_BYTES)
    );
    assert!(oversize.validate().is_err());
    let mut unversioned = saved.clone();
    unversioned.solids[0].brep = large.clone();
    assert!(unversioned.validate().is_err());
}

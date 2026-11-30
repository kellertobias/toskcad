//! STEP surface bodies: mixed and surface-only files import every sheet as
//! a reference body beside the Parts, compile from the saved text alone,
//! survive save/reopen and reimport, and keep geometry-derived names.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityData, EntityId, Mutation},
    model::imports::*,
    project_file::{self, ProjectFile},
    references::TopologyKind,
};
use multicad_kernel::{GeometryPolicy, RigidTransform, Solid, Surface, step_model_text};
use multicad_model::{
    Compiler, GeometryBackend, Model,
    imports::{read_step_file_with_backend, surface_signature},
};
use std::f64::consts::PI;

const FRUSTUM: &str =
    include_str!("../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

/// An open cylinder, radius 2 and 5 tall about z.
const TUBE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('tube','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(2.,0.,0.));
#2=CARTESIAN_POINT('',(2.,0.,5.));
#3=VERTEX_POINT('',#1);
#4=VERTEX_POINT('',#2);
#5=CARTESIAN_POINT('',(0.,0.,0.));
#6=CARTESIAN_POINT('',(0.,0.,5.));
#7=DIRECTION('',(0.,0.,1.));
#8=DIRECTION('',(1.,0.,0.));
#9=AXIS2_PLACEMENT_3D('',#5,#7,#8);
#10=AXIS2_PLACEMENT_3D('',#6,#7,#8);
#11=CIRCLE('',#9,2.);
#12=CIRCLE('',#10,2.);
#13=EDGE_CURVE('',#3,#3,#11,.T.);
#14=EDGE_CURVE('',#4,#4,#12,.T.);
#15=VECTOR('',#7,1.);
#16=LINE('',#1,#15);
#17=EDGE_CURVE('',#3,#4,#16,.T.);
#18=CYLINDRICAL_SURFACE('',#9,2.);
#20=ORIENTED_EDGE('',*,*,#13,.T.);
#21=ORIENTED_EDGE('',*,*,#17,.T.);
#22=ORIENTED_EDGE('',*,*,#14,.F.);
#23=ORIENTED_EDGE('',*,*,#17,.F.);
#24=EDGE_LOOP('',(#20,#21,#22,#23));
#25=FACE_BOUND('',#24,.T.);
#26=ADVANCED_FACE('',(#25),#18,.T.);
#27=OPEN_SHELL('',(#26));
#28=SHELL_BASED_SURFACE_MODEL('',(#27));
#29=SHAPE_REPRESENTATION('',(#28),#30);
#30=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#34))GLOBAL_UNIT_ASSIGNED_CONTEXT((#31,#32,#33))REPRESENTATION_CONTEXT('',''));
#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#32=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#33=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#34=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#31,'','');
ENDSEC;
END-ISO-10303-21;
";

fn actor() -> Actor {
    Actor::local(Channel::Ui)
}

fn policy() -> GeometryPolicy {
    GeometryPolicy::default()
}

fn tube(shift_mm: f64) -> Surface {
    Surface::import_rust_step_surfaces(TUBE, EntityId::new(), policy())
        .unwrap()
        .remove(0)
        .transformed(RigidTransform {
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation_mm: [shift_mm, 0., 0.],
        })
        .unwrap()
}

fn frustum() -> Solid {
    Solid::import_rust_step(FRUSTUM, EntityId::new(), policy()).unwrap()
}

fn compile(session: &Session) -> Model {
    Compiler::default()
        .compile_with_backend(
            session.document(),
            session.revision(),
            GeometryBackend::Rust,
            None,
        )
        .unwrap()
}

fn import(session: &mut Session, path: &std::path::Path) -> StepImportPrepared {
    let file = read_step_file_with_backend(path, GeometryBackend::Rust).unwrap();
    let prepared = prepare_step_import(session, session.revision(), actor(), &file).unwrap();
    let copy = prepared.clone();
    session.commit(prepared.model.prepared).unwrap();
    copy
}

fn reopen(session: &Session) -> Session {
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let mut supported = project_file::supported_capabilities();
    assert!(supported.remove(STEP_SURFACE_CAPABILITY));
    assert!(
        project_file::read(&mut bytes.as_slice(), Default::default(), &supported)
            .expect_err("older readers must reject surface bodies")
            .contains(STEP_SURFACE_CAPABILITY)
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert!(opened.capabilities().contains(STEP_SURFACE_CAPABILITY));
    Session::new(opened.document).unwrap()
}

fn names(model: &Model, surface: EntityId) -> Vec<String> {
    model.snapshot().surface_shapes[&surface]
        .topology
        .elements
        .iter()
        .filter(|e| e.key.kind == TopologyKind::Face)
        .flat_map(|e| e.origins.iter().map(|o| format!("{}:{}", o.source, o.role)))
        .collect()
}

#[test]
fn mixed_files_import_solids_as_parts_and_sheets_as_surface_bodies() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.step");
    std::fs::write(
        &path,
        step_model_text(&[&frustum()], &[&tube(10.), &tube(20.)]).unwrap(),
    )
    .unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    assert_eq!((file.solids.len(), file.surfaces.len()), (1, 2));
    assert!(file.surface_text.is_none());
    let mut session = Session::new(Document::new("Surfaces").unwrap()).unwrap();
    let prepared = import(&mut session, &path);
    assert_eq!(prepared.model.outputs.len(), 1);
    assert_eq!(prepared.surfaces.len(), 2);
    let part = prepared.model.outputs[0].body;
    let document = session.document();
    // Surface bodies are not Parts.
    for &surface in &prepared.surfaces {
        assert!(matches!(
            document.get(surface).unwrap().data,
            EntityData::Extension { .. }
        ));
        assert_eq!(
            read_step_surface(document, surface).unwrap().source,
            prepared.source
        );
    }
    let model = compile(&session);
    let snapshot = model.snapshot();
    assert_eq!(snapshot.bodies.len(), 1);
    assert!(snapshot.bodies.contains_key(&part));
    let volume = frustum().volume_mm3().unwrap();
    let solid = model.solid(part).unwrap();
    assert!((solid.volume_mm3().unwrap() - volume).abs() <= 1e-9 * volume);
    assert_eq!(snapshot.surface_shapes.len(), 2);
    for (&surface, shift) in prepared.surfaces.iter().zip([10., 20.]) {
        assert!(!snapshot.shapes.contains_key(&surface));
        assert!(!snapshot.bodies.contains_key(&surface));
        let shape = &snapshot.surface_shapes[&surface];
        assert_eq!(shape.source, prepared.source);
        assert!((shape.area_mm2 - 20. * PI).abs() <= 1e-6 * 20. * PI);
        assert!((shape.bounds.min[0] - (shift - 2.)).abs() <= 1e-6);
        assert!(!shape.mesh.indices.is_empty() && !shape.edges.is_empty());
        assert_eq!(shape.border_edges.len(), 2);
        assert!(model.surface(surface).is_some());
        // Names come from the body and the sheet's geometry.
        assert!(names(&model, surface)[0].starts_with(&surface.to_string()));
    }
}

#[test]
fn surface_only_files_import_surfaces_and_no_part() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.step");
    std::fs::write(&path, TUBE).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    assert!(file.solids.is_empty() && file.surfaces.len() == 1);
    assert!(file.surface_text.is_some());
    let mut session = Session::new(Document::new("Surfaces").unwrap()).unwrap();
    let prepared = import(&mut session, &path);
    assert!(prepared.model.outputs.is_empty());
    let source = read_step_source(session.document(), prepared.source).unwrap();
    assert!(source.solids.is_empty() && source.surfaces.len() == 1);
    let model = compile(&session);
    assert!(model.snapshot().bodies.is_empty());
    assert_eq!(model.snapshot().surface_shapes.len(), 1);
}

#[test]
fn saved_surfaces_reopen_without_their_file_and_keep_their_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.step");
    std::fs::write(
        &path,
        step_model_text(&[&frustum()], &[&tube(10.)]).unwrap(),
    )
    .unwrap();
    let mut session = Session::new(Document::new("Surfaces").unwrap()).unwrap();
    let prepared = import(&mut session, &path);
    let surface = prepared.surfaces[0];
    let before = compile(&session);
    std::fs::remove_file(&path).unwrap();
    let opened = reopen(&session);
    assert_eq!(opened.document(), session.document());
    let after = compile(&opened);
    assert_eq!(names(&before, surface), names(&after, surface));
    let (a, b) = (
        &before.snapshot().surface_shapes[&surface],
        &after.snapshot().surface_shapes[&surface],
    );
    assert_eq!(a.area_mm2, b.area_mm2);
    assert_eq!(a.bounds, b.bounds);
    assert_eq!(a.mesh.indices, b.mesh.indices);
    // The source schema records surfaces.
    let source = session.document().get(prepared.source).unwrap();
    let EntityData::Extension { definition, .. } = &source.data else {
        panic!()
    };
    assert_eq!(definition.schema_version, 4);
}

#[test]
fn reimport_matches_surfaces_by_shape_keeps_missing_ones_and_adds_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mixed.step");
    let write = |surfaces: &[&Surface]| {
        std::fs::write(&path, step_model_text(&[&frustum()], surfaces).unwrap()).unwrap();
    };
    let (a, b, c) = (tube(10.), tube(20.), tube(30.));
    write(&[&a, &b]);
    let mut session = Session::new(Document::new("Surfaces").unwrap()).unwrap();
    let prepared = import(&mut session, &path);
    let [first, second] = prepared.surfaces[..] else {
        panic!()
    };
    let named = names(&compile(&session), first);
    // Reordered sheets with a third added: both keep their bodies and
    // names, the new one gets a body of its own.
    write(&[&c, &b, &a]);
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let (plan, update) = prepare_step_update(
        &session,
        session.revision(),
        actor(),
        prepared.source,
        &file,
    )
    .unwrap();
    assert_eq!(plan.matched_surfaces.len(), 2);
    assert_eq!(plan.added_surfaces, vec![0]);
    assert!(plan.missing_surfaces.is_empty());
    assert_eq!(update.surfaces.len(), 3);
    session.commit(update.model.prepared).unwrap();
    let model = compile(&session);
    assert_eq!(model.snapshot().surface_shapes.len(), 3);
    assert_eq!(names(&model, first), named);
    assert!((model.snapshot().surface_shapes[&second].bounds.min[0] - 18.).abs() <= 1e-6);
    // A file without the first sheet keeps it, missing, from its old text.
    write(&[&b, &c]);
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let (plan, update) = prepare_step_update(
        &session,
        session.revision(),
        actor(),
        prepared.source,
        &file,
    )
    .unwrap();
    assert_eq!(plan.missing_surfaces.len(), 1);
    session.commit(update.model.prepared).unwrap();
    let source = read_step_source(session.document(), prepared.source).unwrap();
    let missing: Vec<_> = source.surfaces.iter().filter(|s| s.missing).collect();
    assert_eq!(missing.len(), 1);
    assert!(missing[0].retained_text.is_some());
    let model = compile(&reopen(&session));
    assert_eq!(model.snapshot().surface_shapes.len(), 3);
    assert_eq!(names(&model, first), named);
    assert!((model.snapshot().surface_shapes[&first].bounds.min[0] - 8.).abs() <= 1e-6);
}

#[test]
fn a_saved_signature_that_no_sheet_matches_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tube.step");
    std::fs::write(&path, TUBE).unwrap();
    let mut session = Session::new(Document::new("Surfaces").unwrap()).unwrap();
    let prepared = import(&mut session, &path);
    let mut source = read_step_source(session.document(), prepared.source).unwrap();
    source.surfaces[0].signature.area_mm2 *= 1.01;
    let mut entity = session.document().get(prepared.source).unwrap().clone();
    let EntityData::Extension { definition, .. } = &mut entity.data else {
        panic!()
    };
    definition.data = serde_json::to_value(&source).unwrap();
    let edited = session
        .prepare(multicad_core::commands::Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Tamper".into(),
            edits: vec![Mutation::Replace(entity)],
        })
        .unwrap();
    session.commit(edited).unwrap();
    let error = Compiler::default()
        .compile_with_backend(
            session.document(),
            session.revision(),
            GeometryBackend::Rust,
            None,
        )
        .err()
        .expect("a tampered signature does not compile");
    assert!(error.to_string().contains("saved signature"), "{error}");
    // The imported signature itself is the kernel's area and bounds.
    let surface = Surface::import_rust_step_surfaces(TUBE, EntityId::new(), policy()).unwrap();
    let signature = surface_signature(&surface[0]);
    let saved = read_step_source(session.document(), prepared.source).unwrap();
    assert!(!signature.same_shape(&saved.surfaces[0].signature));
}

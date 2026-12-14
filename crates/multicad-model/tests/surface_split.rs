//! CAD-366: a typed surface cut of a solid with an imported surface body.
//! The kept sides are separate Parts with persistent identities, the target
//! is consumed and the surface stays a reusable reference body. The cut
//! follows edits of the target and of the surface's geometry, survives
//! undo, redo, save and reopen, refuses failing cutters without changing
//! the document, and its pieces export to STEP that an independent reader
//! accepts as closed solids of the same volume.
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, EntityData, EntityId, Mutation},
    model::{
        self, BodyInput, PrimitiveFrame, PrimitiveParameters, PrimitiveRequest, SurfaceSide,
        SurfaceSplitKeep, SurfaceSplitRequest,
        imports::{StepSource, read_step_source},
        length,
    },
    project_file::{self, ProjectFile},
};
use multicad_kernel::surface_fixtures::{cylinder_sheet_step, planar_sheet_step};
use multicad_model::{
    Compiler, GeometryBackend, Model, ModelError, imports::read_step_file_with_backend,
};
use std::f64::consts::PI;

const BOX: f64 = 40. * 30. * 20.;

fn actor() -> Actor {
    Actor::local(Channel::Mcp)
}

fn compile(session: &Session) -> Result<Model, ModelError> {
    Compiler::default().compile_with_backend(
        session.document(),
        session.revision(),
        GeometryBackend::Rust,
        None,
    )
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.),
        "{actual} != {expected}"
    );
}

struct Fixture {
    session: Session,
    target: BodyInput,
    surfaces: Vec<EntityId>,
    source: EntityId,
    _dir: tempfile::TempDir,
}

/// The level square `[-10, 50] x [-10, 40]` at height `z`, normal +z.
fn level(z: f64) -> String {
    planar_sheet_step(&[
        [-10., -10., z],
        [50., -10., z],
        [50., 40., z],
        [-10., 40., z],
    ])
    .unwrap()
}

/// A quarter-turn patch of radius 25 about the box's corner edge.
fn arc() -> String {
    cylinder_sheet_step(
        [0., 0., 0.],
        [0., 0., 1.],
        [1., 0., 0.],
        25.,
        Some([-10f64.to_radians(), 100f64.to_radians()]),
        [-5., 25.],
        true,
    )
    .unwrap()
}

/// A 40 x 30 x 20 box Part and the surface bodies of `step`.
fn fixture(step: &str) -> Fixture {
    let mut session = Session::new(Document::new("Surface cut").unwrap()).unwrap();
    let request = PrimitiveRequest::new(
        "Stock",
        PrimitiveParameters::Box {
            size: [40., 30., 20.].map(length),
            frame: PrimitiveFrame::default(),
        },
    );
    let prepared =
        model::prepare_primitive(&session, session.revision(), actor(), &request).unwrap();
    session.commit(prepared.prepared).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cutter.step");
    std::fs::write(&path, step).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let imported =
        model::imports::prepare_step_import(&session, session.revision(), actor(), &file).unwrap();
    session.commit(imported.model.prepared).unwrap();
    Fixture {
        session,
        target: BodyInput {
            body: request.body,
            producer: request.feature,
        },
        surfaces: imported.surfaces,
        source: imported.source,
        _dir: dir,
    }
}

fn cut(f: &mut Fixture, keep: SurfaceSplitKeep) -> SurfaceSplitRequest {
    let request = SurfaceSplitRequest::new(f.target.clone(), f.surfaces[0], keep);
    let prepared =
        model::prepare_surface_split(&f.session, f.session.revision(), actor(), &request).unwrap();
    assert_eq!(prepared.outputs.len(), keep.sides().len());
    f.session.commit(prepared.prepared).unwrap();
    request
}

fn volume(model: &Model, body: EntityId) -> f64 {
    model.solid(body).unwrap().volume_mm3().unwrap()
}

fn output(request: &SurfaceSplitRequest, side: SurfaceSide) -> EntityId {
    request
        .outputs
        .iter()
        .find(|o| o.side == side)
        .unwrap()
        .body
}

/// The exported pieces read back by the Rust STEP reader as closed solids
/// with the evaluated volumes.
fn exports(model: &Model, bodies: &[EntityId]) {
    let text = model.step_with_surfaces(bodies, &[]).unwrap();
    let read =
        multicad_kernel::rust_kernel::step_read::brep::read_solids(&text, 1e-7, None).unwrap();
    assert_eq!(read.len(), bodies.len());
    let mut expected: Vec<f64> = bodies.iter().map(|b| volume(model, *b)).collect();
    let mut actual: Vec<f64> = read.iter().map(|s| s.volume_mm3()).collect();
    expected.sort_by(f64::total_cmp);
    actual.sort_by(f64::total_cmp);
    for (a, e) in actual.into_iter().zip(expected) {
        assert!((a - e).abs() <= 1e-7 * e, "{a} != {e}");
    }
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
    assert!(supported.remove(model::SURFACE_SPLIT_CAPABILITY));
    assert!(
        project_file::read(&mut bytes.as_slice(), Default::default(), &supported)
            .expect_err("older readers must reject surface cuts")
            .contains(model::SURFACE_SPLIT_CAPABILITY)
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    Session::new(opened.document).unwrap()
}

#[test]
fn a_planar_surface_splits_the_box_into_two_parts() {
    let mut f = fixture(&level(8.));
    let request = cut(&mut f, SurfaceSplitKeep::Both);
    let (front, back) = (
        output(&request, SurfaceSide::Front),
        output(&request, SurfaceSide::Back),
    );
    let model = compile(&f.session).unwrap();
    let bodies = &model.snapshot().bodies;
    // The target is consumed; both sides are independent Parts.
    assert!(!bodies.contains_key(&f.target.body));
    assert!(bodies.contains_key(&front) && bodies.contains_key(&back));
    near(volume(&model, front), 40. * 30. * 12.);
    near(volume(&model, back), 40. * 30. * 8.);
    near(volume(&model, front) + volume(&model, back), BOX);
    // The surface stays a reusable reference body.
    assert!(model.snapshot().surface_shapes.contains_key(&f.surfaces[0]));
    exports(&model, &[front, back]);
    // Undo removes both sides at once and restores the target.
    let revision = f.session.revision();
    f.session.undo(revision, actor()).unwrap();
    let undone = compile(&f.session).unwrap();
    assert!(undone.snapshot().bodies.contains_key(&f.target.body));
    assert!(f.session.document().get(front).is_none());
    let revision = f.session.revision();
    f.session.redo(revision, actor()).unwrap();
    let redone = compile(&f.session).unwrap();
    near(volume(&redone, front), 40. * 30. * 12.);
    // Save and reopen keep the inputs, the choice and both identities.
    let reopened = reopen(&f.session);
    let source =
        model::read_surface_split(reopened.document(), request.outputs[0].feature).unwrap();
    assert_eq!(source.cutter, f.surfaces[0]);
    assert_eq!(source.keep, SurfaceSplitKeep::Both);
    let model = compile(&reopened).unwrap();
    near(volume(&model, back), 40. * 30. * 8.);
}

#[test]
fn a_curved_surface_cuts_along_its_curvature_and_one_side_can_be_kept() {
    let mut f = fixture(&arc());
    let request = cut(&mut f, SurfaceSplitKeep::Back);
    assert_eq!(request.outputs.len(), 1);
    let back = output(&request, SurfaceSide::Back);
    let model = compile(&f.session).unwrap();
    let quarter = PI * 625. / 4. * 20.;
    near(volume(&model, back), quarter);
    assert!(!model.snapshot().bodies.contains_key(&f.target.body));
    assert_eq!(model.snapshot().bodies.len(), 1);
    exports(&model, &[back]);
    // Keeping both conserves the volume with no kerf.
    let mut both = fixture(&arc());
    let request = cut(&mut both, SurfaceSplitKeep::Both);
    let model = compile(&both.session).unwrap();
    let total: f64 = request.outputs.iter().map(|o| volume(&model, o.body)).sum();
    assert!((total - BOX).abs() <= 1e-8 * BOX, "{total}");
}

#[test]
fn editing_the_target_or_the_surface_rebuilds_the_same_parts() {
    let mut f = fixture(&level(8.));
    let request = cut(&mut f, SurfaceSplitKeep::Both);
    let (front, back) = (
        output(&request, SurfaceSide::Front),
        output(&request, SurfaceSide::Back),
    );
    // A taller box: the front grows, the identities stay.
    let prepared = model::prepare_primitive_edit(
        &f.session,
        f.session.revision(),
        actor(),
        f.target.producer,
        &PrimitiveParameters::Box {
            size: [40., 30., 26.].map(length),
            frame: PrimitiveFrame::default(),
        },
    )
    .unwrap();
    f.session.commit(prepared.prepared).unwrap();
    let model = compile(&f.session).unwrap();
    near(volume(&model, front), 40. * 30. * 18.);
    near(volume(&model, back), 40. * 30. * 8.);
    // Move the surface: its source now holds the sheet at height 5.
    let mut source: StepSource = read_step_source(f.session.document(), f.source).unwrap();
    let moved = level(5.);
    let surface = multicad_kernel::Surface::import_rust_step_surfaces(
        &moved,
        EntityId::new(),
        multicad_kernel::GeometryPolicy::default(),
    )
    .unwrap()
    .remove(0);
    source.surface_text = Some(moved);
    source.surfaces[0].signature = multicad_model::imports::surface_signature(&surface);
    let mut entity = f.session.document().get(f.source).unwrap().clone();
    let EntityData::Extension { definition, .. } = &mut entity.data else {
        unreachable!()
    };
    definition.data = serde_json::to_value(&source).unwrap();
    f.session
        .apply(Request {
            expected_revision: f.session.revision(),
            actor: actor(),
            label: "Move surface".into(),
            edits: vec![Mutation::Replace(entity)],
        })
        .unwrap();
    let model = compile(&f.session).unwrap();
    near(volume(&model, front), 40. * 30. * 21.);
    near(volume(&model, back), 40. * 30. * 5.);
}

#[test]
fn a_failing_cut_reports_why_and_another_surface_repairs_it() {
    // The surface sheet at 30 misses the box; one at 8 crosses it.
    let dir = tempfile::tempdir().unwrap();
    let mut f = fixture(&level(30.));
    let path = dir.path().join("second.step");
    std::fs::write(&path, level(8.)).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let second =
        model::imports::prepare_step_import(&f.session, f.session.revision(), actor(), &file)
            .unwrap();
    f.session.commit(second.model.prepared).unwrap();
    let request = cut(&mut f, SurfaceSplitKeep::Both);
    let Err(failure) = compile(&f.session) else {
        panic!("a missing surface must not cut");
    };
    assert!(failure.message.contains("[nonintersecting]"), "{failure}");
    assert!(
        request
            .outputs
            .iter()
            .any(|o| failure.entity == Some(o.feature)),
        "{failure:?}"
    );
    // The repair points every kept side at the other surface.
    let prepared = model::prepare_surface_split_cutter(
        &f.session,
        f.session.revision(),
        actor(),
        request.outputs[0].feature,
        second.surfaces[0],
    )
    .unwrap();
    assert_eq!(prepared.outputs.len(), 2);
    f.session.commit(prepared.prepared).unwrap();
    let model = compile(&f.session).unwrap();
    near(
        volume(&model, output(&request, SurfaceSide::Back)),
        40. * 30. * 8.,
    );
}

#[test]
fn requests_are_checked_before_any_change() {
    let f = fixture(&level(8.));
    let revision = f.session.revision();
    let mut bad = SurfaceSplitRequest::new(f.target.clone(), f.surfaces[0], SurfaceSplitKeep::Both);
    bad.outputs.pop();
    assert!(model::prepare_surface_split(&f.session, revision, actor(), &bad).is_err());
    // A Part is not a surface body.
    let not_surface =
        SurfaceSplitRequest::new(f.target.clone(), f.target.body, SurfaceSplitKeep::Front);
    let error =
        model::prepare_surface_split(&f.session, revision, actor(), &not_surface).unwrap_err();
    assert!(error.message.contains("surface body"), "{error:?}");
    let stale = SurfaceSplitRequest::new(f.target.clone(), f.surfaces[0], SurfaceSplitKeep::Front);
    assert!(model::prepare_surface_split(&f.session, revision + 1, actor(), &stale).is_err());
    assert_eq!(f.session.revision(), revision);
}

#[test]
fn patch_rim_is_an_inspectable_sheet_and_cannot_join_a_second_opening() {
    let step = cylinder_sheet_step(
        [0.; 3],
        [0., 0., 1.],
        [1., 0., 0.],
        5.,
        None,
        [0., 12.],
        true,
    )
    .unwrap();
    let mut f = fixture(&step);
    let surface = f.surfaces[0];
    let model = compile(&f.session).unwrap();
    let shape = &model.snapshot().surface_shapes[&surface];
    let seed = shape
        .topology
        .elements
        .iter()
        .find(|e| {
            e.key.kind == multicad_core::references::TopologyKind::Edge
                && shape.border_edges.contains(&e.key.ordinal)
        })
        .unwrap();
    let edge = seed
        .origins
        .difference(&seed.boundary)
        .next()
        .unwrap()
        .role
        .clone();
    let id = EntityId::new();
    let patch = model::PatchDefinition {
        surface,
        edge,
        continuity: model::Continuity::G0,
        body: None,
    };
    let original = f.session.document().clone();
    for (continuity, body) in [
        (model::Continuity::G2, None),
        (model::Continuity::G0, Some(EntityId::new())),
    ] {
        let invalid = model::PatchDefinition {
            body,
            continuity,
            ..patch.clone()
        };
        let prepared =
            model::prepare_patch(&f.session, f.session.revision(), actor(), id, &invalid).unwrap();
        assert!(
            Compiler::default()
                .compile(prepared.prepared.document(), f.session.revision())
                .is_err()
        );
        assert_eq!(f.session.document(), &original);
    }
    let prepared =
        model::prepare_patch(&f.session, f.session.revision(), actor(), id, &patch).unwrap();
    f.session.commit(prepared.prepared).unwrap();
    near(
        compile(&f.session).unwrap().surface(id).unwrap().area_mm2(),
        25. * PI,
    );
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(f.session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let saved = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let reopened = Session::new(saved.project.document).unwrap();
    assert_eq!(model::read_patch(reopened.document(), id).unwrap(), patch);
    near(
        compile(&reopened).unwrap().surface(id).unwrap().area_mm2(),
        25. * PI,
    );
}

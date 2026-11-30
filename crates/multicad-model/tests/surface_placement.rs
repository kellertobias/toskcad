//! CAD-454: surface bodies move and rotate rigidly. The placement is stored
//! on the surface body and applied to its exact sheet, so surface cuts
//! rebuild from the placed geometry with the same Part IDs or report why
//! they cannot, and reports and STEP export show the placed surface.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    model::{
        self, BodyInput, NumericTransform, PlacementBatchRequest, PrimitiveFrame,
        PrimitiveParameters, PrimitiveRequest, SurfaceSide, SurfaceSplitKeep, SurfaceSplitRequest,
        angle, imports::SurfaceMoveRequest, length,
    },
    project_file::{self, ProjectFile},
};
use multicad_kernel::{GeometryPolicy, Surface, surface_fixtures::planar_sheet_step};
use multicad_model::{
    Compiler, GeometryBackend, Model, ModelError, imports::read_step_file_with_backend,
};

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
    surface: EntityId,
    cut: SurfaceSplitRequest,
    _dir: tempfile::TempDir,
}

/// A 40 x 30 x 20 box cut by the level square [-10, 50] x [-10, 40] at 8.
fn fixture() -> Fixture {
    let mut session = Session::new(Document::new("Surface placement").unwrap()).unwrap();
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
    let path = dir.path().join("sheet.step");
    std::fs::write(
        &path,
        planar_sheet_step(&[
            [-10., -10., 8.],
            [50., -10., 8.],
            [50., 40., 8.],
            [-10., 40., 8.],
        ])
        .unwrap(),
    )
    .unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let imported =
        model::imports::prepare_step_import(&session, session.revision(), actor(), &file).unwrap();
    session.commit(imported.model.prepared).unwrap();
    let surface = imported.surfaces[0];
    let cut = SurfaceSplitRequest::new(
        BodyInput {
            body: request.body,
            producer: request.feature,
        },
        surface,
        SurfaceSplitKeep::Both,
    );
    let prepared =
        model::prepare_surface_split(&session, session.revision(), actor(), &cut).unwrap();
    session.commit(prepared.prepared).unwrap();
    Fixture {
        session,
        surface,
        cut,
        _dir: dir,
    }
}

fn shift(z: [f64; 3]) -> NumericTransform {
    NumericTransform {
        translation: z.map(length),
        ..Default::default()
    }
}

fn move_surface(f: &mut Fixture, parameters: NumericTransform) {
    let request = PlacementBatchRequest {
        surfaces: vec![SurfaceMoveRequest {
            surface: f.surface,
            parameters,
        }],
        ..Default::default()
    };
    let prepared =
        model::prepare_placement_batch(&f.session, f.session.revision(), actor(), &request)
            .unwrap();
    f.session.commit(prepared.prepared).unwrap();
}

fn volume(model: &Model, f: &Fixture, side: SurfaceSide) -> f64 {
    let output = f.cut.outputs.iter().find(|o| o.side == side).unwrap();
    model.solid(output.body).unwrap().volume_mm3().unwrap()
}

#[test]
fn a_moved_surface_recuts_the_same_parts_and_reports_where_it_is() {
    let mut f = fixture();
    let area = compile(&f.session).unwrap().snapshot().surface_shapes[&f.surface].area_mm2;
    move_surface(&mut f, shift([0., 0., 4.]));
    let model = compile(&f.session).unwrap();
    near(volume(&model, &f, SurfaceSide::Front), 40. * 30. * 8.);
    near(volume(&model, &f, SurfaceSide::Back), 40. * 30. * 12.);
    let shape = &model.snapshot().surface_shapes[&f.surface];
    near(shape.bounds.min[2], 12.);
    near(shape.bounds.max[2], 12.);
    near(shape.area_mm2, area);
    // Export writes the placed sheet; it reads back where it was placed.
    let text = model.step_with_surfaces(&[], &[f.surface]).unwrap();
    let read =
        Surface::import_rust_step_surfaces(&text, EntityId::new(), GeometryPolicy::default())
            .unwrap()
            .remove(0);
    let bounds = read.bounds();
    for i in 0..3 {
        assert!((bounds.min[i] - shape.bounds.min[i]).abs() <= 1e-9);
        assert!((bounds.max[i] - shape.bounds.max[i]).abs() <= 1e-9);
    }
    // A second move composes after the first: turn it upright about y
    // through the box centre line, so it halves the box along x.
    move_surface(
        &mut f,
        NumericTransform {
            pivot: [20., 15., 12.].map(length),
            axis: [0., 1., 0.],
            angle: angle(90.),
            ..Default::default()
        },
    );
    let model = compile(&f.session).unwrap();
    near(volume(&model, &f, SurfaceSide::Front), 40. * 30. * 20. / 2.);
    near(volume(&model, &f, SurfaceSide::Back), 40. * 30. * 20. / 2.);
    let shape = &model.snapshot().surface_shapes[&f.surface];
    near(shape.bounds.min[0], 20.);
    near(shape.bounds.max[0], 20.);
    // Undo restores the first move; redo the turn.
    let revision = f.session.revision();
    f.session.undo(revision, actor()).unwrap();
    near(
        volume(&compile(&f.session).unwrap(), &f, SurfaceSide::Front),
        40. * 30. * 8.,
    );
    let revision = f.session.revision();
    f.session.redo(revision, actor()).unwrap();
    // Save and reopen keep both moves; older readers refuse them.
    let mut bytes = Vec::new();
    project_file::write(
        &ProjectFile::new(f.session.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let mut older = project_file::supported_capabilities();
    assert!(older.remove(model::imports::STEP_SURFACE_PLACEMENT_CAPABILITY));
    assert!(
        project_file::read(&mut bytes.as_slice(), Default::default(), &older)
            .expect_err("older readers must refuse placed surfaces")
            .contains(model::imports::STEP_SURFACE_PLACEMENT_CAPABILITY)
    );
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let reopened = Session::new(opened.document).unwrap();
    assert_eq!(
        model::imports::read_step_surface(reopened.document(), f.surface)
            .unwrap()
            .placement
            .len(),
        2
    );
    near(
        volume(&compile(&reopened).unwrap(), &f, SurfaceSide::Front),
        40. * 30. * 20. / 2.,
    );
    // Reset puts the surface back where it was imported.
    let prepared =
        model::prepare_surface_reset(&f.session, f.session.revision(), actor(), f.surface).unwrap();
    f.session.commit(prepared).unwrap();
    near(
        volume(&compile(&f.session).unwrap(), &f, SurfaceSide::Front),
        40. * 30. * 12.,
    );
}

#[test]
fn a_move_that_breaks_the_cut_reports_why() {
    for (offset, code) in [
        ([0., 0., 30.], "[nonintersecting]"),
        ([0., 0., 12.], "[tangent]"),
        ([25., 0., 0.], "[not_spanning]"),
    ] {
        let mut f = fixture();
        move_surface(&mut f, shift(offset));
        let Err(failure) = compile(&f.session) else {
            panic!("{offset:?} must not cut");
        };
        assert!(failure.message.contains(code), "{offset:?}: {failure}");
        assert!(
            f.cut
                .outputs
                .iter()
                .any(|o| failure.entity == Some(o.feature)),
            "{failure:?}"
        );
    }
}

#[test]
fn invalid_moves_change_nothing() {
    let f = fixture();
    let revision = f.session.revision();
    let before = f.session.document().clone();
    let request = |parameters: NumericTransform, surface: EntityId| PlacementBatchRequest {
        surfaces: vec![SurfaceMoveRequest {
            surface,
            parameters,
        }],
        ..Default::default()
    };
    let bad = [
        // A zero rotation axis.
        request(
            NumericTransform {
                axis: [0.; 3],
                ..Default::default()
            },
            f.surface,
        ),
        // A translation out of range.
        request(shift([1e12, 0., 0.]), f.surface),
        // A Part is not a surface body.
        request(shift([1., 0., 0.]), f.cut.outputs[0].body),
    ];
    for request in bad {
        assert!(model::prepare_placement_batch(&f.session, revision, actor(), &request).is_err());
    }
    // The same surface twice in one action.
    let mut twice = request(shift([1., 0., 0.]), f.surface);
    twice.surfaces.push(twice.surfaces[0].clone());
    assert!(model::prepare_placement_batch(&f.session, revision, actor(), &twice).is_err());
    // Nothing to reset.
    assert!(model::prepare_surface_reset(&f.session, revision, actor(), f.surface).is_err());
    assert_eq!(f.session.document(), &before);
    assert_eq!(f.session.revision(), revision);
}

//! Surface bodies in exports: STEP writes them beside Parts and reads them
//! back; export sets and print packages leave them out with a reason.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    exchange::*,
    model::imports::prepare_step_import,
};
use multicad_kernel::{
    GeometryPolicy, RigidTransform, Solid, Surface,
    rust_kernel::{Rational, step::write_box, step_read::sheets},
    step_model_text,
};
use multicad_model::{
    Compiler, GeometryBackend, export::Exporter, imports::read_step_file_with_backend,
};

const FRUSTUM: &str =
    include_str!("../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

fn actor() -> Actor {
    Actor::local(Channel::Mcp)
}

/// The frustum boundary restated as a sheet, moved clear of the box.
fn sheet() -> Surface {
    let policy = GeometryPolicy::default();
    let frustum = Solid::import_rust_step(FRUSTUM, EntityId::new(), policy).unwrap();
    let text = step_model_text(&[&frustum], &[])
        .unwrap()
        .replace("MANIFOLD_SOLID_BREP('',", "SHELL_BASED_SURFACE_MODEL('',(");
    let at = text.find("SHELL_BASED_SURFACE_MODEL('',(").unwrap();
    let end = at + text[at..].find(");").unwrap();
    let text = format!("{}));{}", &text[..end], &text[end + 2..])
        .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "SHAPE_REPRESENTATION");
    Surface::import_rust_step_surfaces(&text, EntityId::new(), policy)
        .unwrap()
        .remove(0)
        .transformed(RigidTransform {
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation_mm: [100., 0., 0.],
        })
        .unwrap()
}

struct Fixture {
    session: Session,
    part: EntityId,
    surface: EntityId,
    area: f64,
}

fn fixture() -> Fixture {
    let policy = GeometryPolicy::default();
    let block = write_box(
        [10, 20, 30].map(|d| Rational::new(d, 1).unwrap()),
        [0.; 3],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block = Solid::import_rust_step(&block, EntityId::new(), policy).unwrap();
    let sheet = sheet();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mixed.step");
    std::fs::write(&path, step_model_text(&[&block], &[&sheet]).unwrap()).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let mut session = Session::new(Document::new("Surface exports").unwrap()).unwrap();
    let import = prepare_step_import(&session, 0, actor(), &file).unwrap();
    let part = import.model.outputs[0].body;
    let surface = import.surfaces[0];
    session.commit(import.model.prepared).unwrap();
    Fixture {
        session,
        part,
        surface,
        area: sheet.area_mm2(),
    }
}

#[test]
fn step_writes_parts_and_surfaces_and_reads_them_back_independently() {
    let f = fixture();
    let model = Compiler::default()
        .compile_with_backend(
            f.session.document(),
            f.session.revision(),
            GeometryBackend::Rust,
            None,
        )
        .unwrap();
    let text = model.step_with_surfaces(&[f.part], &[f.surface]).unwrap();
    // The independent rust-kernel reader sees one solid and one sheet.
    let read = sheets::read_model(&text, 1e-7, None).unwrap();
    assert_eq!((read.solids.len(), read.sheets.len()), (1, 1));
    assert!((read.solids[0].volume_mm3() - 6000.).abs() <= 1e-6);
    assert!((read.sheets[0].area_mm2() - f.area).abs() <= 1e-9 * f.area);
    let again =
        Solid::import_rust_step_model(&text, EntityId::new(), GeometryPolicy::default()).unwrap();
    assert_eq!(again.surfaces.len(), 1);
    // Surfaces alone, and nothing at all.
    let alone = model.step_with_surfaces(&[], &[f.surface]).unwrap();
    assert!(sheets::solid_view(&alone).unwrap().is_none());
    assert!(model.step_with_surfaces(&[], &[]).is_err());
    // A surface is not a Part, and a Part is not a surface.
    assert!(model.step_with_surfaces(&[f.surface], &[]).is_err());
    assert!(model.step_with_surfaces(&[], &[f.part]).is_err());
}

#[test]
fn export_sets_and_print_packages_leave_surfaces_out_with_a_reason() {
    let mut f = fixture();
    let set = EntityId::new();
    let prepared = prepare_set(
        &f.session,
        f.session.revision(),
        actor(),
        set,
        "Everything",
        &SetDefinition::default(),
    )
    .unwrap();
    f.session.commit(prepared).unwrap();
    let preview = Exporter::default()
        .preview(
            f.session.document(),
            f.session.revision(),
            set,
            &actor(),
            None,
        )
        .unwrap();
    assert_eq!(preview.excluded_surfaces.len(), 1);
    assert_eq!(preview.excluded_surfaces[0].surface, f.surface);
    assert_eq!(preview.excluded_surfaces[0].reason, SURFACE_EXCLUSION);
    assert!(!preview.artifacts.is_empty());
    assert!(
        preview
            .artifacts
            .iter()
            .all(|a| a.solid != f.surface && a.producer != f.surface)
    );
    let print = resolve_print(
        f.session.document(),
        f.session.revision(),
        &PrintRequest {
            source: PrintSource::Parts {
                parts: vec![f.part, f.surface],
            },
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(print.parts.len(), 1);
    assert_eq!(print.skipped.len(), 1);
    assert_eq!(print.skipped[0].entity, f.surface);
    assert_eq!(print.skipped[0].reason, SURFACE_PRINT_SKIP);
}

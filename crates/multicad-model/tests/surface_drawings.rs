//! Surface bodies in drawings: edges only, clipped like solids, never
//! sectioned or hatched, beside the Parts of the same view.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    drawings::{
        self, DrawingView, Page, Scale, SectionRange, SectionWindow, VectorCurve, VectorRole,
        ViewEvaluation, ViewKind, ViewSource,
    },
    model::imports::prepare_step_import,
    references::ReferenceFrame,
};
use multicad_kernel::{GeometryPolicy, RigidTransform, Solid, Surface, step_model_text};
use multicad_model::{
    Compiler, DrawingProviders, GeometryBackend, imports::read_step_file_with_backend,
};

const FRUSTUM: &str =
    include_str!("../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

/// The frustum's boundary restated as one surface model: a sheet.
fn sheet_text() -> String {
    let frustum =
        Solid::import_rust_step(FRUSTUM, EntityId::new(), GeometryPolicy::default()).unwrap();
    let text = step_model_text(&[&frustum], &[])
        .unwrap()
        .replace("MANIFOLD_SOLID_BREP('',", "SHELL_BASED_SURFACE_MODEL('',(");
    let at = text.find("SHELL_BASED_SURFACE_MODEL('',(").unwrap();
    let end = at + text[at..].find(");").unwrap();
    format!("{}));{}", &text[..end], &text[end + 2..])
        .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "SHAPE_REPRESENTATION")
}

const SHIFT: f64 = 100.;

fn view(id: EntityId, entities: Vec<EntityId>, kind: ViewKind) -> DrawingView {
    // Looking down: u = x, v = y.
    DrawingView {
        id,
        name: "Top".into(),
        source: ViewSource::Model { entities },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind,
        position_mm: [100., 100.],
        scale: Scale {
            numerator: 1,
            denominator: 1,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    }
}

fn points(vectors: &[&multicad_core::drawings::DrawingVector]) -> Vec<[f64; 2]> {
    vectors
        .iter()
        .flat_map(|v| match &v.curve {
            VectorCurve::Line { a, b } => vec![*a, *b],
            other => panic!("surface edges are line chords: {other:?}"),
        })
        .collect()
}

#[test]
fn surface_edges_project_and_clip_like_solids_without_hatch() {
    let policy = GeometryPolicy::default();
    // A box Part: the Rust projector draws planar solids.
    let block = multicad_kernel::rust_kernel::step::write_box(
        [10, 20, 30].map(|d| multicad_kernel::rust_kernel::Rational::new(d, 1).unwrap()),
        [0., 0., 0.],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block = Solid::import_rust_step(&block, EntityId::new(), policy).unwrap();
    let sheet = Surface::import_rust_step_surfaces(&sheet_text(), EntityId::new(), policy)
        .unwrap()
        .remove(0)
        .transformed(RigidTransform {
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation_mm: [SHIFT, 0., 0.],
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("mixed.step");
    std::fs::write(&path, step_model_text(&[&block], &[&sheet]).unwrap()).unwrap();
    let file = read_step_file_with_backend(&path, GeometryBackend::Rust).unwrap();
    let mut session = Session::new(Document::new("Surface drawing").unwrap()).unwrap();
    let actor = Actor::local(Channel::Ui);
    let import = prepare_step_import(&session, 0, actor.clone(), &file).unwrap();
    let part = import.model.outputs[0].body;
    let surface = import.surfaces[0];
    session.commit(import.model.prepared).unwrap();

    let bounds = sheet.bounds();
    let centre = [0.5 * (bounds.min[0] + bounds.max[0]), 0.];
    let radius = 0.5 * (bounds.max[0] - bounds.min[0]);
    let ids = [
        EntityId::new(),
        EntityId::new(),
        EntityId::new(),
        EntityId::new(),
        EntityId::new(),
    ];
    let mut page = Page::new("1");
    page.views
        .push(view(ids[0], vec![surface], ViewKind::Projection));
    page.views
        .push(view(ids[1], vec![part, surface], ViewKind::Projection));
    page.views.push(view(
        ids[2],
        vec![surface],
        ViewKind::Section {
            offset_mm: 1e3,
            range: SectionRange::default(),
            window: SectionWindow {
                u_mm: Some([centre[0] - 1., centre[0] + 1.]),
                v_mm: None,
            },
        },
    ));
    page.views.push(view(
        ids[3],
        vec![surface],
        ViewKind::Section {
            offset_mm: 1e3,
            range: SectionRange::SectionOnly,
            window: SectionWindow::default(),
        },
    ));
    page.views.push(view(
        ids[4],
        vec![surface],
        ViewKind::Detail {
            window: None,
            center_mm: [centre[0] + radius, 0.],
            radius_mm: 1.,
        },
    ));
    let (_, prepared) =
        drawings::prepare_create(&session, session.revision(), actor, "Plans", Some(page)).unwrap();
    session.commit(prepared).unwrap();
    let model = Compiler::default()
        .compile_with_backend(
            session.document(),
            session.revision(),
            GeometryBackend::Rust,
            None,
        )
        .unwrap();
    let evaluation = model
        .drawings(
            session.document(),
            session.revision(),
            &DrawingProviders::default(),
        )
        .unwrap();
    let ready = |id: EntityId| match &evaluation.views[&id] {
        ViewEvaluation::Ready { vectors, .. } => vectors.clone(),
        other => panic!("view must evaluate: {other:?}"),
    };
    let of_surface = |vectors: &[multicad_core::drawings::DrawingVector]| -> Vec<_> {
        vectors
            .iter()
            .filter(|v| v.source == surface)
            .cloned()
            .collect::<Vec<_>>()
    };
    // Projection: visible lines only, on the rims seen from above.
    let alone = ready(ids[0]);
    assert!(!alone.is_empty() && alone.iter().all(|v| v.source == surface));
    assert!(alone.iter().all(|v| v.role == VectorRole::Visible));
    let refs: Vec<_> = alone.iter().collect();
    for p in points(&refs) {
        assert!(p[0] >= bounds.min[0] - 1e-6 && p[0] <= bounds.max[0] + 1e-6);
    }
    // Beside a Part: the Part keeps its own vectors, the surface adds edges.
    let both = ready(ids[1]);
    assert!(both.iter().any(|v| v.source == part));
    assert_eq!(of_surface(&both).len(), alone.len());
    assert!(
        of_surface(&both)
            .iter()
            .all(|v| v.role != VectorRole::Hatch)
    );
    // A section window keeps only what lies inside it, and nothing is cut.
    let windowed = of_surface(&ready(ids[2]));
    assert!(!windowed.is_empty() && windowed.len() < alone.len());
    let refs: Vec<_> = windowed.iter().collect();
    for p in points(&refs) {
        assert!((p[0] - centre[0]).abs() <= 1. + 1e-9, "{p:?}");
    }
    assert!(
        windowed
            .iter()
            .all(|v| !matches!(v.role, VectorRole::Section | VectorRole::Hatch))
    );
    // Only cut faces show in a section-only view, and a sheet has none.
    assert!(
        !matches!(&evaluation.views[&ids[3]], ViewEvaluation::Ready { vectors, .. } if vectors.iter().any(|v| v.source == surface))
    );
    // A detail circle crops the edges to its disc.
    let detail = of_surface(&ready(ids[4]));
    assert!(!detail.is_empty());
    let refs: Vec<_> = detail.iter().collect();
    for p in points(&refs) {
        let d = ((p[0] - centre[0] - radius).powi(2) + p[1].powi(2)).sqrt();
        assert!(d <= 1. + 1e-9, "{p:?}");
    }
}

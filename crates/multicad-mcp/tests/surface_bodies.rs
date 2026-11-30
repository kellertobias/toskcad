//! External control of surface bodies: STEP imports report their sheets
//! beside Parts, model evaluation lists them with area and no volume, and
//! they export to STEP and import again.
use multicad_core::{
    commands::{Actor, Channel},
    document::{Document, EntityId},
};
use multicad_kernel::{
    GeometryPolicy, RigidTransform, Solid, Surface,
    rust_kernel::{Rational, step::write_box},
    step_model_text,
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

const FRUSTUM: &str =
    include_str!("../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

fn call() -> Call {
    Call {
        actor: Actor {
            id: "mcp:surfaces".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn mixed() -> (String, f64) {
    let policy = GeometryPolicy::default();
    let frustum = Solid::import_rust_step(FRUSTUM, EntityId::new(), policy).unwrap();
    let text = step_model_text(&[&frustum], &[])
        .unwrap()
        .replace("MANIFOLD_SOLID_BREP('',", "SHELL_BASED_SURFACE_MODEL('',(");
    let at = text.find("SHELL_BASED_SURFACE_MODEL('',(").unwrap();
    let end = at + text[at..].find(");").unwrap();
    let text = format!("{}));{}", &text[..end], &text[end + 2..])
        .replace("ADVANCED_BREP_SHAPE_REPRESENTATION", "SHAPE_REPRESENTATION");
    let sheet = Surface::import_rust_step_surfaces(&text, EntityId::new(), policy)
        .unwrap()
        .remove(0)
        .transformed(RigidTransform {
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation_mm: [100., 0., 0.],
        })
        .unwrap();
    let block = write_box(
        [10, 20, 30].map(|d| Rational::new(d, 1).unwrap()),
        [0.; 3],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block = Solid::import_rust_step(&block, EntityId::new(), policy).unwrap();
    (
        step_model_text(&[&block], &[&sheet]).unwrap(),
        sheet.area_mm2(),
    )
}

#[test]
fn mcp_imports_lists_and_exports_surface_bodies() {
    let dir = tempfile::tempdir().unwrap();
    let (text, area) = mixed();
    std::fs::write(dir.path().join("mixed.step"), text).unwrap();
    let host = Headless::new(
        Workspace::new(Document::new("Surfaces").unwrap()).unwrap(),
        Some(dir.path().to_path_buf()),
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let import = run(
        "import_step",
        json!({ "expected_revision": 0, "file_name": "mixed.step" }),
    )
    .unwrap();
    assert_eq!(import["parts"].as_array().unwrap().len(), 1);
    let surfaces = import["surfaces"].as_array().unwrap().clone();
    assert_eq!(surfaces.len(), 1);
    let model = run("evaluate_model", json!({})).unwrap();
    let listed = model["surfaces"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["surface"], surfaces[0]);
    assert!((listed[0]["area_mm2"].as_f64().unwrap() - area).abs() <= 1e-9 * area);
    assert!(listed[0].get("volume_mm3").is_none());
    assert_eq!(model["parts"].as_array().unwrap().len(), 1);

    let exported = run(
        "export_surface_step",
        json!({ "surfaces": surfaces, "parts": [import["parts"][0]], "file_name": "again.step" }),
    )
    .unwrap();
    assert!((exported["surface_area_mm2"].as_f64().unwrap() - area).abs() <= 1e-9 * area);
    // Reimporting the written file finds the Part and the surface again.
    let again = run(
        "import_step",
        json!({ "expected_revision": 1, "file_name": "again.step" }),
    )
    .unwrap();
    assert_eq!(again["parts"].as_array().unwrap().len(), 1);
    assert_eq!(again["surfaces"].as_array().unwrap().len(), 1);
    // A reimport of the same source matches its surface.
    let update = run(
        "import_step",
        json!({ "expected_revision": 2, "file_name": "mixed.step", "source": import["source"] }),
    )
    .unwrap();
    assert_eq!(update["matched_surfaces"].as_array().unwrap().len(), 1);
    assert!(update["added_surfaces"].as_array().unwrap().is_empty());
    // Nothing to write, a Part named as a surface, and a path outside scope.
    let before = host.document();
    for (arguments, code) in [
        (json!({ "surfaces": [], "file_name": "x.step" }), None),
        (
            json!({ "surfaces": [import["parts"][0]], "file_name": "x.step" }),
            None,
        ),
        (
            json!({ "surfaces": surfaces, "file_name": "../x.step" }),
            Some("out_of_scope"),
        ),
    ] {
        let error = run("export_surface_step", arguments).unwrap_err();
        if let Some(code) = code {
            assert_eq!(error.code, code);
        }
    }
    assert_eq!(host.document(), before);
}

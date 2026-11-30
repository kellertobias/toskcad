//! CAD-454 through MCP: `move_surface` moves a surface body rigidly through
//! the shared placement batch. A dependent surface cut rebuilds with the
//! same Parts, a move that would break it is refused with its code, and
//! reports and export follow the placement.
use multicad_core::{
    commands::{Actor, Channel},
    document::{Document, EntityId},
};
use multicad_kernel::{
    GeometryPolicy, Solid, Surface,
    rust_kernel::{Rational, step::write_box},
    step_model_text,
    surface_fixtures::planar_sheet_step,
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

fn call() -> Call {
    Call {
        actor: Actor {
            id: "mcp:surface-move".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn file() -> String {
    let policy = GeometryPolicy::default();
    let block = write_box(
        [40, 30, 20].map(|d| Rational::new(d, 1).unwrap()),
        [0.; 3],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block = Solid::import_rust_step(&block, EntityId::new(), policy).unwrap();
    let sheet = Surface::import_rust_step_surfaces(
        &planar_sheet_step(&[
            [-10., -10., 8.],
            [50., -10., 8.],
            [50., 40., 8.],
            [-10., 40., 8.],
        ])
        .unwrap(),
        EntityId::new(),
        policy,
    )
    .unwrap()
    .remove(0);
    step_model_text(&[&block], &[&sheet]).unwrap()
}

fn volumes(model: &Value) -> Vec<f64> {
    let mut volumes: Vec<f64> = model["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["volume_mm3"].as_f64().unwrap())
        .collect();
    volumes.sort_by(f64::total_cmp);
    volumes
}

#[test]
fn mcp_moves_a_surface_body_and_its_cut_follows() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cut.step"), file()).unwrap();
    let host = Headless::new(
        Workspace::new(Document::new("Surface move").unwrap()).unwrap(),
        Some(dir.path().to_path_buf()),
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let import = run(
        "import_step",
        json!({ "expected_revision": 0, "file_name": "cut.step" }),
    )
    .unwrap();
    let surface = import["surfaces"][0].clone();
    let cut = run(
        "cut_with_surface",
        json!({ "expected_revision": 1, "surface": surface, "target_part": import["parts"][0] }),
    )
    .unwrap();
    let parts: Vec<Value> = cut["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["part"].clone())
        .collect();

    let moved = run(
        "move_surface",
        json!({ "expected_revision": 2, "surface": surface, "translation_mm": [0, 0, 4] }),
    )
    .unwrap();
    assert_eq!(moved["moves"], 1);
    assert!((moved["bounds_mm"]["min"][2].as_f64().unwrap() - 12.).abs() < 1e-9);
    assert!((moved["area_mm2"].as_f64().unwrap() - 60. * 50.).abs() < 1e-6);
    let model = run("evaluate_model", json!({})).unwrap();
    let listed: Vec<Value> = model["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["part"].clone())
        .collect();
    for part in &parts {
        assert!(listed.contains(part), "the cut keeps its Parts");
    }
    let v = volumes(&model);
    assert!(
        (v[0] - 9_600.).abs() < 1e-6 && (v[1] - 14_400.).abs() < 1e-6,
        "{v:?}"
    );
    let reported = &model["surfaces"][0]["bounds_mm"]["min"][2];
    assert!((reported.as_f64().unwrap() - 12.).abs() < 1e-9);

    // The exported surface reads back where it was placed.
    run(
        "export_surface_step",
        json!({ "surfaces": [surface], "file_name": "placed.step" }),
    )
    .unwrap();
    let text = std::fs::read_to_string(dir.path().join("placed.step")).unwrap();
    let read =
        Surface::import_rust_step_surfaces(&text, EntityId::new(), GeometryPolicy::default())
            .unwrap()
            .remove(0);
    assert!((read.bounds().min[2] - 12.).abs() < 1e-9);

    // A move that would leave the cut invalid changes nothing.
    let before = host.document();
    let error = run(
        "move_surface",
        json!({ "expected_revision": 3, "surface": surface, "translation_mm": [0, 0, 30] }),
    )
    .unwrap_err();
    assert_eq!(error.code, "nonintersecting", "{error:?}");
    let error = run(
        "move_surface",
        json!({ "expected_revision": 3, "surface": surface, "translation_mm": [25, 0, 0] }),
    )
    .unwrap_err();
    assert_eq!(error.code, "not_spanning", "{error:?}");
    // Invalid transforms and requests change nothing either.
    for arguments in [
        json!({ "expected_revision": 3, "surface": surface, "angle_deg": 10, "axis": [0, 0, 0] }),
        json!({ "expected_revision": 3, "surface": surface }),
        json!({ "expected_revision": 3, "surface": surface, "reset": true, "angle_deg": 5 }),
        json!({ "expected_revision": 3, "surface": parts[0], "translation_mm": [1, 0, 0] }),
    ] {
        assert!(run("move_surface", arguments).is_err());
    }
    assert_eq!(host.document(), before);

    // A rotation about the box's centre line halves it; undo, then reset.
    run(
        "move_surface",
        json!({
            "expected_revision": 3, "surface": surface,
            "pivot_mm": [20, 15, 12], "axis": [0, 1, 0], "angle_deg": 90,
        }),
    )
    .unwrap();
    let v = volumes(&run("evaluate_model", json!({})).unwrap());
    assert!(
        (v[0] - 12_000.).abs() < 1e-6 && (v[1] - 12_000.).abs() < 1e-6,
        "{v:?}"
    );
    run("undo", json!({ "expected_revision": 4 })).unwrap();
    let reset = run(
        "move_surface",
        json!({ "expected_revision": 5, "surface": surface, "reset": true }),
    )
    .unwrap();
    assert_eq!(reset["moves"], 0);
    assert!((reset["bounds_mm"]["min"][2].as_f64().unwrap() - 8.).abs() < 1e-9);
}

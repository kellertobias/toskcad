//! CAD-366 through MCP: `cut_with_surface` runs the same typed transaction
//! as the Model tool. Refusals carry the kernel's code and change nothing;
//! a cut consumes its target, undoes and redoes as one step, exports its
//! pieces to STEP and can be pointed at another surface.
use multicad_core::{
    commands::{Actor, Channel},
    document::{Document, EntityId},
};
use multicad_kernel::{
    GeometryPolicy, Solid, Surface,
    rust_kernel::{Rational, step::write_box},
    step_model_text,
    surface_fixtures::{cylinder_sheet_step, planar_sheet_step},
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
            id: "mcp:surface-cut".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

fn surface(text: &str) -> Surface {
    Surface::import_rust_step_surfaces(text, EntityId::new(), GeometryPolicy::default())
        .unwrap()
        .remove(0)
}

fn level(z: f64) -> Surface {
    surface(
        &planar_sheet_step(&[
            [-10., -10., z],
            [50., -10., z],
            [50., 40., z],
            [-10., 40., z],
        ])
        .unwrap(),
    )
}

/// A 40 x 30 x 20 box beside a level sheet at 8, a quarter-turn cylinder
/// patch of radius 25 about the box's corner edge, and a level sheet at 30.
fn file() -> String {
    let block = write_box(
        [40, 30, 20].map(|d| Rational::new(d, 1).unwrap()),
        [0.; 3],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block =
        Solid::import_rust_step(&block, EntityId::new(), GeometryPolicy::default()).unwrap();
    let arc = surface(
        &cylinder_sheet_step(
            [0.; 3],
            [0., 0., 1.],
            [1., 0., 0.],
            25.,
            Some([-10f64.to_radians(), 100f64.to_radians()]),
            [-5., 25.],
            true,
        )
        .unwrap(),
    );
    step_model_text(&[&block], &[&level(8.), &arc, &level(30.)]).unwrap()
}

fn volume(value: &Value) -> f64 {
    value["volume_mm3"].as_f64().unwrap()
}

#[test]
fn mcp_cuts_a_part_with_a_surface_body() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("cut.step"), file()).unwrap();
    let host = Headless::new(
        Workspace::new(Document::new("Surface cut").unwrap()).unwrap(),
        Some(dir.path().to_path_buf()),
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let import = run(
        "import_step",
        json!({ "expected_revision": 0, "file_name": "cut.step" }),
    )
    .unwrap();
    let part = import["parts"][0].clone();
    let surfaces = import["surfaces"].as_array().unwrap().clone();
    assert_eq!(surfaces.len(), 3);
    // Identify the surfaces by their bounds, not by file order.
    let model = run("evaluate_model", json!({})).unwrap();
    let find = |test: &dyn Fn(&Value) -> bool| {
        model["surfaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| test(s))
            .unwrap()["surface"]
            .clone()
    };
    let z = |s: &Value| s["bounds_mm"]["min"][2].as_f64().unwrap();
    let low = find(&|s| (z(s) - 8.).abs() < 1e-9);
    let high = find(&|s| (z(s) - 30.).abs() < 1e-9);
    let arc = find(&|s| (z(s) + 5.).abs() < 1e-9);

    // A surface that misses the Part is refused with its code.
    let before = host.document();
    let error = run(
        "cut_with_surface",
        json!({ "expected_revision": 1, "surface": high, "target_part": part }),
    )
    .unwrap_err();
    assert_eq!(error.code, "nonintersecting", "{error:?}");
    assert_eq!(host.document(), before);
    // A Part is not a cutter.
    assert!(
        run(
            "cut_with_surface",
            json!({ "expected_revision": 1, "surface": part, "target_part": part }),
        )
        .is_err()
    );

    let cut = run(
        "cut_with_surface",
        json!({
            "expected_revision": 1, "surface": low, "target_part": part,
            "front_name": "Lid", "back_name": "Base",
        }),
    )
    .unwrap();
    assert_eq!(cut["cutter_family"], "planar");
    assert_eq!(cut["keep"], "both");
    let parts = cut["parts"].as_array().unwrap();
    let front = parts.iter().find(|p| p["side"] == "front").unwrap();
    let back = parts.iter().find(|p| p["side"] == "back").unwrap();
    assert!((volume(front) - 14_400.).abs() < 1e-6);
    assert!((volume(back) - 9_600.).abs() < 1e-6);
    let model = run("evaluate_model", json!({})).unwrap();
    let listed = model["parts"].as_array().unwrap();
    assert_eq!(listed.len(), 2, "the target is consumed");
    assert!(listed.iter().all(|p| p["part"] != part));
    assert_eq!(model["surfaces"].as_array().unwrap().len(), 3);

    // Each piece exports as a closed STEP solid of its volume.
    for (piece, name) in [(front, "lid.step"), (back, "base.step")] {
        run(
            "export_step",
            json!({ "part": piece["part"], "file_name": name }),
        )
        .unwrap();
        let read = Solid::read_step(&dir.path().join(name), GeometryPolicy::default()).unwrap();
        assert_eq!(read.solid_count().unwrap(), 1);
        assert!((read.volume_mm3().unwrap() - volume(piece)).abs() < 1e-6);
    }

    // Undo and redo the whole cut as one step.
    run("undo", json!({ "expected_revision": 2 })).unwrap();
    let undone = run("evaluate_model", json!({})).unwrap();
    assert_eq!(undone["parts"].as_array().unwrap().len(), 1);
    run("redo", json!({ "expected_revision": 3 })).unwrap();

    // Point the cut at the curved surface: the same Parts, cut along it.
    let repaired = run(
        "cut_with_surface",
        json!({ "expected_revision": 4, "surface": arc, "feature": front["feature"] }),
    )
    .unwrap();
    assert_eq!(repaired["cutter_family"], "circular cylinder");
    let quarter = std::f64::consts::PI * 625. / 4. * 20.;
    let parts = repaired["parts"].as_array().unwrap();
    assert_eq!(parts.len(), 2);
    let back = parts.iter().find(|p| p["side"] == "back").unwrap();
    assert_eq!(
        back["part"],
        cut["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["side"] == "back")
            .unwrap()["part"]
    );
    assert!((volume(back) - quarter).abs() < 1e-6 * quarter);
}

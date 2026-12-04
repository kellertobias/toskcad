//! External FDM control authors thin bridges and removable supports, and can
//! still inspect and remove a saved breakaway tab.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    model::{self, AidDefinition, AidRequest, AidShape, BodyOutput, angle, length},
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, catalog, dispatch},
};
use multicad_model::GeometryBackend;
use multicad_precision::PortableMath as _;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

fn call() -> Call {
    Call {
        actor: Actor {
            id: "mcp:fdm".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn mm(v: f64) -> Value {
    json!({ "value": v, "unit": "mm" })
}

#[test]
fn mcp_advertises_only_bridge_and_support_authoring() {
    let tools = catalog();
    assert!(!tools.iter().any(|tool| tool.name == "fdm_tab_contact"));
    let aid = tools
        .iter()
        .find(|tool| tool.name == "set_fdm_aid")
        .unwrap();
    let kind = aid.schema["properties"]["kind"]["$ref"].as_str().unwrap();
    let schema = aid.schema.pointer(kind.strip_prefix('#').unwrap()).unwrap();
    assert_eq!(schema["enum"], json!(["bridge", "support"]));
    assert!(aid.schema["properties"].get("overlap").is_none());
    assert!(!aid.description.contains("tab"));
}

#[test]
fn mcp_adds_inspects_edits_and_removes_supported_fdm_aids() {
    if multicad_kernel::OCCT_LINKED {
        fdm_workflow(GeometryBackend::OpenCascade);
    }
    fdm_workflow(GeometryBackend::Rust);
}

#[test]
fn rust_mcp_reports_and_removes_a_legacy_tab_but_refuses_authoring() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Curved contact").unwrap()).unwrap(),
        None,
        false,
        GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let sketch = run(
        "create_sketch",
        json!({"expected_revision": 0, "plane": "xy", "name": "Disk"}),
    )
    .unwrap()["sketch"]
        .clone();
    run(
        "sketch_add_circle",
        json!({"expected_revision": 1, "sketch": sketch, "center_mm": [0, 0],
            "diameter": mm(20.)}),
    )
    .unwrap();
    let disk = run(
        "extrude",
        json!({"expected_revision": 2, "sketch": sketch, "regions": [0],
            "distance": mm(10.), "operation": "new_body"}),
    )
    .unwrap();
    let target = EntityId::parse(disk["created"][0]["part"].as_str().unwrap()).unwrap();
    let model_before_tab = host.document();
    let mut legacy = Session::new(model_before_tab.clone()).unwrap();
    let request = AidRequest::new(
        "Tab",
        AidDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            target,
            shape: AidShape::Tab {
                origin: [10., 0., 0.].map(length),
                angle: angle(0.),
                length: length(5.),
                width: length(4.),
                thickness: length(0.4),
                overlap: length(1.),
            },
            process: None,
        },
    );
    let prepared = model::prepare_aid(&legacy, 0, call().actor, &request).unwrap();
    legacy.commit(prepared.prepared).unwrap();
    let reopened = Headless::with_geometry_backend(
        Workspace::new(legacy.document().clone()).unwrap(),
        None,
        false,
        GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&reopened, &call(), name, arguments);
    let before = reopened.document();

    let report = run("fdm_aid_report", json!({})).unwrap();
    let aid = &report["aids"][0];
    assert_eq!(aid["aid"], json!(request.feature));
    assert_eq!(aid["kind"], "breakaway tab");
    assert_eq!(aid["target"]["relation"], "overlapping");
    let volume = aid["target"]["common_volume_mm3"].as_f64().unwrap();
    let expected = (2. * 96_f64.sqrt() + 100. * 0.2_f64.portable_asin() - 36.) * 0.4;
    assert!((volume - expected).abs() < 1e-7, "{volume} != {expected}");
    let contact = &aid["exact_contact"]["origin_mm"];
    assert!(
        (contact[0].as_f64().unwrap() - 10.).abs() < 1e-4,
        "{contact}"
    );

    let create = run(
        "set_fdm_aid",
        json!({ "expected_revision": 0, "name": "New tab", "kind": "tab",
            "target": target, "origin_mm": [10, 0, 0], "length": mm(5.),
            "width": mm(4.), "thickness": mm(0.4) }),
    )
    .unwrap_err();
    assert_eq!(create.code, "invalid_request");
    assert!(create.message.contains("unknown variant"), "{create}");
    let edit = run(
        "set_fdm_aid",
        json!({ "expected_revision": 0, "aid": request.feature, "kind": "support",
            "target": target, "footprint_mm": [0, 0], "length": mm(5.),
            "width": mm(4.), "gap": mm(0.2) }),
    )
    .unwrap_err();
    assert_eq!(edit.code, "invalid_request");
    assert_eq!(edit.involved, [request.feature]);
    assert!(edit.message.contains("remove_fdm_aid"), "{edit}");
    let contact_tool = run(
        "fdm_tab_contact",
        json!({ "target": target, "near_mm": [12, 0, 0] }),
    )
    .unwrap_err();
    assert_eq!(contact_tool.code, "unknown_tool");
    assert_eq!(reopened.document(), before);
    assert_eq!(
        run(
            "remove_fdm_aid",
            json!({ "expected_revision": 0, "aid": request.feature }),
        )
        .unwrap()["revision"],
        1
    );
    assert_eq!(reopened.document(), model_before_tab);
    assert_eq!(run("fdm_aid_report", json!({})).unwrap()["aids"], json!([]));
}

fn fdm_workflow(backend: GeometryBackend) {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("FDM").unwrap()).unwrap(),
        None,
        false,
        backend,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let extrude = |revision, name, origin, width, depth| {
        let sketch = run(
            "create_sketch",
            json!({ "expected_revision": revision, "plane": "xy", "name": name }),
        )
        .unwrap()["sketch"]
            .clone();
        run(
            "sketch_add_rectangle",
            json!({ "expected_revision": revision + 1, "sketch": sketch, "origin_mm": origin,
                "width": mm(width), "height": mm(depth) }),
        )
        .unwrap();
        run(
            "extrude",
            json!({ "expected_revision": revision + 2, "sketch": sketch, "regions": [0],
                "distance": mm(10.), "operation": "new_body" }),
        )
        .unwrap()["created"][0]["part"]
            .clone()
    };
    let part = extrude(0, "Base", [0, 0], 40., 20.);
    let post = extrude(3, "Post", [60, 0], 10., 10.);
    let process = run(
        "set_fdm_process",
        json!({ "expected_revision": 6, "name": "PLA", "layer_height": mm(0.2),
            "line_width": mm(0.4), "min_layers": 2, "min_lines": 2,
            "support_gap": mm(0.2), "fit_clearance": mm(0.3) }),
    )
    .unwrap();
    assert_eq!(process["revision"], 7);
    let process = &process["process"];
    let support = run(
        "set_fdm_aid",
        json!({ "expected_revision": 7, "name": "Support", "kind": "support",
            "target": part, "process": process, "footprint_mm": [5, 5],
            "length": mm(30.), "width": mm(10.), "base": mm(-10.), "gap": mm(0.2) }),
    )
    .unwrap();
    assert_eq!(support["revision"], 8);
    let bridge = run(
        "set_fdm_aid",
        json!({ "expected_revision": 8, "name": "Bridge", "kind": "bridge",
            "target": part, "process": process, "origin_mm": [39, 5, 5], "end_mm": [61, 5, 5],
            "other": post, "width": mm(2.), "thickness": mm(0.6) }),
    )
    .unwrap();
    assert_eq!(bridge["revision"], 9);

    let report = run("fdm_aid_report", json!({})).unwrap();
    let aids = report["aids"].as_array().unwrap();
    assert_eq!(aids.len(), 2);
    let s = aids.iter().find(|a| a["aid"] == support["aid"]).unwrap();
    assert_eq!(s["kind"], "support");
    assert_eq!(s["target"]["relation"], "separated");
    let top = s["bounds_mm"][1][2].as_f64().unwrap();
    assert!((top + 0.2).abs() < 1e-6, "{top}");
    assert_eq!(s["issues"], json!([]));
    let b = aids.iter().find(|a| a["aid"] == bridge["aid"]).unwrap();
    assert_eq!(b["kind"], "bridge");
    assert_eq!(b["target"]["relation"], "overlapping");
    assert_eq!(b["other"]["part"], post);
    assert_eq!(b["other"]["relation"], "overlapping");

    let edited = run(
        "set_fdm_aid",
        json!({ "expected_revision": 9, "aid": support["aid"], "kind": "support",
            "target": part, "process": process, "footprint_mm": [5, 5],
            "length": mm(30.), "width": mm(10.), "base": mm(-10.), "gap": mm(0.1) }),
    )
    .unwrap();
    assert_eq!(edited["revision"], 10);
    assert_eq!(edited["aid"], support["aid"]);
    assert_eq!(edited["part"], support["part"]);
    let edited = run(
        "set_fdm_aid",
        json!({ "expected_revision": 10, "aid": bridge["aid"], "kind": "bridge",
            "target": part, "process": process, "origin_mm": [39, 5, 5], "end_mm": [61, 5, 5],
            "other": post, "width": mm(2.), "thickness": mm(0.8) }),
    )
    .unwrap();
    assert_eq!(edited["revision"], 11);
    assert_eq!(edited["aid"], bridge["aid"]);
    assert_eq!(edited["part"], bridge["part"]);
    let report = run("fdm_aid_report", json!({})).unwrap();
    let aids = report["aids"].as_array().unwrap();
    let s = aids.iter().find(|a| a["aid"] == support["aid"]).unwrap();
    assert!(
        s["issues"][0]
            .as_str()
            .unwrap()
            .contains("process support gap")
    );
    let b = aids.iter().find(|a| a["aid"] == bridge["aid"]).unwrap();
    assert!((b["volume_mm3"].as_f64().unwrap() - 22. * 2. * 0.8).abs() < 1e-6);

    let before = host.document();
    let refused = run(
        "set_fdm_aid",
        json!({ "expected_revision": 11, "name": "Stray", "kind": "support",
            "target": part, "footprint_mm": [200, 200],
            "length": mm(5.), "width": mm(5.), "gap": mm(0.2) }),
    )
    .unwrap_err();
    assert!(refused.to_string().contains("not under"), "{refused}");
    assert!(
        run(
            "set_fdm_aid",
            json!({ "expected_revision": 11, "name": "Gapless", "kind": "support",
                "target": part, "footprint_mm": [5, 5],
                "length": mm(5.), "width": mm(5.) }),
        )
        .is_err()
    );
    assert_eq!(host.document(), before);

    for (revision, aid) in [(11, &support["aid"]), (12, &bridge["aid"])] {
        let removed = run(
            "remove_fdm_aid",
            json!({ "expected_revision": revision, "aid": aid }),
        )
        .unwrap();
        assert_eq!(removed["revision"], revision + 1);
    }
    assert_eq!(run("fdm_aid_report", json!({})).unwrap()["aids"], json!([]));
}

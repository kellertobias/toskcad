//! External control reads cope wrap templates and writes their 1:1 PDF,
//! nests bars with the stock's saw kerf, places and regenerates the
//! cutting sheet page, and writes one STEP file per cut group (CAD-443).
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::Document,
    drawings::{Page, prepare_create, read},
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
            id: "mcp:frame-outputs".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn rev(v: &Value) -> u64 {
    v["revision"].as_u64().unwrap()
}

#[test]
fn mcp_writes_cope_templates_nesting_cutting_sheet_and_member_steps() {
    let mut session = Session::new(Document::new("Saddle frame").unwrap()).unwrap();
    let (book, prepared) = prepare_create(
        &session,
        0,
        Actor::local(Channel::Ui),
        "Shop drawings",
        Some(Page::new("1")),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let document = session.document().clone();
    let dir = tempfile::tempdir().unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(document).unwrap(),
        Some(dir.path().to_owned()),
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_profile_stock",
        json!({
            "expected_revision":0,"name":"CHS 33.7×2.6","material_name":"S235",
            "shape":"round","width_mm":33.7,"height_mm":33.7,"wall_mm":2.6,
            "saw_kerf_mm":4,
        }),
    )
    .unwrap();
    let members = run(
        "create_members",
        json!({
            "expected_revision":1,"stock":stock["stock"],
            "segments":[
                {"name":"Main","start_mm":[0,0,0],"end_mm":[600,0,0]},
                {"name":"Branch","start_mm":[300,0,0],"end_mm":[300,0,400]},
            ],
        }),
    )
    .unwrap();
    let part = |i: usize| members["parts"][i]["part"].clone();
    let joint = run(
        "connect_members",
        json!({
            "expected_revision":2,"name":"Saddle","kind":"cope",
            "members":[part(1), part(0)],
        }),
    )
    .unwrap();
    let revision = rev(&joint);

    let templates = run("cope_templates", json!({})).unwrap();
    let templates = templates["templates"].as_array().unwrap();
    assert_eq!(templates.len(), 1);
    let t = &templates[0];
    assert_eq!(t["name"], "Branch");
    assert_eq!(t["end"], "start");
    let c = t["circumference_mm"].as_f64().unwrap();
    assert!((c - std::f64::consts::PI * 33.7).abs() < 1e-12);
    let table = t["depth_table"].as_array().unwrap();
    assert_eq!(table.len(), 25);
    // Equal tubes at 90°: the deepest cut is the outside radius, at 0°/180°
    // around from the receiving axis, and none at 90°.
    let depth = |i: usize| table[i]["depth_mm"].as_f64().unwrap();
    assert!((t["max_depth_mm"].as_f64().unwrap() - 33.7 / 2.).abs() <= 1e-5);
    assert!(depth(6).min(depth(0)) <= 1e-5);
    assert!((depth(6).max(depth(0)) - 33.7 / 2.).abs() <= 1e-5);

    let pdf = run("export_cope_templates", json!({ "file_name": "copes.pdf" })).unwrap();
    let bytes = std::fs::read(dir.path().join("copes.pdf")).unwrap();
    assert!(bytes.starts_with(b"%PDF-1.4"));
    assert_eq!(pdf["bytes"], bytes.len());
    assert!(run("export_cope_templates", json!({ "file_name": "../x.pdf" })).is_err());

    let nesting = run("bar_nesting", json!({})).unwrap();
    let plan = &nesting["stocks"][0];
    assert_eq!(plan["kerf_mm"], 4.0);
    assert_eq!(plan["default_kerf"], false);
    assert_eq!(plan["bars_used"], 1);
    let bar = &plan["bars"][0];
    assert_eq!(bar["pieces"].as_array().unwrap().len(), 2);
    assert!((bar["kerf_total_mm"].as_f64().unwrap() - 8.).abs() < 1e-9);
    // Clearing the kerf returns to the 3 mm default.
    let cleared = run(
        "set_stock_kerf",
        json!({ "expected_revision": revision, "stock": stock["stock"] }),
    )
    .unwrap();
    assert_eq!(cleared["default"], true);
    let revision = rev(&cleared);
    let nesting = run("bar_nesting", json!({})).unwrap();
    assert_eq!(nesting["stocks"][0]["kerf_mm"], 3.0);
    assert!(
        run(
            "set_stock_kerf",
            json!({ "expected_revision": revision, "stock": stock["stock"], "saw_kerf_mm": -1 }),
        )
        .is_err()
    );

    let placed = run(
        "place_cutting_sheet",
        json!({ "expected_revision": revision, "drawing": book.to_string() }),
    )
    .unwrap();
    assert_eq!(placed["regenerated"], false);
    assert_eq!(placed["cut_groups"], 2);
    let again = run(
        "place_cutting_sheet",
        json!({ "expected_revision": rev(&placed), "drawing": book.to_string() }),
    )
    .unwrap();
    assert_eq!(again["regenerated"], true);
    assert_eq!(again["page"], placed["page"]);
    let document = host.document();
    let pages = read(&document, book).unwrap().pages;
    assert_eq!(pages.len(), 2);
    assert_eq!(pages[1].info.title, "Cutting sheet");

    let steps = run("export_member_steps", json!({ "folder": "cam" })).unwrap();
    let files = steps["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for (i, file) in files.iter().enumerate() {
        let mark = format!("M{}", i + 1);
        assert_eq!(file["mark"], mark);
        assert!(
            dir.path()
                .join("cam")
                .join(format!("{mark}.step"))
                .is_file()
        );
    }
}

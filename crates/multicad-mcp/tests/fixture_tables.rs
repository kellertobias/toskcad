//! CAD-102 through external control: a fixture table with its grid and
//! inventory, a frame placed on it with fixtures placed by hand, and the
//! setup report labelled as authored guidance. A refused setup leaves the
//! document unchanged.
use multicad_core::{
    commands::{Actor, Channel},
    document::Document,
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
            id: "mcp:fixtures".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn near(v: &Value, expected: f64) {
    let v = v.as_f64().unwrap();
    assert!((v - expected).abs() < 1e-6, "{v} != {expected}");
}
fn mm(v: f64) -> Value {
    json!({ "value": v, "unit": "mm" })
}
pub(crate) struct Setup {
    pub host: Headless,
    pub frame: Value,
    pub table: Value,
    pub revision: Value,
    /// An empty A3 landscape drawing page, without a title block.
    pub book: String,
    pub page: String,
}
/// A 1000 × 600 outside SHS 40 frame and a 1200 × 800 table with a 100 mm
/// grid of Ø28 holes, 8 Ø50 pegs, 2 stops over 2 × 1 holes and 4 spacers
/// of 50 mm.
pub(crate) fn setup() -> Setup {
    use multicad_core::{
        commands::Session,
        drawings::{Orientation, Page, PaperSize, prepare_create},
    };
    let mut session = Session::new(Document::new("Fixtures").unwrap()).unwrap();
    let mut page = Page::new("1");
    page.settings.paper = PaperSize::A3;
    page.settings.orientation = Orientation::Landscape;
    page.settings.title_block = false;
    let page_id = page.id;
    let (book, p) = prepare_create(&session, 0, call().actor, "Fixture plan", Some(page)).unwrap();
    session.commit(p).unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(session.document().clone()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let shs = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "SHS 40×40×2", "material_name": "S235",
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap();
    let frame = run(
        "create_frame",
        json!({ "expected_revision": shs["revision"], "name": "Frame", "stock": shs["stock"],
        "side": "inner", "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": mm(1000.), "angle_deg": 0 },
            { "length": mm(600.), "angle_deg": 90 },
            { "length": mm(1000.), "angle_deg": 180 },
        ],
        "close": true, "name_prefix": "Rail" }),
    )
    .unwrap();
    let table = run(
        "set_fixture_table",
        json!({ "expected_revision": frame["revision"], "name": "Table D28",
        "pitch_mm": [100, 100], "hole_diameter_mm": 28, "holes": [12, 8],
        "first_hole_mm": [50, 50], "notes": "System table",
        "fixtures": [
            { "name": "Peg Ø50", "kind": { "kind": "round_peg", "outer_diameter_mm": 50 },
              "height_mm": 50, "quantity": 8 },
            { "name": "Stop 2×1", "kind": { "kind": "rectangular_peg", "holes": [2, 1], "size_mm": [150, 50] },
              "height_mm": 60, "quantity": 2 },
            { "name": "Spacer 50", "kind": { "kind": "spacer", "thickness_mm": 50, "length_mm": 40 },
              "height_mm": 30, "quantity": 4 },
        ] }),
    )
    .unwrap();
    near(&table["size_mm"][0], 1200.);
    near(&table["size_mm"][1], 800.);
    let revision = table["revision"].clone();
    Setup {
        host,
        frame: frame["frame"].clone(),
        table: table["table"].clone(),
        revision,
        book: book.to_string(),
        page: page_id.to_string(),
    }
}

#[test]
fn a_frame_is_placed_on_a_fixture_table_with_fixtures_placed_by_hand() {
    let Setup {
        host,
        frame,
        table,
        revision,
        ..
    } = setup();
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let placed = run(
        "set_fixture_setup",
        json!({ "expected_revision": revision, "name": "Setup A", "table": table, "frame": frame,
        "position_mm": [75, 75], "notes": "Rails down",
        "fixtures": [
            { "mark": "F1", "fixture": "Peg Ø50", "hole": [0, 1], "notes": "Left outside" },
            { "mark": "F2", "fixture": "Peg Ø50", "hole": [0, 6], "height_mm": 45 },
            { "mark": "F3", "fixture": "Stop 2×1", "hole": [3, 0] },
        ] }),
    )
    .unwrap();
    assert!(
        placed["scope"]
            .as_str()
            .unwrap()
            .contains("authored setup guidance")
    );
    assert_eq!(placed["members"].as_array().unwrap().len(), 4);
    let fixtures = placed["fixtures"].as_array().unwrap();
    assert_eq!(fixtures.len(), 3);
    near(&fixtures[0]["center_mm"][0], 50.);
    near(&fixtures[0]["center_mm"][1], 150.);
    near(&fixtures[1]["height_mm"], 45.);
    assert_eq!(fixtures[0]["contacts"][0]["name"], "Rail 4");
    near(&fixtures[0]["contacts"][0]["gap_mm"], 0.);
    // The stop's top face at y = 75 meets Rail 1's outside face.
    assert_eq!(fixtures[2]["contacts"][0]["name"], "Rail 1");
    assert_eq!(fixtures[2]["placed_by"], "authored");
    assert_eq!(placed["objective"]["missing_contacts"], 5);
    assert!(placed["findings"].as_array().unwrap().is_empty());
    let setup_id = placed["setup"].clone();

    // Read back unchanged.
    let report = run("fixture_report", json!({ "setup": setup_id })).unwrap();
    assert_eq!(report["fixtures"], placed["fixtures"]);
    assert_eq!(report["setup_name"], "Setup A");

    // An impossible setup is refused and the document stays as it was.
    let refused = run(
        "set_fixture_setup",
        json!({ "expected_revision": placed["revision"], "setup": setup_id, "name": "Setup A",
        "table": table, "frame": frame, "position_mm": [75, 75],
        "fixtures": [
            { "mark": "F1", "fixture": "Peg Ø50", "hole": [0, 1] },
            { "mark": "F2", "fixture": "Peg Ø50", "hole": [0, 1] },
        ] }),
    )
    .unwrap_err();
    assert!(
        refused.to_string().contains("both use hole (0, 1)"),
        "{refused}"
    );
    let info = run("document_info", json!({})).unwrap();
    assert_eq!(info["revision"], placed["revision"]);
    let unknown = run(
        "set_fixture_setup",
        json!({ "expected_revision": placed["revision"], "name": "B", "table": table,
        "frame": frame, "position_mm": [0, 0],
        "fixtures": [{ "mark": "F1", "fixture": "Clamp", "hole": [0, 1] }] }),
    )
    .unwrap_err();
    assert!(
        unknown.to_string().contains("no fixture type Clamp"),
        "{unknown}"
    );
}

#[test]
fn the_solver_places_fixtures_and_the_plan_goes_on_a_drawing_page() {
    let Setup {
        host,
        frame,
        table,
        revision,
        book,
        page,
    } = setup();
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let placed = run(
        "set_fixture_setup",
        json!({ "expected_revision": revision, "name": "Setup A", "table": table, "frame": frame,
        "position_mm": [75, 75],
        "fixtures": [{ "mark": "A1", "fixture": "Peg Ø50", "hole": [0, 1], "notes": "Authored" }] }),
    )
    .unwrap();
    let setup_id = placed["setup"].clone();
    // A preview reports the solution and changes nothing.
    let preview = run(
        "solve_fixtures",
        json!({ "expected_revision": placed["revision"], "setup": setup_id, "preview": true }),
    )
    .unwrap();
    assert_eq!(preview["revision"], placed["revision"]);
    assert_eq!(preview["missing_contacts"], 0);
    assert!(
        preview["objective_definition"]
            .as_str()
            .unwrap()
            .starts_with("Lexicographic")
    );
    assert!(preview["scope"].as_str().unwrap().contains("No distortion"));
    let report = run("fixture_report", json!({ "setup": setup_id })).unwrap();
    assert_eq!(report["fixtures"].as_array().unwrap().len(), 1);
    // Solved and committed: the authored peg stays first.
    let solved = run(
        "solve_fixtures",
        json!({ "expected_revision": placed["revision"], "setup": setup_id }),
    )
    .unwrap();
    assert_eq!(solved["missing_contacts"], 0);
    near(&solved["total_gap_mm"], 0.);
    let fixtures = solved["fixtures"].as_array().unwrap();
    assert_eq!(fixtures[0]["mark"], "A1");
    assert_eq!(fixtures[0]["placed_by"], "authored");
    assert!(fixtures[1..].iter().all(|f| f["placed_by"] == "solver"));
    assert_eq!(
        fixtures.len(),
        1 + solved["added"].as_u64().unwrap() as usize
    );

    // The plan at 1:5 on the A3 page; placing it again replaces it.
    let args = json!({ "expected_revision": solved["revision"], "drawing": book, "page": page,
        "setup": setup_id, "origin_mm": [20, 190], "scale": 0.2, "table_mm": [20, 200] });
    let plan = run("place_fixture_plan", args.clone()).unwrap();
    let count = plan["annotations"].as_u64().unwrap() as usize;
    let mut again = args;
    again["expected_revision"] = plan["revision"].clone();
    let plan = run("place_fixture_plan", again).unwrap();
    let document = host.document();
    let pages = multicad_core::drawings::read(
        &document,
        multicad_core::document::EntityId::parse(&book).unwrap(),
    )
    .unwrap()
    .pages;
    assert_eq!(pages[0].annotations.len(), count);
    assert!(
        plan["scope"]
            .as_str()
            .unwrap()
            .contains("authored setup guidance")
    );
    // A plan that does not fit on the paper is refused; the page is kept.
    let before = host.document();
    let refused = run(
        "place_fixture_plan",
        json!({ "expected_revision": plan["revision"], "drawing": book, "page": page,
        "setup": setup_id, "origin_mm": [20, 190], "scale": 1.0, "table_mm": [20, 200] }),
    );
    assert!(refused.is_err());
    assert_eq!(host.document(), before);
}

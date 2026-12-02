//! CAD-439: external control builds frames through the same frame edits and
//! transaction as the UI, and reads the same measured cut list with mass.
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
            id: "mcp:frames".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn near(v: &Value, expected: f64) {
    let v = v.as_f64().unwrap_or_else(|| panic!("not a number: {v}"));
    assert!(
        (v - expected).abs() <= 1e-6 * expected.abs().max(1.),
        "{v} != {expected}"
    );
}
fn mm(value: f64) -> Value {
    json!({ "value": value, "unit": "mm" })
}
fn member<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .unwrap_or_else(|| panic!("no member {name}"))
}

#[test]
fn mcp_draws_a_mitred_rectangle_adds_legs_and_reads_the_cut_list_with_mass() {
    // A steel Material with a density, so the cut list reports mass.
    let mut session =
        multicad_core::commands::Session::new(Document::new("MCP frames").unwrap()).unwrap();
    let steel = multicad_core::document::Entity::new(
        "S235 steel",
        multicad_core::document::EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let material = steel.id.to_string();
    let prepared = session
        .prepare(multicad_core::commands::Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Add steel".into(),
            edits: vec![multicad_core::document::Mutation::Insert(steel)],
        })
        .unwrap();
    session.commit(prepared).unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(session.document().clone()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    run(
        "set_parameter",
        json!({ "expected_revision": 0, "name": "width", "expression": "1000", "unit": "mm" }),
    )
    .unwrap();
    let shs = run(
        "create_profile_stock",
        json!({ "expected_revision": 1, "name": "SHS 40×40×2", "material": material,
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap();
    let revision = shs["revision"].clone();
    let shs = shs["stock"].clone();

    let frame = run(
        "create_frame",
        json!({ "expected_revision": revision, "name": "Table", "stock": shs, "side": "inner",
        "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": { "expression": "=$width", "unit": "mm" }, "angle_deg": 0 },
            { "length": mm(600.), "angle_deg": 90 },
            { "length": { "expression": "=$width", "unit": "mm" }, "angle_deg": 180 },
        ],
        "close": true, "name_prefix": "Rail" }),
    )
    .unwrap();
    assert_eq!(frame["members"], 4);
    let list = run("weldment_cut_list", json!({})).unwrap();
    let area = 1600. - 36. * 36.;
    for (name, length) in [
        ("Rail 1", 1000.),
        ("Rail 2", 600.),
        ("Rail 3", 1000.),
        ("Rail 4", 600.),
    ] {
        let r = member(&list, name);
        near(&r["length_mm"], length);
        assert_eq!(r["start"]["treatment"], "miter", "{name}");
        near(&r["start"]["angle_deg"], 45.);
        assert_eq!(r["start"]["long_point"]["face"], "-x");
        assert_eq!(r["path"]["frame"], frame["frame"]);
        near(&r["volume_mm3"], area * (length - 40.));
        near(&r["mass_kg"], area * (length - 40.) * 1e-9 * 7850.);
    }

    // Four legs from the corners, 700 mm down along the normal.
    let corners: Vec<Value> = frame["frame_members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["start"].clone())
        .collect();
    let operations: Vec<Value> = corners
        .iter()
        .map(|c| {
            json!({ "op": "add_chain", "from_node": c,
            "segments": [{ "length": mm(0.), "angle_deg": 0, "rise": mm(-700.) }] })
        })
        .collect();
    let edited = run(
        "edit_frame",
        json!({ "expected_revision": frame["revision"], "frame": frame["frame"], "stock": shs,
        "operations": operations, "name_prefix": "Leg" }),
    )
    .unwrap();
    assert_eq!(edited["members"], 8);
    let list = run("weldment_cut_list", json!({})).unwrap();
    for i in 5..=8 {
        let leg = member(&list, &format!("Leg {i}"));
        near(&leg["length_mm"], 720.);
        near(&leg["volume_mm3"], area * 720.);
    }
    near(&member(&list, "Rail 1")["length_mm"], 920.);

    // An override that cannot apply is refused with the reason; nothing
    // changes.
    let before = host.document();
    let e = run(
        "edit_frame",
        json!({ "expected_revision": edited["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": corners[0], "kind": "miter",
            "through": frame["frame_members"][0]["member"] }] }),
    )
    .unwrap_err();
    assert!(
        e.message.contains("A mitre has no through member"),
        "{}",
        e.message
    );
    assert_eq!(host.document(), before);

    // A leg corner built as rails mitred over the leg: the same transaction
    // as the Frame tool's corner dropdown.
    let operations: Vec<Value> = corners
        .iter()
        .map(|c| json!({ "op": "set_joint", "node": c, "corner": "mitre_on_leg" }))
        .collect();
    let cornered = run(
        "edit_frame",
        json!({ "expected_revision": edited["revision"], "frame": frame["frame"],
        "operations": operations }),
    )
    .unwrap();
    let list = run("weldment_cut_list", json!({})).unwrap();
    near(&member(&list, "Rail 1")["length_mm"], 1000.);
    assert_eq!(member(&list, "Rail 1")["start"]["treatment"], "miter");
    for i in 5..=8 {
        near(&member(&list, &format!("Leg {i}"))["length_mm"], 680.);
    }

    // Split Rail 1 at a station and merge it back: the same transactions
    // as the Frame tool's joint editor.
    let rail = frame["frame_members"][0]["member"].clone();
    let station = run(
        "edit_frame",
        json!({ "expected_revision": cornered["revision"], "frame": frame["frame"],
        "operations": [{ "op": "add_station", "member": rail, "distance": mm(400.) }] }),
    )
    .unwrap();
    let node = station["created_stations"][0].clone();
    let split = run(
        "edit_frame",
        json!({ "expected_revision": station["revision"], "frame": frame["frame"], "stock": shs,
        "operations": [{ "op": "split_member", "member": rail, "node": node }],
        "name_prefix": "Rail half" }),
    )
    .unwrap();
    assert_eq!(split["members"], 9);
    let list = run("weldment_cut_list", json!({})).unwrap();
    // Rail 1 keeps its member to the station; the new half continues.
    near(&member(&list, "Rail 1")["length_mm"], 400.);
    assert_eq!(member(&list, "Rail 1")["path"]["member"], rail);
    assert!(member(&list, "Rail half 9")["length_mm"].as_f64().unwrap() > 400.);
    let merged = run(
        "edit_frame",
        json!({ "expected_revision": split["revision"], "frame": frame["frame"],
        "operations": [{ "op": "merge_members", "keep": rail,
            "remove": split["created_members"][0] }] }),
    )
    .unwrap();
    assert_eq!(merged["members"], 8);
    let list = run("weldment_cut_list", json!({})).unwrap();
    near(&member(&list, "Rail 1")["length_mm"], 1000.);
}

/// CAD-442: an item Line 8 rectangle gets the same fastener joints through
/// MCP as in the UI, and `set_joint` changes them.
#[test]
fn mcp_shows_and_changes_the_fasteners_of_a_line_8_frame() {
    use multicad_core::{
        document::{Entity, EntityData, EntityId, Mutation},
        materials::{LibraryDefinition, ProfileShape, Stock, StockKind},
    };
    let mut session =
        multicad_core::commands::Session::new(Document::new("MCP Line 8").unwrap()).unwrap();
    let aluminium = Entity::new(
        "Aluminium",
        EntityData::Material {
            density_kg_m3: Some(2700.),
            color_rgba: [160, 165, 170, 255],
            section_hatch: None,
        },
    );
    let stock = LibraryDefinition::Stock(Stock {
        material: aluminium.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "item 0.0.026.03".into(),
            length_mm: 6000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: None,
            shape: ProfileShape::ItemLine8_40x40,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "Line 8 40×40")
    .unwrap();
    let stock_id = stock.id.to_string();
    let prepared = session
        .prepare(multicad_core::commands::Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Line 8 stock".into(),
            edits: vec![Mutation::Insert(aluminium), Mutation::Insert(stock)],
        })
        .unwrap();
    session.commit(prepared).unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(session.document().clone()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let frame = run(
        "create_frame",
        json!({ "expected_revision": 0, "name": "Line 8 frame", "stock": stock_id,
        "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": mm(1000.), "angle_deg": 0 },
            { "length": mm(600.), "angle_deg": 90 },
            { "length": mm(1000.), "angle_deg": 180 },
        ],
        "close": true, "name_prefix": "Rail" }),
    )
    .unwrap();
    let joints = frame["joints"].as_array().unwrap();
    assert_eq!(joints.len(), 4);
    for joint in joints {
        assert_eq!(joint["kind"], "butt");
        assert!(joint["problem"].is_null(), "{joint}");
        let fasteners = joint["fasteners"].as_array().unwrap();
        assert_eq!(fasteners.len(), 1);
        assert_eq!(fasteners[0]["fastener"], "universal_end");
        assert!(fasteners[0]["connection"].is_string());
    }
    let list = run("weldment_cut_list", json!({})).unwrap();
    for (name, length) in [
        ("Rail 1", 1040.),
        ("Rail 2", 560.),
        ("Rail 3", 1040.),
        ("Rail 4", 560.),
    ] {
        near(&member(&list, name)["length_mm"], length);
    }

    // Remove one fastener and choose an angle bracket at another.
    let nodes = frame["nodes"].as_array().unwrap().clone();
    let edited = run(
        "edit_frame",
        json!({ "expected_revision": frame["revision"], "frame": frame["frame"],
        "operations": [
            { "op": "set_joint", "node": nodes[0], "fastener": "none" },
            { "op": "set_joint", "node": nodes[1], "fastener": "angle_bracket" },
        ] }),
    )
    .unwrap();
    let joint = |node: &Value| {
        edited["joints"]
            .as_array()
            .unwrap()
            .iter()
            .find(|j| j["node"] == *node)
            .unwrap()
            .clone()
    };
    let removed = joint(&nodes[0]);
    assert_eq!(removed["overridden"], true);
    assert_eq!(removed["fasteners"][0]["fastener"], "none");
    assert!(removed["fasteners"][0]["connection"].is_null());
    assert_eq!(
        joint(&nodes[1])["fasteners"][0]["fastener"],
        "angle_bracket"
    );
    assert_eq!(
        joint(&nodes[2])["fasteners"][0]["fastener"],
        "universal_end"
    );
    // An override that cannot apply is refused with the reason.
    let error = run(
        "edit_frame",
        json!({ "expected_revision": edited["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": nodes[2], "kind": "miter" }] }),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("Slot profiles butt with a fastener"),
        "{error}"
    );
}

/// CAD-444: MCP sets the new joint kinds through the same `set_joint`
/// transaction as the Frame tool, and the cut list reports the treatment.
#[test]
fn mcp_notches_an_angle_corner_and_reads_the_treatment_in_the_cut_list() {
    let mut session =
        multicad_core::commands::Session::new(Document::new("MCP notch").unwrap()).unwrap();
    let steel = multicad_core::document::Entity::new(
        "S235 steel",
        multicad_core::document::EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let material = steel.id.to_string();
    let prepared = session
        .prepare(multicad_core::commands::Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Add steel".into(),
            edits: vec![multicad_core::document::Mutation::Insert(steel)],
        })
        .unwrap();
    session.commit(prepared).unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(session.document().clone()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let angle = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "L 40×40×4", "material": material,
        "shape": "angle", "width_mm": 40, "height_mm": 40, "wall_mm": 4 }),
    )
    .unwrap();
    let frame = run(
        "create_frame",
        json!({ "expected_revision": angle["revision"], "name": "Corner", "stock": angle["stock"],
        "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": mm(500.), "angle_deg": 0 },
            { "length": mm(300.), "angle_deg": 90 },
        ],
        "name_prefix": "Rail" }),
    )
    .unwrap();
    let corner = frame["frame_members"][1]["start"].clone();
    let notched = run(
        "edit_frame",
        json!({ "expected_revision": frame["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": corner, "kind": "notch" }] }),
    )
    .unwrap();
    let joint = notched["joints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["node"] == corner)
        .unwrap();
    assert_eq!(joint["kind"], "notch");
    let list = run("weldment_cut_list", json!({})).unwrap();
    let area = 40. * 4. + 36. * 4.;
    let rail = member(&list, "Rail 1");
    assert_eq!(rail["end"]["treatment"], "notch");
    near(&rail["length_mm"], 520.);
    near(&rail["volume_mm3"], area * 520. - 36. * 4. * 40.);
    let other = member(&list, "Rail 2");
    assert_eq!(other["start"]["treatment"], "notch");
    near(&other["length_mm"], 316.);
    near(&other["volume_mm3"], area * 316.);

    // A butt of the angles cannot be bevelled yet: refused with the reason.
    let e = run(
        "edit_frame",
        json!({ "expected_revision": notched["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": corner, "kind": "butt",
            "prep": { "groove": "bevel", "angle_deg": 30 } }] }),
    )
    .unwrap_err();
    assert!(e.message.contains("rectangular tubes"), "{}", e.message);

    // An overlap of the two centred angles intersects: refused, unchanged.
    let before = host.document();
    let e = run(
        "edit_frame",
        json!({ "expected_revision": notched["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": corner, "kind": "overlap" }] }),
    )
    .unwrap_err();
    assert!(e.message.contains("side by side"), "{}", e.message);
    assert_eq!(host.document(), before);
}

/// CAD-444: MCP sets a weld preparation and a weld record on a frame node;
/// the cut list and the weld schedule report the preparation.
#[test]
fn mcp_bevels_a_mitre_for_a_v_groove_and_lists_its_weld() {
    let (host, material) = steel_host("MCP prep");
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let shs = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "SHS 40×40×2", "material": material,
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap();
    let frame = run(
        "create_frame",
        json!({ "expected_revision": shs["revision"], "name": "Corner", "stock": shs["stock"],
        "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": mm(500.), "angle_deg": 0 },
            { "length": mm(300.), "angle_deg": 90 },
        ],
        "name_prefix": "Rail" }),
    )
    .unwrap();
    let corner = frame["frame_members"][1]["start"].clone();
    run(
        "edit_frame",
        json!({ "expected_revision": frame["revision"], "frame": frame["frame"],
        "operations": [{ "op": "set_joint", "node": corner, "weld": true,
            "prep": { "groove": "v", "angle_deg": 30, "land": mm(0.5) } }] }),
    )
    .unwrap();
    let list = run("weldment_cut_list", json!({})).unwrap();
    for (name, end) in [("Rail 1", "end"), ("Rail 2", "start")] {
        let r = member(&list, name);
        assert_eq!(r[end]["treatment"], "miter", "{name}");
        assert_eq!(r[end]["prep"]["groove"], "v", "{name}");
        near(&r[end]["prep"]["angle_deg"], 30.);
        near(&r[end]["prep"]["land_mm"], 0.5);
    }
    let schedule = run("weld_schedule", json!({})).unwrap();
    let welds = schedule["welds"].as_array().unwrap();
    assert_eq!(welds.len(), 1, "{schedule}");
    assert_eq!(welds[0]["joint"], "miter");
    assert_eq!(welds[0]["symbol"], "VGroove");
    assert_eq!(welds[0]["prep"]["groove"], "v");
    assert_eq!(welds[0]["connection"], frame["frame"]);
}

/// A headless host on the Rust backend holding one steel Material.
fn steel_host(name: &str) -> (Headless, String) {
    let mut session = multicad_core::commands::Session::new(Document::new(name).unwrap()).unwrap();
    let steel = multicad_core::document::Entity::new(
        "S235 steel",
        multicad_core::document::EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let material = steel.id.to_string();
    let prepared = session
        .prepare(multicad_core::commands::Request {
            expected_revision: 0,
            actor: Actor::local(Channel::Ui),
            label: "Add steel".into(),
            edits: vec![multicad_core::document::Mutation::Insert(steel)],
        })
        .unwrap();
    session.commit(prepared).unwrap();
    (
        Headless::with_geometry_backend(
            Workspace::new(session.document().clone()).unwrap(),
            None,
            false,
            multicad_model::GeometryBackend::Rust,
        ),
        material,
    )
}

/// CAD-444: MCP adds a gusset and an end cap from Project sheet stock; the
/// cut list lists them as plates.
#[test]
fn mcp_adds_a_gusset_and_an_end_cap_of_sheet_stock() {
    let (host, material) = steel_host("MCP plates");
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let shs = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "SHS 40×40×2", "material": material,
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap();
    let sheet = run(
        "create_sheet_stock",
        json!({ "expected_revision": shs["revision"], "name": "Plate 5 mm", "material": material,
        "thickness_mm": 5, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 5, "k_factor": 0.44 }),
    )
    .unwrap();
    let frame = run(
        "create_frame",
        json!({ "expected_revision": sheet["revision"], "name": "Corner", "stock": shs["stock"],
        "start": { "u": mm(0.), "v": mm(0.) },
        "segments": [
            { "length": mm(500.), "angle_deg": 0 },
            { "length": mm(300.), "angle_deg": 90 },
        ],
        "name_prefix": "Rail" }),
    )
    .unwrap();
    let corner = frame["frame_members"][1]["start"].clone();
    let free = frame["frame_members"][1]["end"].clone();
    run(
        "edit_frame",
        json!({ "expected_revision": frame["revision"], "frame": frame["frame"],
        "operations": [
            { "op": "set_joint", "node": corner,
              "gusset": { "stock": sheet["stock"], "leg": mm(80.) } },
            { "op": "set_joint", "node": free, "end_cap": { "stock": sheet["stock"] } },
        ] }),
    )
    .unwrap();
    let list = run("weldment_cut_list", json!({})).unwrap();
    let plates = list["plates"].as_array().unwrap();
    assert_eq!(plates.len(), 2, "{list}");
    let gusset = plates.iter().find(|p| p["kind"] == "gusset").unwrap();
    assert_eq!(gusset["stock"], sheet["stock"]);
    near(&gusset["volume_mm3"], 80. * 80. / 2. * 5.);
    let cap = plates.iter().find(|p| p["kind"] == "end cap").unwrap();
    near(&cap["volume_mm3"], 40. * 40. * 5.);
    near(&cap["thickness_mm"], 5.);
}

/// CAD-444: a stored tab-and-slot connection through MCP; the cut list
/// reports the tabbed end and the slots through the rail.
#[test]
fn mcp_connects_a_tab_and_slot_tee_and_lists_the_slots() {
    let (host, material) = steel_host("MCP tab and slot");
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let big = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "SHS 40×40×2", "material": material,
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap();
    let small = run(
        "create_profile_stock",
        json!({ "expected_revision": big["revision"], "name": "SHS 30×30×2", "material": material,
        "shape": "rectangular", "width_mm": 30, "height_mm": 30, "wall_mm": 2 }),
    )
    .unwrap();
    let rail = run(
        "create_members",
        json!({ "expected_revision": small["revision"], "stock": big["stock"],
        "segments": [{ "name": "Rail", "start_mm": [0, 0, 0], "end_mm": [800, 0, 0] }] }),
    )
    .unwrap();
    let branch = run(
        "create_members",
        json!({ "expected_revision": rail["revision"], "stock": small["stock"],
        "segments": [{ "name": "Branch", "start_mm": [400, 0, 0], "end_mm": [400, 500, 0] }] }),
    )
    .unwrap();
    run(
        "connect_members",
        json!({ "expected_revision": branch["revision"], "name": "Tab", "kind": "tab_slot",
        "members": [branch["parts"][0]["part"], rail["parts"][0]["part"]], "gap": mm(0.5) }),
    )
    .unwrap();
    let list = run("weldment_cut_list", json!({})).unwrap();
    let b = member(&list, "Branch");
    assert_eq!(b["start"]["treatment"], "tab and slot");
    near(&b["length_mm"], 482.);
    let r = member(&list, "Rail");
    let slots = r["slots"].as_array().unwrap();
    assert_eq!(slots.len(), 2);
    near(&slots[0]["depth_mm"], 2.);
    near(
        &r["volume_mm3"],
        (1600. - 36. * 36.) * 800. - 2. * 14. * 3. * 2.,
    );
}

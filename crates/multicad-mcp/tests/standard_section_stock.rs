//! CAD-445: external control lists the standard EN 10365 sizes and creates
//! stock from one by its designation, through the same typed stock as the
//! UI. The table fills every dimension, the radii and the designation;
//! members of it are the exact tabulated section; unknown sizes, the wrong
//! shape and conflicting dimensions are refused without changing anything.
use multicad_core::{
    commands::{Actor, Channel},
    document::Document,
    materials::{StockKind, table_size},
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
            id: "mcp:standard-sections".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[test]
fn mcp_lists_standard_sizes_and_creates_exact_stock_from_a_designation() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Standard sections").unwrap()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);

    let all = run("list_standard_sections", json!({})).unwrap();
    let sizes = all["sizes"].as_array().unwrap();
    assert_eq!(sizes.len(), 97);
    let ipe = sizes
        .iter()
        .find(|s| s["designation"] == "IPE 100")
        .unwrap();
    assert_eq!(ipe["shape"], "beam");
    assert_eq!(ipe["root_radius_mm"], 7.);
    assert_eq!(
        ipe["description"],
        "I beam 100 mm deep, 55 mm wide, root radius R7 mm"
    );
    assert!(ipe["source_url"].as_str().unwrap().starts_with("https://"));
    let channels = run("list_standard_sections", json!({ "shape": "channel" })).unwrap();
    let channels = channels["sizes"].as_array().unwrap();
    assert_eq!(channels.len(), 31);
    let upn = channels
        .iter()
        .find(|s| s["designation"] == "UPN 100")
        .unwrap();
    assert_eq!(
        (
            upn["toe_radius_mm"].clone(),
            upn["flange_taper_percent"].clone()
        ),
        (json!(4.5), json!(8.))
    );
    assert!(run("list_standard_sections", json!({ "shape": "tee" })).is_err());

    // "HEA 200" is the older spelling of HE 200 A; the table fills the rest.
    let created = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "Light H beam", "material_name": "S235",
        "shape": "beam", "standard_size": "HEA 200" }),
    )
    .unwrap();
    assert_eq!(created["standard_size"], "HE 200 A");
    let material = created["material"].clone();
    let document = host.document();
    let stock = document
        .entities()
        .find(|e| e.name == "Light H beam")
        .unwrap();
    let definition = multicad_core::materials::read(stock).unwrap().unwrap();
    let multicad_core::materials::LibraryDefinition::Stock(stock) = definition else {
        panic!("stock")
    };
    assert_eq!(
        stock.specification,
        table_size("HE 200 A").unwrap().specification(6000.)
    );
    let StockKind::Profile { designation, .. } = &stock.specification else {
        unreachable!()
    };
    assert_eq!(designation, "HE 200 A");

    // Refusals change nothing.
    let before = host.document();
    for (arguments, needle) in [
        (
            json!({ "shape": "beam", "standard_size": "IPE 110" }),
            "\"IPE 110\" is not a standard size",
        ),
        (
            json!({ "shape": "channel", "standard_size": "IPE 100" }),
            "IPE 100 is an I/H beam section; give shape \"beam\"",
        ),
        (
            json!({ "shape": "channel", "standard_size": "UPN 100", "web_mm": 5 }),
            "web_mm of UPN 100 is 6 mm; omit it or give the same value",
        ),
        (
            json!({ "shape": "channel", "standard_size": "UPN 100", "corner_radius_mm": 2 }),
            "Standard sizes have their own root radii",
        ),
    ] {
        let mut arguments = arguments;
        arguments["expected_revision"] = json!(1);
        arguments["name"] = json!("Refused");
        arguments["material"] = material.clone();
        let e = run("create_profile_stock", arguments).unwrap_err();
        assert!(e.message.contains(needle), "{}", e.message);
        assert_eq!(host.document(), before);
    }

    // Matching dimensions are accepted; a member is the exact section.
    let upn = run(
        "create_profile_stock",
        json!({ "expected_revision": 1, "name": "UPN 100", "material": material,
        "shape": "channel", "standard_size": "UPN 100", "height_mm": 100, "bar_length_mm": 12000 }),
    )
    .unwrap()["stock"]
        .clone();
    run(
        "create_members",
        json!({ "expected_revision": 2, "stock": upn,
        "segments": [{ "name": "Channel", "start_mm": [0, 0, 0], "end_mm": [600, 0, 0] }] }),
    )
    .unwrap();
    let list = run("weldment_cut_list", json!({})).unwrap();
    let member = &list["members"][0];
    assert_eq!(member["issues"], json!([]));
    let row = table_size("UPN 100").unwrap();
    let volume = member["volume_mm3"].as_f64().unwrap();
    // The exact section: the tabulated area within its rounding.
    assert!(
        (volume / 600. - row.area_cm2 * 100.).abs() <= row.area_rounding_mm2(),
        "{}",
        volume / 600.
    );
}

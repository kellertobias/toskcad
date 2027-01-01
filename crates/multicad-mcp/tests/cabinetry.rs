//! External control creates panel stock, builds and edits a carcass, adds a
//! banded panel and a stack, reads the cut list, and is refused for a
//! carcass that cannot be built without changing the document.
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
            id: "mcp:cabinetry".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn mm(v: f64) -> Value {
    json!({ "value": v, "unit": "mm" })
}
fn panel<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["panels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no panel {name}"))
}

fn review_project(name: &str, document: Document) {
    let Ok(directory) = std::env::var("MULTICAD_CABINET_REVIEW") else {
        return;
    };
    std::fs::create_dir_all(&directory).unwrap();
    let mut file = std::fs::File::create(std::path::Path::new(&directory).join(name)).unwrap();
    multicad_core::project_file::write(
        &multicad_core::project_file::ProjectFile::new(document).unwrap(),
        &mut file,
        Default::default(),
    )
    .unwrap();
}

#[test]
fn mcp_create_paneling_builds_one_component_with_a_centered_native_course() {
    let host = Headless::new(
        Workspace::new(Document::new("Paneling").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name, args| dispatch(&host, &call(), name, args);
    let stock = run(
        "create_panel_stock",
        json!({
            "expected_revision": 0, "name": "Board", "material_name": "OSB",
            "thickness_mm": 19, "sheet_length_mm": 2200, "sheet_width_mm": 350,
        }),
    )
    .unwrap()["stock"]
        .clone();
    let args = json!({
        "expected_revision": 1, "name": "Shop wall", "stock": stock,
        "plane": "xz", "width_mm": 1500, "height_mm": 640, "stagger": true,
    });
    let before = host.document();
    let mut invalid = args.clone();
    invalid["width_mm"] = json!(-10);
    assert!(run("create_paneling", invalid).is_err());
    assert_eq!(host.document(), before);

    let outcome = run("create_paneling", args).unwrap();
    assert_eq!(outcome["revision"], 2);
    assert_eq!(outcome["native_geometry_checked"], true);
    let pieces = outcome["pieces"].as_array().unwrap();
    assert_eq!(pieces.len(), 3);
    assert_eq!(pieces[1]["layout"]["cover_length_mm"], 750.);
    assert_eq!(pieces[2]["layout"]["u_mm"], 750.);
    assert_eq!(pieces[1]["layout"]["factory_edges"][0], Value::Null);
    assert_eq!(pieces[2]["layout"]["factory_edges"][1], Value::Null);
    let component: multicad_core::document::EntityId =
        serde_json::from_value(outcome["component"].clone()).unwrap();
    assert_eq!(host.document().hierarchy().members[&component].len(), 6);
}

#[test]
fn mcp_cabinet_columns_span_fronts_and_preserve_layout_on_edit() {
    let host = Headless::new(
        Workspace::new(Document::new("Wardrobe").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name, args| dispatch(&host, &call(), name, args);
    let stock = run(
        "create_panel_stock",
        json!({
            "expected_revision":0, "name":"Ply", "material_name":"Birch",
            "thickness_mm":18, "sheet_length_mm":2500, "sheet_width_mm":1250
        }),
    )
    .unwrap()["stock"]
        .clone();
    let mut args = json!({
        "expected_revision":1, "name":"Wardrobe", "width":mm(1536.),
        "height":mm(2016.), "depth":mm(600.), "stock":stock, "back":"none",
        "cabinet":{
            "toe_clearance":mm(80.), "shelf_stock":stock, "shelves":[], "columns":3,
            "compartments":[
                {"bay":0,"span":2,"doors":2,"left_percent":200./3.,
                 "lip":"left","hinge":"piano","rail_drop_mm":80},
                {"bay":0,"column":2,"doors":1,"right_hinge":true,"drawers":3}
            ]
        }
    });
    let create = run("set_carcass", args.clone()).unwrap();
    assert_eq!(create["columns"], 3);
    assert_eq!(create["compartments"][0]["hinge"], "piano");
    assert_eq!(create["compartments"][1]["hinge"], "swing");
    let fittings = create["fittings"].as_array().unwrap();
    for label in [
        "piano hinge",
        "left door meeting lip",
        "clothes rail",
        "slide",
    ] {
        assert!(
            fittings
                .iter()
                .any(|f| f["name"].as_str().unwrap().contains(label)),
            "{label}"
        );
    }
    let list = run("cut_list", json!({})).unwrap();
    let left = panel(&list, "Wardrobe Base opening left door");
    let right = panel(&list, "Wardrobe Base opening right door");
    // Doors are cut with vertical grain, so the across-grain width comes second.
    let width = |leaf: &Value| leaf["finished_mm"][1].as_f64().unwrap();
    assert!((width(left) - 2. * width(right)).abs() < 1e-6);
    assert_eq!(
        list["panels"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["name"].as_str().unwrap().contains("divider"))
            .count(),
        1
    );

    // Omit both fields while resizing. Replaying only the editor's shelf data
    // must not collapse the wardrobe back to one column or replace its rails.
    args["carcass"] = create["carcass"].clone();
    args["expected_revision"] = create["revision"].clone();
    args["width"] = mm(1600.);
    let cabinet = args["cabinet"].as_object_mut().unwrap();
    cabinet.remove("columns");
    cabinet.remove("compartments");
    let resized = run("set_carcass", args.clone()).unwrap();
    assert_eq!(resized["columns"], 3);
    assert_eq!(resized["compartments"], create["compartments"]);
    assert_eq!(resized["fittings"], create["fittings"]);

    // The pair now covers two still-divided columns and the drawer spans
    // the whole width in a second edit, without changing the owner ID.
    args["expected_revision"] = resized["revision"].clone();
    args["cabinet"]["compartments"] = json!([
        {"bay":0,"span":2,"keep_dividers":true,"doors":2,"hinge":"swing","lip":"right"}
    ]);
    let changed = run("set_carcass", args.clone()).unwrap();
    let list = run("cut_list", json!({})).unwrap();
    let l = panel(&list, "Wardrobe Base opening left door");
    let r = panel(&list, "Wardrobe Base opening right door");
    assert_eq!(l["part"], left["part"]);
    assert_eq!(r["part"], right["part"]);
    assert!((width(l) - width(r)).abs() < 1e-6);
    assert!(
        changed["fittings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| !f["name"].as_str().unwrap().contains("rail")
                && !f["name"].as_str().unwrap().contains("piano"))
    );
    args["expected_revision"] = changed["revision"].clone();
    args["cabinet"]["compartments"] = json!([{"bay":0,"span":3,"drawers":2}]);
    let drawers = run("set_carcass", args.clone()).unwrap();
    assert_eq!(drawers["carcass"], create["carcass"]);
    let list = run("cut_list", json!({})).unwrap();
    let front = panel(&list, "Wardrobe Base opening drawer 1 front");
    assert!((front["finished_mm"][0].as_f64().unwrap() - 1560.).abs() < 1e-6);

    // A continuous drawer cannot pass through a partition. Invalid changes
    // leave the cabinet and revision unchanged.
    let before = host.document();
    args["expected_revision"] = drawers["revision"].clone();
    for invalid in [
        json!([{"bay":0,"span":3,"drawers":1,"keep_dividers":true}]),
        json!([{"bay":0,"span":2},{"bay":0,"column":1,"doors":1}]),
        json!([{"bay":0,"column":2,"span":2}]),
        json!([{"bay":0,"doors":1,"lip":"left"}]),
        json!([{"bay":0,"doors":2,"left_percent":100}]),
        json!([{"bay":0,"doors":1,"hinge":"invalid"}]),
    ] {
        args["cabinet"]["compartments"] = invalid;
        assert!(run("set_carcass", args.clone()).is_err(), "{args}");
        assert_eq!(host.document(), before);
    }
    assert_eq!(
        run("document_info", json!({})).unwrap()["revision"],
        drawers["revision"]
    );
}

#[test]
fn mcp_explicit_cabinet_preserves_rows_and_drives_mixed_support_and_joinery() {
    let host = Headless::new(
        Workspace::new(Document::new("Cabinet review").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, args: Value| dispatch(&host, &call(), name, args);
    let mut stocks = vec![];
    for (revision, name, thickness) in [(0, "Birch 18", 18), (1, "HDF 6", 6), (2, "Birch 24", 24)] {
        stocks.push(run("create_panel_stock",json!({"expected_revision":revision,"name":name,"material_name":name,"thickness_mm":thickness,"sheet_length_mm":2500,"sheet_width_mm":1250})).unwrap()["stock"].clone());
    }
    review_project("stock-only.tcd", host.document());
    let mut args = json!({"expected_revision":3,"name":"Configured cabinet","width":mm(800.),"height":mm(2000.),"depth":mm(600.),"stock":stocks[0],"back":"inset","back_stock":stocks[1],"back_recess":mm(10.),"shelf_setback":mm(20.),"shelf_clearance":mm(1.),
    "cabinet":{"toe_clearance":mm(100.),"shelf_stock":stocks[0],"joinery":"dowels","shelves":[
        {"key":0,"underside":mm(500.),"depth":mm(420.),"support":{"kind":"fixed"}},
        {"key":3,"depth":mm(350.),"stock":stocks[1],"support":{"kind":"system32","level":28}}
    ]}});
    let created = run("set_carcass", args.clone()).unwrap();
    assert_eq!(created["revision"], 4);
    let id = created["carcass"].clone();
    let list = run("cut_list", json!({})).unwrap();
    let fixed = panel(&list, "Configured cabinet shelf 1")["part"].clone();
    let adjustable = panel(&list, "Configured cabinet shelf 4")["part"].clone();
    assert_eq!(
        panel(&list, "Configured cabinet shelf 1")["finished_mm"],
        json!([764., 420.])
    );
    assert_eq!(
        panel(&list, "Configured cabinet shelf 4")["finished_mm"],
        json!([762., 350.])
    );
    assert_eq!(
        panel(&list, "Configured cabinet shelf 4")["thickness_mm"],
        6.
    );
    assert_eq!(
        list["machining"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "dowel drilling")
            .count(),
        12
    );
    review_project("dowels.tcd", host.document());
    args["carcass"] = id.clone();
    args["expected_revision"] = json!(4);
    args["width"] = mm(820.);
    // An older caller editing the envelope must not erase the richer source.
    let mut legacy_edit = args.clone();
    legacy_edit.as_object_mut().unwrap().remove("cabinet");
    run("set_carcass", legacy_edit).unwrap();
    let document = host.document();
    let source = multicad_core::model::read_carcass(
        &document,
        multicad_core::document::EntityId::parse(id.as_str().unwrap()).unwrap(),
    )
    .unwrap();
    assert_eq!(source.cabinet.as_ref().unwrap().shelves.len(), 2);
    assert!(matches!(
        source.cabinet.as_ref().unwrap().shelves[1].support,
        multicad_core::model::ShelfSupport::System32 { level: 28 }
    ));
    args["expected_revision"] = json!(5);
    args["cabinet"]["shelf_stock"] = stocks[2].clone();
    run("set_carcass", args.clone()).unwrap();
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(panel(&list, "Configured cabinet shelf 1")["part"], fixed);
    assert_eq!(
        panel(&list, "Configured cabinet shelf 1")["thickness_mm"],
        24.
    );
    assert_eq!(
        panel(&list, "Configured cabinet shelf 4")["part"],
        adjustable
    );
    assert_eq!(
        panel(&list, "Configured cabinet shelf 4")["stock"],
        stocks[1]
    );
    assert_eq!(
        panel(&list, "Configured cabinet shelf 4")["thickness_mm"],
        6.
    );
    args["expected_revision"] = json!(6);
    args["back"] = json!("none");
    args["cabinet"]["joinery"] = json!("domino");
    args["cabinet"]["domino"] = json!({"thickness":mm(6.),"width":mm(20.),"length":mm(40.),"inset":mm(60.),"face_depth":mm(12.),"edge_depth":mm(30.),"face_play":mm(0.),"fit":mm(0.1)});
    run("set_carcass", args.clone()).unwrap();
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(list["panels"].as_array().unwrap().len(), 6);
    assert_eq!(
        list["machining"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "loose-tenon mortise")
            .count(),
        12
    );
    assert_eq!(
        list["machining"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "shelf pins")
            .count(),
        2
    );
    review_project("domino.tcd", host.document());
    let before = host.document();
    args["expected_revision"] = json!(7);
    let cancelled = call();
    cancelled
        .cancel
        .store(true, std::sync::atomic::Ordering::Release);
    assert!(dispatch(&host, &cancelled, "set_carcass", args.clone()).is_err());
    assert_eq!(host.document(), before);
    let mut bad = args.clone();
    bad["cabinet"]["shelves"][0]["key"] = json!(u32::MAX);
    bad["cabinet"]["shelves"][0]
        .as_object_mut()
        .unwrap()
        .remove("underside");
    assert!(run("set_carcass", bad).is_err());
    assert_eq!(host.document(), before);
    let mut bad = args.clone();
    bad["cabinet"]["shelves"][0]["depth"] = mm(700.);
    assert!(run("set_carcass", bad).is_err());
    assert_eq!(host.document(), before);
    args["cabinet"]["shelves"][0]
        .as_object_mut()
        .unwrap()
        .remove("underside");
    assert!(run("set_carcass", args).is_err());
    assert_eq!(host.document(), before);
}

#[test]
fn mcp_builds_a_carcass_panels_and_stack_and_reads_the_cut_list() {
    let host = Headless::new(
        Workspace::new(Document::new("Cabinetry").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let ply = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Birch ply 18", "material_name": "Birch plywood",
        "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250, "grain": "along_length" }),
    )
    .unwrap();
    let material = ply["material"].as_str().unwrap().to_owned();
    let ply = ply["stock"].as_str().unwrap().to_owned();
    let hdf = run(
        "create_panel_stock",
        json!({ "expected_revision": 1, "name": "HDF 6", "material_name": "HDF",
        "thickness_mm": 6, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let carcass = json!({ "expected_revision": 2, "name": "Wall unit",
        "width": mm(800.), "height": mm(400.), "depth": mm(300.), "stock": ply,
        "back": "inset", "back_stock": hdf, "back_recess": mm(8.),
        "shelf_count": 1, "shelf_setback": mm(10.),
        "front_band": { "thickness": mm(1.) } });
    let created = run("set_carcass", carcass.clone()).unwrap();
    assert_eq!(created["status"], "applied");
    assert_eq!(created["revision"], 3);
    assert_eq!(created["parts"].as_array().unwrap().len(), 6);
    let id = created["carcass"].as_str().unwrap().to_owned();

    let list = run("cut_list", json!({})).unwrap();
    let top = panel(&list, "Wall unit top");
    assert_eq!(top["finished_mm"], json!([764.0, 300.0]));
    assert_eq!(top["core_mm"], json!([764.0, 299.0]));
    assert_eq!(top["material"], material);
    assert_eq!(top["fits_stock"], true);
    assert_eq!(panel(&list, "Wall unit back")["thickness_mm"], 6.0);

    // Two shelves by offset; the existing shelf keeps its Part.
    let shelf = panel(&list, "Wall unit shelf 1")["part"].clone();
    let mut edit = carcass.clone();
    edit["expected_revision"] = json!(3);
    edit["carcass"] = json!(id);
    edit["shelf_offsets"] = json!([mm(100.), mm(250.)]);
    let edited = run("set_carcass", edit).unwrap();
    assert_eq!(edited["parts"].as_array().unwrap().len(), 7);
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(panel(&list, "Wall unit shelf 1")["part"], shelf);

    // A carcass narrower than its two sides is refused; nothing changes.
    let before = host.document();
    let mut narrow = carcass.clone();
    narrow["expected_revision"] = json!(4);
    narrow["carcass"] = json!(id);
    narrow["width"] = mm(30.);
    assert!(run("set_carcass", narrow).is_err());
    assert_eq!(host.document(), before);

    // A banded rectangle panel and a lining stacked face to face under it.
    let desk = run(
        "create_panel",
        json!({ "expected_revision": 4, "name": "Desk", "stock": ply, "plane": "xy",
        "origin_mm": [0, 1000, 0], "length": mm(1000.), "width": mm(500.),
        "band_v_start": { "thickness": mm(2.), "allowance": mm(1.) } }),
    )
    .unwrap();
    let lining = run(
        "create_panel",
        json!({ "expected_revision": 5, "name": "Lining", "stock": hdf, "plane": "xy",
        "origin_mm": [0, 1000, -6], "length": mm(1000.), "width": mm(500.), "grain": "free" }),
    )
    .unwrap();
    let stack = run(
        "create_panel_stack",
        json!({ "expected_revision": 6, "name": "Desk laminate",
        "layers": [lining["part"], desk["part"]], "adhesive": "PVA", "group": true }),
    )
    .unwrap();
    assert_eq!(stack["revision"], 7);
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(panel(&list, "Desk")["core_mm"], json!([1000.0, 499.0]));
    let s = &list["stacks"][0];
    assert_eq!(s["face_to_face"], true, "{s}");
    assert_eq!(s["total_thickness_mm"], 24.0);
    assert_eq!(s["layers"][0]["stock"], json!(hdf));
}

#[test]
fn mcp_joins_a_corner_changes_the_joint_and_deletes_it() {
    let host = Headless::new(
        Workspace::new(Document::new("Joints").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let ply = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
        "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let side = run(
        "create_panel",
        json!({ "expected_revision": 1, "name": "Side", "stock": ply, "plane": "yz",
        "origin_mm": [0, 0, 0], "length": mm(400.), "width": mm(300.) }),
    )
    .unwrap()["part"]
        .clone();
    let bottom = run(
        "create_panel",
        json!({ "expected_revision": 2, "name": "Bottom", "stock": ply, "plane": "xy",
        "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.) }),
    )
    .unwrap()["part"]
        .clone();
    let created = run(
        "set_panel_joint",
        json!({ "expected_revision": 3, "name": "Corner", "kind": "butt_a_through",
        "pairs": [[side, bottom]] }),
    )
    .unwrap();
    assert_eq!(created["cuts"].as_array().unwrap().len(), 2);
    let joint = created["joint"].as_str().unwrap().to_owned();
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(panel(&list, "Bottom")["finished_mm"], json!([582.0, 400.0]));
    assert_eq!(panel(&list, "Bottom")["joints"], json!([joint]));

    // Too many fingers for the fit is refused; nothing changes.
    let before = host.document();
    assert!(
        run(
            "set_panel_joint",
            json!({ "expected_revision": 4, "joint": joint, "kind": "finger",
            "finger_count": 100, "fit": mm(4.) }),
        )
        .is_err()
    );
    assert_eq!(host.document(), before);
    run(
        "set_panel_joint",
        json!({ "expected_revision": 4, "joint": joint, "kind": "finger", "finger_count": 5 }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    let volume = panel(&list, "Bottom")["volume_mm3"].as_f64().unwrap();
    assert!((volume - (600. * 400. * 18. - 3. * 80. * 324.)).abs() < 1e-3);
    run(
        "delete_panel_joint",
        json!({ "expected_revision": 5, "joint": joint }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(panel(&list, "Bottom")["finished_mm"], json!([600.0, 400.0]));
}

#[test]
fn mcp_builds_stopped_machining_and_binds_an_elongated_hole_angle() {
    let host = Headless::new(
        Workspace::new(Document::new("Face machining").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name, arguments| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_panel_stock",
        json!({
            "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
            "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250,
        }),
    )
    .unwrap()["stock"]
        .clone();
    let part = run(
        "create_panel",
        json!({
            "expected_revision": 1, "name": "Panel", "stock": stock, "plane": "xy",
            "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.),
        }),
    )
    .unwrap()["part"]
        .clone();
    run(
        "set_parameter",
        json!({ "expected_revision": 2, "name": "bearing", "expression": "35", "unit": "deg" }),
    )
    .unwrap();
    let groove = run("set_machining", json!({
        "expected_revision": 3, "name": "Stopped groove", "kind": "stopped_groove", "face": "top",
        "targets": [part], "offset": mm(20.), "width": mm(6.), "depth": mm(5.),
        "start_inset": mm(30.), "end_inset": mm(505.),
    })).unwrap();
    assert_eq!(groove["cuts"].as_array().unwrap().len(), 1);
    let pins = run(
        "set_machining",
        json!({
            "expected_revision": 4, "name": "Shelf pins", "kind": "shelf_pins", "face": "top",
            "targets": [part], "along": "v", "rows": [{"from": "start", "offset": mm(300.)}],
            "start": mm(100.), "end": mm(100.), "count": 2, "diameter": mm(5.), "depth": mm(10.),
        }),
    )
    .unwrap();
    assert_eq!(pins["cuts"].as_array().unwrap().len(), 1);

    let mut hole = json!({
        "expected_revision": 5, "name": "Angled mortise", "kind": "elongated_hole", "face": "top",
        "targets": [part], "center_mm": [200, 90], "length": mm(28.), "width": mm(8.),
        "depth": mm(5.), "direction": mm(35.),
    });
    let before = host.document();
    assert!(
        run("set_machining", hole.clone())
            .unwrap_err()
            .message
            .contains("requires deg or rad")
    );
    assert_eq!(host.document(), before);
    hole["direction"] = json!({ "expression": "=$bearing", "unit": "rad" });
    let applied = run("set_machining", hole).unwrap();
    assert_eq!(applied["cuts"].as_array().unwrap().len(), 1);
    let operation = serde_json::from_value(applied["operation"].clone()).unwrap();
    let document = host.document();
    let stored = multicad_core::model::read_machining(&document, operation).unwrap();
    let multicad_core::model::MachiningKind::ElongatedHole { direction, .. } = stored.kind else {
        panic!("expected a persisted elongated hole");
    };
    let evaluated = multicad_core::parameters::evaluate(&document).unwrap();
    assert!(direction.expression().is_some());
    assert!(
        (direction
            .value_in(multicad_core::parameters::Unit::Degree, Some(&evaluated))
            .unwrap()
            - 35.)
            .abs()
            < 1e-9
    );
}

#[test]
fn mcp_cuts_a_positioned_groove_between_two_face_points() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Positioned groove").unwrap()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name, arguments| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
                "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap()["stock"]
        .clone();
    let part = run(
        "create_panel",
        json!({ "expected_revision": 1, "name": "Panel", "stock": stock, "plane": "xy",
                "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.) }),
    )
    .unwrap()["part"]
        .clone();
    let mut groove = json!({
        "expected_revision": 2, "name": "Diagonal groove", "kind": "positioned_groove",
        "face": "top", "targets": [part],
        "start_point_mm": [100, 100], "width": mm(10.), "depth": mm(8.),
    });
    let before = host.document();
    let error = run("set_machining", groove.clone()).unwrap_err();
    assert!(error.message.contains("end_point_mm"));
    assert_eq!(host.document(), before);
    groove["end_point_mm"] = json!([190, 220]);
    let applied = run("set_machining", groove).unwrap();
    assert_eq!(applied["revision"], 3);
    assert_eq!(applied["cuts"].as_array().unwrap().len(), 1);

    let list = run("cut_list", json!({})).unwrap();
    let report = &list["machining"][0];
    assert_eq!(report["operation"], applied["operation"]);
    let recess = &report["recesses"][0];
    assert_eq!(recess["kind"], "positioned groove");
    assert!((recess["size_mm"][0].as_f64().unwrap() - 150.).abs() < 1e-9);
    assert_eq!(recess["size_mm"][1].as_f64(), Some(10.));
    assert_eq!(recess["depth_mm"].as_f64(), Some(8.));
    assert!((report["removed_mm3"].as_f64().unwrap() - 150. * 10. * 8.).abs() < 1e-3);
}

#[test]
fn mcp_cuts_a_rounded_positioned_pocket_and_reports_the_exact_boundary() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Positioned pocket").unwrap()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name, arguments| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
                "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap()["stock"]
        .clone();
    let part = run(
        "create_panel",
        json!({ "expected_revision": 1, "name": "Panel", "stock": stock, "plane": "xy",
                "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.) }),
    )
    .unwrap()["part"]
        .clone();
    let mut pocket = json!({
        "expected_revision": 2, "name": "Rotated pocket", "kind": "positioned_pocket",
        "face": "top", "targets": [part], "center_mm": [150, 120], "size_mm": [60, 30],
        "direction": {"value": 30, "unit": "deg"}, "radius": mm(16.), "depth": mm(6.),
    });
    let before = host.document();
    let error = run("set_machining", pocket.clone()).unwrap_err();
    assert!(error.message.contains("shorter side"), "{error:?}");
    assert_eq!(host.document(), before);
    pocket["radius"] = mm(7.);
    let applied = run("set_machining", pocket).unwrap();
    assert_eq!(applied["revision"], 3);
    assert_eq!(applied["cuts"].as_array().unwrap().len(), 1);

    let list = run("cut_list", json!({})).unwrap();
    let report = &list["machining"][0];
    assert_eq!(report["operation"], applied["operation"]);
    let recess = &report["recesses"][0];
    assert_eq!(recess["kind"], "positioned pocket");
    assert_eq!(recess["size_mm"], json!([60., 30.]));
    assert_eq!(recess["center_mm"], json!([150., 120.]));
    assert!((recess["direction_deg"].as_f64().unwrap() - 30.).abs() < 1e-9);
    assert_eq!(recess["radius_mm"], 7.);
    assert_eq!(recess["depth_mm"], 6.);
    let boundary = recess["boundary"].as_array().unwrap();
    assert_eq!(boundary.len(), 8);
    assert_eq!(
        boundary.iter().filter(|edge| edge["kind"] == "arc").count(),
        4
    );
    let area = 60. * 30. - (4. - std::f64::consts::PI) * 49.;
    assert!((report["removed_mm3"].as_f64().unwrap() - area * 6.).abs() < 1e-3);
}

#[test]
fn mcp_machines_panels_with_grooves_holes_and_hardware() {
    let host = Headless::new(
        Workspace::new(Document::new("Machining").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
        "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap();
    let ply = stock["stock"].as_str().unwrap().to_owned();
    let birch = stock["material"].as_str().unwrap().to_owned();
    let side = run(
        "create_panel",
        json!({ "expected_revision": 1, "name": "Side", "stock": ply, "plane": "xy",
        "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.) }),
    )
    .unwrap()["part"]
        .clone();
    let groove = run(
        "set_machining",
        json!({ "expected_revision": 2, "name": "Back groove", "kind": "groove", "face": "top",
        "targets": [side], "along": "u", "offset": mm(20.), "width": mm(6.), "depth": mm(8.) }),
    )
    .unwrap();
    assert_eq!(groove["cuts"].as_array().unwrap().len(), 1);
    let pattern = run(
        "set_hardware_pattern",
        json!({ "expected_revision": 3, "name": "Hinge plate",
        "holes": [{ "at_mm": [0, -16], "diameter_mm": 5, "depth_mm": 12 },
                  { "at_mm": [0, 16], "diameter_mm": 5, "depth_mm": 12 }],
        "allowances": [{ "material": birch, "diameter_mm": 0.2, "depth_mm": 0 }] }),
    )
    .unwrap()["pattern"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        "set_machining",
        json!({ "expected_revision": 4, "name": "Hinge", "kind": "hardware", "face": "top",
        "targets": [side], "pattern": pattern, "at_mm": [100, 200] }),
    )
    .unwrap();
    // A blind hole as deep as the panel is refused; nothing changes.
    let before = host.document();
    let refused = run(
        "set_machining",
        json!({ "expected_revision": 5, "name": "Too deep", "kind": "drill", "face": "top",
        "targets": [side], "holes_mm": [[300, 300]], "diameter": mm(5.), "depth": mm(18.) }),
    )
    .unwrap_err();
    assert!(
        refused.message.contains("cut through"),
        "{}",
        refused.message
    );
    assert_eq!(host.document(), before);
    let list = run("cut_list", json!({})).unwrap();
    let ops = list["machining"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    let hinge = ops.iter().find(|o| o["name"] == "Hinge").unwrap();
    assert_eq!(hinge["holes"].as_array().unwrap().len(), 2);
    assert_eq!(hinge["holes"][0]["diameter_mm"], 5.2);
    let removed = ops.iter().find(|o| o["name"] == "Back groove").unwrap()["removed_mm3"]
        .as_f64()
        .unwrap();
    assert!((removed - 600. * 6. * 8.).abs() < 1e-3);
    run(
        "delete_machining",
        json!({ "expected_revision": 5, "operation": groove["operation"] }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    assert_eq!(list["machining"].as_array().unwrap().len(), 1);
}

#[test]
fn mcp_drills_individual_dimensions_in_one_operation() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Individual drill dimensions").unwrap()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name, arguments| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
                "thickness_mm": 18, "sheet_length_mm": 2500, "sheet_width_mm": 1250 }),
    )
    .unwrap()["stock"]
        .clone();
    let part = run(
        "create_panel",
        json!({ "expected_revision": 1, "name": "Panel", "stock": stock, "plane": "xy",
                "origin_mm": [0, 0, 0], "length": mm(600.), "width": mm(400.) }),
    )
    .unwrap()["part"]
        .clone();
    let drills = json!({
        "expected_revision": 2, "kind": "drill", "face": "top", "targets": [part],
        "name": "Three drill centers",
        "diameter": mm(5.),
        "drill_holes": [
            { "at_mm": [100, 100], "depth": mm(10.), "diameter": mm(6.) },
            { "at_mm": [150, 150], "depth": mm(12.), "diameter": mm(8.) },
            { "at_mm": [200, 200] },
        ],
    });
    let before = host.document();
    let mut conflicting = drills.clone();
    conflicting["holes_mm"] = json!([[250, 250]]);
    let error = run("set_machining", conflicting).unwrap_err();
    assert!(error.message.contains("Supply drill_holes or holes_mm"));
    assert_eq!(host.document(), before);

    let applied = run("set_machining", drills).unwrap();
    assert_eq!(applied["revision"], 3);
    assert_eq!(applied["cuts"].as_array().unwrap().len(), 1);
    let list = run("cut_list", json!({})).unwrap();
    let reports = list["machining"].as_array().unwrap();
    assert_eq!(reports.len(), 1);
    assert_eq!(reports[0]["operation"], applied["operation"]);
    let holes = reports[0]["holes"].as_array().unwrap();
    assert_eq!(holes.len(), 3);
    for (hole, (at, diameter, depth, through)) in holes.iter().zip([
        ([100., 100.], 6., 10., false),
        ([150., 150.], 8., 12., false),
        ([200., 200.], 5., 18., true),
    ]) {
        assert_eq!(hole["face_mm"], json!(at));
        assert_eq!(hole["diameter_mm"].as_f64(), Some(diameter));
        assert_eq!(hole["depth_mm"].as_f64(), Some(depth));
        assert_eq!(hole["through"].as_bool(), Some(through));
    }
}

#[test]
fn mcp_drills_system32_rows_on_both_carcass_sides() {
    let host = Headless::new(
        Workspace::new(Document::new("System 32").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let ply = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
        "thickness_mm": 18, "sheet_length_mm": 2800, "sheet_width_mm": 2070 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        "set_carcass",
        json!({ "expected_revision": 1, "name": "Cabinet", "width": mm(600.),
        "height": mm(720.), "depth": mm(400.), "stock": ply, "back": "none" }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    let left = panel(&list, "Cabinet left side")["part"].clone();
    let right = panel(&list, "Cabinet right side")["part"].clone();
    let pins = json!({ "expected_revision": 2, "name": "Shelf pins", "kind": "shelf_pins",
        "face": "inside", "targets": [left, right], "along": "v",
        "rows": [{ "from": "start", "offset": mm(37.) }, { "from": "end", "offset": mm(37.) }],
        "start": mm(100.), "end": mm(100.), "diameter": mm(5.), "depth": mm(10.) });
    // Too deep for the 18 mm sides: refused, nothing changes.
    let before = host.document();
    let mut deep = pins.clone();
    deep["depth"] = mm(18.);
    assert!(
        run("set_machining", deep)
            .unwrap_err()
            .message
            .contains("cut through")
    );
    assert_eq!(host.document(), before);
    let applied = run("set_machining", pins).unwrap();
    assert_eq!(applied["cuts"].as_array().unwrap().len(), 2);
    let levels = applied["shelf_supports"][0]["shelf_offsets_mm"]
        .as_array()
        .unwrap();
    assert_eq!(levels.len(), 17);
    assert_eq!(levels[0], 84.5);
    let list = run("cut_list", json!({})).unwrap();
    let ops = list["machining"].as_array().unwrap();
    assert_eq!(ops.len(), 2);
    let faces: Vec<_> = ops.iter().map(|o| o["face"]["face"].clone()).collect();
    assert!(faces.contains(&json!("top")) && faces.contains(&json!("bottom")));
    for op in ops {
        assert_eq!(op["kind"], "shelf pins");
        assert_eq!(op["holes"].as_array().unwrap().len(), 34);
        assert_eq!(op["holes"][0]["face_mm"], json!([37.0, 100.0]));
    }
}

#[test]
fn mcp_joins_a_cabinet_top_to_a_side_with_domino_tenons() {
    let host = Headless::new(
        Workspace::new(Document::new("Domino").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let ply = run(
        "create_panel_stock",
        json!({ "expected_revision": 0, "name": "Ply 18", "material_name": "Birch",
        "thickness_mm": 18, "sheet_length_mm": 2800, "sheet_width_mm": 2070 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        "set_carcass",
        json!({ "expected_revision": 1, "name": "Cabinet", "width": mm(600.),
        "height": mm(720.), "depth": mm(400.), "stock": ply, "back": "none" }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    let side = panel(&list, "Cabinet right side")["part"].clone();
    let left = panel(&list, "Cabinet left side")["part"].clone();
    let top = panel(&list, "Cabinet top")["part"].clone();
    // Two sides never meet face to edge: refused, nothing changes.
    let before = host.document();
    let refused = run(
        "set_panel_joint",
        json!({ "expected_revision": 2, "name": "Bad", "kind": "loose_tenon",
        "pairs": [[side, left]] }),
    )
    .unwrap_err();
    assert!(
        refused.message.contains("face to edge"),
        "{}",
        refused.message
    );
    assert_eq!(host.document(), before);
    let joint = run(
        "set_panel_joint",
        json!({ "expected_revision": 2, "name": "Top joint", "kind": "loose_tenon",
        "pairs": [[side, top]], "tenon": { "count": 3 } }),
    )
    .unwrap();
    assert_eq!(joint["cuts"].as_array().unwrap().len(), 2);
    let tenon = joint["tenons"][0]["part"].clone();
    assert!(tenon.is_string());
    let list = run("cut_list", json!({})).unwrap();
    let mortises: Vec<_> = list["machining"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|m| m["kind"] == "loose-tenon mortise")
        .collect();
    assert_eq!(mortises.len(), 2);
    for m in &mortises {
        assert_eq!(m["tenon"], tenon);
        assert_eq!(m["recesses"].as_array().unwrap().len(), 3);
    }
    let end = mortises.iter().find(|m| m["part"] == top).unwrap();
    assert_eq!(end["recesses"][0]["depth_mm"], 28.0);
    assert_eq!(end["recesses"][0]["size_mm"], json!([22.0, 8.0]));
    run(
        "delete_panel_joint",
        json!({ "expected_revision": 3, "joint": joint["joint"] }),
    )
    .unwrap();
    let list = run("cut_list", json!({})).unwrap();
    assert!(list["machining"].as_array().unwrap().is_empty());
}

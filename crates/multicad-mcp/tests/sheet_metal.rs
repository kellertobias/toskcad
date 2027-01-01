//! External control creates sheet stock, builds and edits a sheet part,
//! reports its base edges, flange guides and flange findings,
//! converts an extruded plate, reads the sheet records, and is refused for a
//! solid that cannot be converted without changing the document.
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
            id: "mcp:sheet-metal".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn mm(v: f64) -> Value {
    json!({ "value": v, "unit": "mm" })
}
fn sheet<'a>(list: &'a Value, name: &str) -> &'a Value {
    list["sheet_parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no sheet part {name}"))
}
fn near(v: &Value, expected: f64) {
    let v = v.as_f64().unwrap();
    assert!((v - expected).abs() < 1e-6, "{v} != {expected}");
}

#[test]
fn mcp_placed_sheet_edits_keep_the_pose_until_explicitly_reset() {
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Placed sheet").unwrap()).unwrap(),
        None,
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name, arguments| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 1.5", "material_name": "DC01",
                "thickness_mm": 1.5, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
                "inside_bend_radius_mm": 1.5, "k_factor": 0.42 }),
    )
    .unwrap()["stock"]
        .clone();
    let created = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Rotated blank", "stock": stock,
                "plane": "xy", "length": mm(120.), "width": mm(60.),
                "placement": { "rotation": [[1, 0, 0], [0, 0, -1], [0, 1, 0]],
                               "translation_mm": [8, 4, 2] } }),
    )
    .unwrap();
    let feature = &created["feature"];
    let edges = || run("sheet_edges", json!({ "feature": feature })).unwrap();
    assert_eq!(edges()["edges"][0]["start_mm"], json!([8., 4., 2.]));
    assert_eq!(edges()["edges"][0]["end_mm"], json!([128., 4., 2.]));
    assert_eq!(edges()["material_direction"], json!([0., -1., 0.]));

    let before = host.document();
    let refused = run(
        "set_sheet_part",
        json!({ "expected_revision": 2, "feature": feature, "stock": stock,
                "placement": { "rotation": [[-1, 0, 0], [0, 1, 0], [0, 0, 1]],
                               "translation_mm": [0, 0, 0] } }),
    )
    .unwrap_err();
    assert!(refused.message.contains("proper rotation"), "{refused:?}");
    assert_eq!(host.document(), before);
    let edited = run(
        "set_sheet_part",
        json!({ "expected_revision": 2, "feature": feature, "stock": stock,
                "inside_radius": mm(4.) }),
    )
    .unwrap();
    assert_eq!(edited["part"], created["part"]);
    assert_eq!(edges()["edges"][0]["start_mm"], json!([8., 4., 2.]));

    let reset = run(
        "set_sheet_part",
        json!({ "expected_revision": 3, "feature": feature, "stock": stock,
                "inside_radius": mm(4.),
                "placement": { "rotation": [[1, 0, 0], [0, 1, 0], [0, 0, 1]],
                               "translation_mm": [0, 0, 0] } }),
    )
    .unwrap();
    assert_eq!(reset["part"], created["part"]);
    assert_eq!(edges()["edges"][0]["start_mm"], json!([0., 0., 0.]));
    assert_eq!(edges()["edges"][0]["end_mm"], json!([120., 0., 0.]));
}

#[test]
fn mcp_builds_edits_and_converts_sheet_parts() {
    let host = Headless::new(
        Workspace::new(Document::new("Sheet metal").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let steel = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 1.5", "material_name": "DC01",
        "thickness_mm": 1.5, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 1.5, "k_factor": 0.42 }),
    )
    .unwrap();
    let material = steel["material"].as_str().unwrap().to_owned();
    let steel = steel["stock"].as_str().unwrap().to_owned();
    let created = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Bracket base", "stock": steel,
        "plane": "xy", "origin_mm": [0, 0, 0], "length": mm(120.), "width": mm(60.) }),
    )
    .unwrap();
    assert_eq!(created["status"], "applied");
    assert_eq!(created["revision"], 2);
    let feature = created["feature"].as_str().unwrap().to_owned();
    let list = run("sheet_metal", json!({})).unwrap();
    let base = sheet(&list, "Bracket base");
    assert_eq!(base["material"], material);
    assert_eq!(base["radius_source"], "stock");
    near(&base["volume_mm3"], 120. * 60. * 1.5);
    near(&base["flat_area_mm2"], 7200.);
    assert_eq!(base["issues"], json!([]));

    // Editing keeps the base and changes the part's bend inputs only.
    let edited = run(
        "set_sheet_part",
        json!({ "expected_revision": 2, "feature": feature, "stock": steel,
        "inside_radius": mm(4.), "k_factor": 0.5 }),
    )
    .unwrap();
    assert_eq!(edited["revision"], 3);
    let list = run("sheet_metal", json!({})).unwrap();
    let base = sheet(&list, "Bracket base");
    assert_eq!(base["radius_source"], "part");
    near(&base["inside_radius_mm"], 4.);
    near(&base["k_factor"], 0.5);
    near(&base["flat_size_mm"][0], 120.);

    // An extruded 1.5 mm plate converts; a 6 mm block is refused.
    let sketch = run(
        "create_sketch",
        json!({ "expected_revision": 3, "plane": "xy", "name": "Plate" }),
    )
    .unwrap()["sketch"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        "sketch_add_rectangle",
        json!({ "expected_revision": 4, "sketch": sketch, "origin_mm": [200, 0],
        "width": mm(50.), "height": mm(30.) }),
    )
    .unwrap();
    let plate = run(
        "extrude",
        json!({ "expected_revision": 5, "sketch": sketch, "regions": [0],
        "distance": mm(1.5), "operation": "new_body" }),
    )
    .unwrap();
    let plate_part = plate["created"][0]["part"].as_str().unwrap();
    let plate_part = plate_part.to_owned();
    let converted = run(
        "convert_to_sheet",
        json!({ "expected_revision": 6, "part": plate_part, "stock": steel,
        "name": "Converted plate" }),
    )
    .unwrap();
    assert_eq!(converted["analysis"]["convertible"], true);
    assert_eq!(converted["revision"], 7);
    let list = run("sheet_metal", json!({})).unwrap();
    let c = sheet(&list, "Converted plate");
    assert_eq!(c["base"], "contour");
    assert_eq!(c["converted_from"], json!(plate_part));
    near(&c["volume_mm3"], 50. * 30. * 1.5);

    let thick = run(
        "extrude",
        json!({ "expected_revision": 7, "sketch": sketch, "regions": [0],
        "distance": mm(6.), "operation": "new_body" }),
    )
    .unwrap();
    let thick_part = thick["created"][0]["part"].as_str().unwrap();
    let before = host.document();
    let analysis = run(
        "convert_to_sheet",
        json!({ "expected_revision": 8, "part": thick_part, "stock": steel,
        "name": "Nope", "analyze_only": true }),
    )
    .unwrap();
    assert_eq!(analysis["analysis"]["convertible"], false);
    near(&analysis["analysis"]["thickness_mm"], 6.);
    let error = run(
        "convert_to_sheet",
        json!({ "expected_revision": 8, "part": thick_part, "stock": steel, "name": "Nope" }),
    )
    .unwrap_err();
    assert!(error.message.contains("differs"), "{}", error.message);
    assert_eq!(host.document(), before);
}

#[test]
fn mcp_sets_flanges_and_cutouts_and_refuses_touching_corners() {
    let host = Headless::new(
        Workspace::new(Document::new("Forming").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let steel = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 2.0", "material_name": "DC01",
        "thickness_mm": 2, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 2, "k_factor": 0.5 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let feature = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Channel", "stock": steel,
        "plane": "xy", "length": mm(100.), "width": mm(60.) }),
    )
    .unwrap()["feature"]
        .as_str()
        .unwrap()
        .to_owned();
    let formed = run(
        "set_sheet_forming",
        json!({ "expected_revision": 2, "feature": feature,
        "flanges": [
            { "edge": 0, "kind": "bend", "angle_deg": 90, "length": mm(20.) },
            { "edge": 2, "kind": "hem", "gap": mm(1.), "length": mm(10.), "direction": "down" }
        ],
        "cutouts": [
            { "shape": "circle", "center_mm": [50, 30], "diameter": mm(8.) },
            { "flange": 0, "shape": "rectangle", "center_mm": [50, 10], "size": [mm(20.), mm(4.)] }
        ] }),
    )
    .unwrap();
    assert_eq!(formed["revision"], 3);
    let list = run("sheet_metal", json!({})).unwrap();
    let c = sheet(&list, "Channel");
    let pi = std::f64::consts::PI;
    let volume = 100. * 60. * 2.
        + (pi / 4. * 12. * 100. + 100. * 20. * 2.)
        + (pi / 2. * (2.5f64.powi(2) - 0.25) * 100. + 100. * 10. * 2.)
        - pi * 16. * 2.
        - 80. * 2.;
    near(&c["volume_mm3"], volume);
    assert_eq!(c["bends"].as_array().unwrap().len(), 2);
    assert_eq!(c["bends"][1]["direction"], "down");
    near(&c["bends"][1]["angle_deg"], 180.);
    // K = 0.5: the flat area times thickness equals the folded volume.
    near(&json!(c["flat_area_mm2"].as_f64().unwrap() * 2.), volume);

    // Unfolding the selected Part links bends and drills to its feature.
    let part = formed["part"].as_str().unwrap().to_owned();
    let pattern = run("unfold_sheet", json!({ "part": part })).unwrap();
    assert_eq!(pattern["feature"], json!(feature));
    assert_eq!(pattern["units"], "mm");
    assert_eq!(pattern["bends"][0]["id"], "flange.0.bend.0");
    assert_eq!(pattern["bends"][1]["direction"], "down");
    assert_eq!(pattern["drills"][0]["id"], "cutout.0");
    near(&pattern["area_mm2"], c["flat_area_mm2"].as_f64().unwrap());
    let diagnostics = pattern["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.last().unwrap()["scope"], "needs_data");
    let error = run("unfold_sheet", json!({ "part": feature })).unwrap_err();
    assert!(
        error.message.contains("not a sheet part"),
        "{}",
        error.message
    );

    // Flanges on all four edges touch at the corners and are refused.
    let before = host.document();
    let flanges: Vec<Value> = (0..4)
        .map(|e| json!({ "edge": e, "kind": "bend", "length": mm(10.) }))
        .collect();
    let error = run(
        "set_sheet_forming",
        json!({ "expected_revision": 3, "feature": feature, "flanges": flanges }),
    )
    .unwrap_err();
    assert!(error.message.contains("touch"), "{}", error.message);
    assert_eq!(host.document(), before);
}

#[test]
fn mcp_exports_a_developed_sheet_dxf_into_the_export_folder() {
    let folder = tempfile::tempdir().unwrap();
    let host = Headless::new(
        Workspace::new(Document::new("Sheet DXF").unwrap()).unwrap(),
        Some(folder.path().to_path_buf()),
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let steel = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 1.0", "material_name": "DC01",
        "thickness_mm": 1, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 1, "k_factor": 0.4 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let created = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Lid", "stock": steel,
        "plane": "xy", "length": mm(80.), "width": mm(50.) }),
    )
    .unwrap();
    let feature = created["feature"].as_str().unwrap().to_owned();
    let part = created["part"].as_str().unwrap().to_owned();
    run(
        "set_sheet_forming",
        json!({ "expected_revision": 2, "feature": feature,
        "flanges": [
            { "edge": 0, "kind": "bend", "length": mm(10.) },
            { "edge": 2, "kind": "bend", "length": mm(10.), "direction": "down" }
        ],
        "cutouts": [{ "shape": "circle", "center_mm": [40, 25], "diameter": mm(6.) }] }),
    )
    .unwrap();
    let out = run(
        "export_sheet_dxf",
        json!({ "part": part, "file_name": "lid.dxf" }),
    )
    .unwrap();
    let path = folder.path().join("lid.dxf");
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(out["bytes"], bytes.len());
    assert_eq!(out["file_units"], "mm");
    let text = String::from_utf8(bytes).unwrap();
    for layer in ["CUT", "CUT_INNER", "BEND_UP", "BEND_DOWN", "DRILL", "LABEL"] {
        assert!(
            text.contains(&format!("\n8\n{layer}\n")),
            "no entity on {layer}"
        );
    }
    assert!(text.contains("flange.1.bend.0 DOWN"));
    assert!(text.contains("cutout.0 D6.000"));

    // Bad names and non-sheet Parts write nothing.
    assert!(
        run(
            "export_sheet_dxf",
            json!({ "part": part, "file_name": "../x.dxf" })
        )
        .is_err()
    );
    let error = run(
        "export_sheet_dxf",
        json!({ "part": steel, "file_name": "stock.dxf" }),
    )
    .unwrap_err();
    assert_eq!(error.code, "export_failed");
    assert!(!folder.path().join("stock.dxf").exists());
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

fn sheet_step_fixture() -> (Headless, Value, Value) {
    let host = Headless::new(
        Workspace::new(Document::new("Sheet quote").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name, args| dispatch(&host, &call(), name, args).unwrap();
    let stock = run(
        "create_sheet_stock",
        json!({"expected_revision":0, "name":"DC01", "material_name":"Steel",
            "thickness_mm":1.5, "sheet_length_mm":2000, "sheet_width_mm":1000,
            "inside_bend_radius_mm":1.25, "k_factor":0.42}),
    );
    let blank = |revision, name, x| {
        run(
            "set_sheet_part",
            json!({
                "expected_revision":revision, "name":name, "stock":stock["stock"], "plane":"xy",
                "origin_mm":[x,0,0], "length":mm(80.), "width":mm(50.)
            }),
        )
    };
    let lid = blank(1, "Lid", 0);
    run(
        "set_sheet_forming",
        json!({"expected_revision":2, "feature":lid["feature"],
            "flanges":[{"edge":0,"kind":"bend","length":mm(15.)}],
            "cutouts":[{"shape":"circle","center_mm":[40,25],"diameter":mm(6.)}]}),
    );
    let base = blank(3, "Base", 100);
    (host, lid["part"].clone(), base["part"].clone())
}

#[test]
fn sheet_marks_attach_to_flange_and_both_sides_then_export_independent_files() {
    let (source, lid, _) = sheet_step_fixture();
    let folder = tempfile::tempdir().unwrap();
    let host = Headless::new(
        Workspace::new(source.document()).unwrap(),
        Some(folder.path().to_owned()),
        false,
    );
    let run = |name, args| dispatch(&host, &call(), name, args);
    let old = run("sheet_metal", json!({})).unwrap();
    let record = sheet(&old, "Lid");
    let feature = &record["feature"];
    let sketch = run(
        "create_sketch",
        json!({"expected_revision":0,"name":"Laser","plane":"xy"}),
    )
    .unwrap()["sketch"]
        .clone();
    run("sketch_add_rectangle",json!({"expected_revision":1,"sketch":sketch,"origin_mm":[10,10],"width":mm(12.),"height":mm(8.)})).unwrap();
    let args = json!({"expected_revision":2,"feature":feature,
        "welds":[{"flange":0,"seam":"start"},{"flange":0,"seam":"tip"}],
        "etchings":[{"sketch":sketch,"side":"front"},{"sketch":sketch,"side":"back"}]});
    let mut invalid = args.clone();
    invalid["welds"][0]["flange"] = json!(9);
    assert!(run("set_sheet_marks", invalid).is_err());
    let applied = run("set_sheet_marks", args).unwrap();
    assert_eq!(applied["revision"], 3);
    let new = run("sheet_metal", json!({})).unwrap();
    assert_eq!(sheet(&new, "Lid")["marks"], applied["marks"]);
    assert_eq!(sheet(&new, "Lid")["volume_mm3"], record["volume_mm3"]);
    let flat = run("unfold_sheet", json!({"part":lid})).unwrap();
    assert_eq!(flat["welds"].as_array().unwrap().len(), 2);
    assert!(flat["welds"][0]["world_mm"].as_array().unwrap().len() > 3);
    assert_eq!(flat["etchings"].as_array().unwrap().len(), 8);
    for (side, other) in [("front", "BACK"), ("back", "FRONT")] {
        let filename = format!("lid-{side}.dxf");
        let args = json!({"part":lid,"expected_revision":3,"side":side,"file_name":filename});
        run("export_sheet_etch", args.clone()).unwrap();
        let file = std::fs::read_to_string(folder.path().join(filename)).unwrap();
        assert!(file.contains(&format!("ETCH_{}", side.to_uppercase())));
        assert!(!file.contains(&format!("ETCH_{other}")));
        assert!(!file.contains("WELD"));
        assert_eq!(
            run("export_sheet_etch", args).unwrap_err().code,
            "file_exists"
        );
    }
    let before = host.document();
    assert!(
        run(
            "set_sheet_forming",
            json!({"expected_revision":3,"feature":feature,"flanges":[]})
        )
        .is_err()
    );
    assert_eq!(host.document(), before);
    run(
        "set_sheet_marks",
        json!({"expected_revision":3,"feature":feature,"welds":[]}),
    )
    .unwrap();
    let changed = run("sheet_metal", json!({})).unwrap();
    let marks = &sheet(&changed, "Lid")["marks"];
    assert_eq!(marks["welds"], json!([]));
    assert_eq!(marks["etchings"], applied["marks"]["etchings"]);
}

#[test]
fn mcp_s_bend_with_relief_tracks_the_web_and_rejects_conflicting_inputs() {
    let (host, _, base) = sheet_step_fixture();
    let run = |name, args| dispatch(&host, &call(), name, args);
    let records = run("sheet_metal", json!({})).unwrap();
    let feature = &sheet(&records, "Base")["feature"];
    let flange = json!({"edge":0,"kind":"s_bend","angle_deg":45,"straight":mm(1.),"length":mm(15.),
        "start_inset":mm(3.),"end_inset":mm(3.),"relief_width":mm(1.5),"relief_depth":mm(2.75)});
    let set = |flange: Value| {
        run(
            "set_sheet_forming",
            json!({"feature":feature,"expected_revision":4,"flanges":[flange]}),
        )
    };
    let before = host.document();
    for (key, value) in [
        ("straight", mm(0.)),
        ("offset", mm(4.)),
        ("relief_width", mm(4.)),
    ] {
        let mut bad = flange.clone();
        bad[key] = value;
        set(bad).unwrap_err();
        assert_eq!(host.document(), before);
    }
    set(flange).unwrap();
    let edges = run("sheet_edges", json!({"feature":feature})).unwrap();
    let guide = &edges["flanges"][0];
    assert_eq!(guide["kind"], "s_bend");
    near(&guide["bend_angles_deg"][0], 45.);
    near(&guide["bend_angles_deg"][1], -45.);
    near(&guide["straight_mm"], 1.);
    near(
        &guide["offset_mm"],
        4. - 3. * std::f64::consts::FRAC_1_SQRT_2,
    );
    assert_eq!(guide["relief_mm"], json!([1.5, 2.75]));
    let folder = tempfile::tempdir().unwrap();
    let scoped = Headless::new(
        Workspace::new(host.document()).unwrap(),
        Some(folder.path().to_owned()),
        false,
    );
    let run = |name, args| dispatch(&scoped, &call(), name, args).unwrap();
    let job = run(
        "set_sheet_step_export",
        json!({"expected_revision":0,"parts":[base]}),
    );
    let export = run(
        "export_sheet_step",
        json!({"expected_revision":1,"set":job["set"]}),
    );
    let file = &export["files"][0];
    assert_eq!(file["sheet_step"]["bends"], 2);
    assert!(
        file["sheet_step"]["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap().contains("1.000 mm"))
    );
    let step = std::fs::read_to_string(file["path"].as_str().unwrap()).unwrap();
    assert_eq!(step.matches("MANIFOLD_SOLID_BREP(").count(), 1);
    assert!(step.matches("CYLINDRICAL_SURFACE(").count() >= 4);
}

#[test]
fn captive_sheet_hardware_reports_installation_and_refuses_unsafe_hole_defaults() {
    let (host, _, _) = sheet_step_fixture();
    let run = |name, args| dispatch(&host, &call(), name, args);
    let sheets = run("sheet_metal", json!({})).unwrap();
    let feature = &sheet(&sheets, "Base")["feature"];
    let mut stud = json!({"kind":"threaded_stud","thread":"M3","length":mm(12.),"height":mm(1.),
        "body_diameter":mm(8.),"points_mm":[[10,20]],"attachment":"spot_weld"});
    let mut spacer = json!({"kind":"spacer_stud","thread":"M3","length":mm(8.),"height":mm(8.),
        "body_diameter":mm(8.),"points_mm":[[40,20]],"attachment":"press_fit"});
    let mut nut = json!({"kind":"threaded_nut","thread":"M3","height":mm(3.),"body_diameter":mm(8.),
        "hole_diameter":mm(5.),"points_mm":[[60,20]],"attachment":"rivet"});
    let set = |patterns| {
        run(
            "set_sheet_fasteners",
            json!({"expected_revision":4,"feature":feature,"patterns":patterns}),
        )
    };
    let before = host.document();
    stud["hole_diameter"] = mm(4.);
    for invalid in [&stud, &spacer, &nut] {
        set(json!([invalid])).unwrap_err();
        assert_eq!(host.document(), before);
    }
    stud.as_object_mut().unwrap().remove("hole_diameter");
    spacer["hole_diameter"] = mm(4.5);
    nut["upset_height"] = mm(1.5);
    let receipt = set(json!([stud, spacer, nut])).unwrap();
    assert_eq!(receipt["revision"], 5);
    let items = run("sheet_hardware", json!({})).unwrap();
    let list = items["hardware"].as_array().unwrap();
    assert_eq!(list.len(), 3);
    let find = |name: &str| list.iter().find(|r| r["captive"]["kind"] == name).unwrap();
    near(&find("threaded_stud")["hole_mm"], 0.);
    assert_eq!(find("threaded_stud")["captive"]["attachment"], "spot_weld");
    near(&find("spacer_stud")["captive"]["height_mm"], 8.);
    near(&find("threaded_nut")["captive"]["upset_height_mm"], 1.5);
}

#[test]
fn mcp_sheet_step_reconfigures_a_saved_set_and_publishes_one_file_per_part() {
    let (host, lid, base) = sheet_step_fixture();
    let run = |name, args| dispatch(&host, &call(), name, args);
    let created = run(
        "set_sheet_step_export",
        json!({
            "expected_revision":4, "name":"Single", "parts":[lid],
        }),
    )
    .unwrap();
    assert_eq!(created["revision"], 5);
    let set = &created["set"];
    let preview = run(
        "export_sheet_step",
        json!({
            "expected_revision":5, "set":set, "preview_only":true,
        }),
    )
    .unwrap();
    assert_eq!(preview["can_run"], true);
    assert_eq!(preview["files"].as_array().unwrap().len(), 1);
    assert_eq!(preview["files"][0]["part"], lid);
    assert!(preview["files"][0]["path"].is_null());
    assert!(preview["directory"].is_null());
    let denied = run(
        "export_sheet_step",
        json!({"expected_revision":5,"set":set}),
    )
    .unwrap_err();
    assert_eq!(denied.code, "out_of_scope");

    let edited = run(
        "set_sheet_step_export",
        json!({
            "expected_revision":5, "set":set, "name":"Pair", "parts":[lid,base],
            "filename_template":"shop-{part}"
        }),
    )
    .unwrap();
    assert_eq!(edited["revision"], 6);
    assert_eq!(edited["set"], *set);
    let folder = tempfile::tempdir().unwrap();
    // A fresh workspace must recover the configuration from the document alone.
    let scoped = Headless::new(
        Workspace::new(host.document()).unwrap(),
        Some(folder.path().to_owned()),
        false,
    );
    let run = |name, args| dispatch(&scoped, &call(), name, args);
    let saved = run("sheet_step_exports", json!({})).unwrap();
    assert_eq!(saved["revision"], 0);
    assert_eq!(saved["sets"].as_array().unwrap().len(), 1);
    let entry = &saved["sets"][0];
    assert_eq!(entry["set"], *set);
    assert_eq!(entry["name"], "Pair");
    assert_eq!(entry["filename_template"], "shop-{part}");
    assert_eq!(entry["parts"], edited["parts"]);
    let stale = run(
        "export_sheet_step",
        json!({"expected_revision":6,"set":set}),
    )
    .unwrap_err();
    assert_eq!(stale.code, "stale_revision");
    assert_eq!(folder.path().read_dir().unwrap().count(), 0);
    let result = run(
        "export_sheet_step",
        json!({"expected_revision":0,"set":set}),
    )
    .unwrap();
    assert_eq!(result["revision"], 0);
    assert_eq!(result["set"], *set);
    assert_eq!(result["can_run"], true);
    let directory = std::path::Path::new(result["directory"].as_str().unwrap())
        .canonicalize()
        .unwrap();
    assert!(directory.starts_with(folder.path().canonicalize().unwrap()));
    let files = result["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for (part, filename, bends) in [(lid, "shop-Lid.step", 1), (base, "shop-Base.step", 0)] {
        let file = files.iter().find(|f| f["part"] == part).unwrap();
        assert_eq!(file["filename"], filename);
        let evidence = &file["sheet_step"];
        near(&evidence["thickness_mm"], 1.5);
        assert_eq!(evidence["bends"], bends);
        assert_eq!(evidence["stock"], "DC01");
        assert!(evidence["warnings"].is_array());
        let path = std::path::Path::new(file["path"].as_str().unwrap());
        assert!(path.is_absolute());
        assert_eq!(path.canonicalize().unwrap(), directory.join(filename));
        let text = std::fs::read_to_string(path).unwrap();
        assert_eq!(text.matches("MANIFOLD_SOLID_BREP(").count(), 1);
        assert_eq!(text.contains("CYLINDRICAL_SURFACE("), bends == 1);
    }
    assert_eq!(scoped.document(), host.document());
}

#[test]
fn mcp_sheet_step_rejects_stale_empty_mixed_and_unsafe_sets_atomically() {
    let (host, lid, _) = sheet_step_fixture();
    let run = |name, args| dispatch(&host, &call(), name, args);
    let block = run(
        "create_submodel",
        json!({"expected_revision":4,"name":"Block",
            "definition":{"kind":"box","size":[mm(25.),mm(50.),mm(1.5)]}
        }),
    )
    .unwrap();
    let part = block["submodel"].as_str().unwrap();
    let before = host.document();
    let stale = run(
        "set_sheet_step_export",
        json!({"expected_revision":4,"parts":[lid]}),
    )
    .unwrap_err();
    assert_eq!(stale.code, "stale_revision");
    for args in [
        json!({"expected_revision":5,"parts":[]}),
        json!({"expected_revision":5,"parts":[lid,part]}),
        json!({"expected_revision":5,"parts":[lid],"filename_template":"../{part}"}),
    ] {
        run("set_sheet_step_export", args).unwrap_err();
        assert_eq!(host.document(), before);
    }
    assert_eq!(
        run("sheet_step_exports", json!({})).unwrap()["sets"],
        json!([])
    );
}

#[test]
fn mcp_rust_backend_builds_and_exports_flat_single_and_adjacent_bend_sheets() {
    let folder = tempfile::tempdir().unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Rust sheet DXF").unwrap()).unwrap(),
        Some(folder.path().to_path_buf()),
        false,
        multicad_model::GeometryBackend::Rust,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let stock = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "Steel 1.0", "material_name": "Steel",
            "thickness_mm": 1, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
            "inside_bend_radius_mm": 1, "k_factor": 0.4 }),
    )
    .unwrap();
    let blank = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Lid", "stock": stock["stock"],
            "plane": "xy", "length": mm(80.), "width": mm(50.) }),
    )
    .unwrap();
    run(
        "set_sheet_forming",
        json!({ "expected_revision": 2, "feature": blank["feature"],
            "cutouts": [{ "shape": "circle", "center_mm": [40, 25], "diameter": mm(6.) }] }),
    )
    .unwrap();
    let listed = run("sheet_metal", json!({})).unwrap();
    near(
        &sheet(&listed, "Lid")["volume_mm3"],
        4000. - 9. * std::f64::consts::PI,
    );

    let out = run(
        "export_sheet_dxf",
        json!({ "part": blank["part"], "file_name": "lid.dxf" }),
    )
    .unwrap();
    let bytes = std::fs::read(folder.path().join("lid.dxf")).unwrap();
    assert_eq!(out["bytes"], bytes.len());
    assert_eq!(out["revision"], 3);
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\n8\nCUT_INNER\n") && text.contains("cutout.0 D6.000"));
    assert!(!text.contains("\n8\nBEND_UP\n"));

    let bent = run(
        "set_sheet_forming",
        json!({ "expected_revision": 3, "feature": blank["feature"],
            "flanges": [{ "edge": 0, "kind": "bend", "length": mm(10.) }],
            "cutouts": [{ "shape": "circle", "center_mm": [40, 25], "diameter": mm(6.) }] }),
    )
    .unwrap();
    assert_eq!(bent["revision"], 4);
    let listed = run("sheet_metal", json!({})).unwrap();
    let bracket = sheet(&listed, "Lid");
    let pi = std::f64::consts::PI;
    near(
        &bracket["volume_mm3"],
        4000. + 80. * (10. + 0.75 * pi) - 9. * pi,
    );
    near(
        &bracket["flat_area_mm2"],
        80. * (50. + 10. + 0.7 * pi) - 9. * pi,
    );
    assert_eq!(bracket["bends"].as_array().unwrap().len(), 1);
    let out = run(
        "export_sheet_dxf",
        json!({ "part": blank["part"], "file_name": "bent-lid.dxf" }),
    )
    .unwrap();
    assert_eq!(out["revision"], 4);
    let bent_dxf = std::fs::read_to_string(folder.path().join("bent-lid.dxf")).unwrap();
    assert!(bent_dxf.contains("\n8\nBEND_UP\n") && bent_dxf.contains("\n8\nCUT_INNER\n"));

    let inset = run(
        "set_sheet_forming",
        json!({ "expected_revision": 4, "feature": blank["feature"],
            "flanges": [{ "edge": 0, "kind": "bend", "length": mm(10.),
                "start_inset": mm(2.), "end_inset": mm(2.) }],
            "cutouts": [{ "shape": "circle", "center_mm": [40, 25], "diameter": mm(6.) }] }),
    )
    .unwrap();
    assert_eq!(inset["revision"], 5);
    let listed = run("sheet_metal", json!({})).unwrap();
    near(
        &sheet(&listed, "Lid")["volume_mm3"],
        4000. + 76. * (10. + 0.75 * pi) - 9. * pi,
    );
    let adjacent = run(
        "set_sheet_forming",
        json!({ "expected_revision": 5, "feature": blank["feature"],
            "flanges": [
                { "edge": 0, "kind": "bend", "length": mm(10.), "end_inset": mm(2.) },
                { "edge": 1, "kind": "bend", "length": mm(10.), "start_inset": mm(2.) }
            ],
            "cutouts": [{ "shape": "circle", "center_mm": [40, 25], "diameter": mm(6.) }] }),
    )
    .unwrap();
    assert_eq!(adjacent["status"], "applied");
    assert_eq!(adjacent["revision"], 6);
    let listed = run("sheet_metal", json!({})).unwrap();
    let bracket = sheet(&listed, "Lid");
    assert_eq!(bracket["solid_count"], 1);
    near(
        &bracket["volume_mm3"],
        4000. + (78. + 48.) * (10. + 0.75 * pi) - 9. * pi,
    );
    let flat_area = 4000. + (78. + 48.) * (10. + 0.7 * pi) - 9. * pi;
    near(&bracket["flat_area_mm2"], flat_area);
    let bends = bracket["bends"].as_array().unwrap();
    assert_eq!(bends.len(), 2);
    for (bend, edge, length) in [(&bends[0], 0, 78.), (&bends[1], 1, 48.)] {
        assert_eq!(bend["edge"], edge);
        near(&bend["length_mm"], length);
    }
    let out = run(
        "export_sheet_dxf",
        json!({ "part": blank["part"], "file_name": "adjacent-lid.dxf" }),
    )
    .unwrap();
    assert_eq!(out["revision"], 6);
    assert_eq!(out["bends"].as_array().unwrap().len(), 2);
    for (exported, reported) in out["bends"].as_array().unwrap().iter().zip(bends) {
        assert_eq!(exported["edge"], reported["edge"]);
        assert_eq!(exported["length_mm"], reported["length_mm"]);
        assert_eq!(exported["line_mm"], reported["line_mm"]);
    }
    near(&out["area_mm2"], flat_area);
    let bytes = std::fs::read(folder.path().join("adjacent-lid.dxf")).unwrap();
    assert_eq!(out["bytes"], bytes.len());
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.contains("\n8\nBEND_UP\n") && text.contains("\n8\nCUT_INNER\n"));
    assert!(text.contains("cutout.0 D6.000"));

    let before = host.document();
    let refusal = run(
        "set_sheet_forming",
        json!({ "expected_revision": 6, "feature": blank["feature"],
            "flanges": [
                { "edge": 0, "kind": "bend", "length": mm(10.) },
                { "edge": 1, "kind": "bend", "length": mm(10.) }
            ] }),
    )
    .unwrap_err();
    assert!(refusal.message.contains("touch"), "{refusal:?}");
    assert_eq!(host.document(), before);
    assert_eq!(run("sheet_metal", json!({})).unwrap()["revision"], 6);
}

#[test]
fn mcp_attaches_hardware_with_holes_and_separate_parts() {
    let host = Headless::new(
        Workspace::new(Document::new("Hardware").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let steel = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 2.0", "material_name": "DC01",
        "thickness_mm": 2, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 2, "k_factor": 0.4 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let created = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Plate", "stock": steel,
        "plane": "xy", "length": mm(100.), "width": mm(60.) }),
    )
    .unwrap();
    let feature = created["feature"].as_str().unwrap().to_owned();
    let set = run(
        "set_sheet_fasteners",
        json!({ "expected_revision": 2, "feature": feature, "patterns": [
            { "kind": "screw", "thread": "M4", "length": mm(10.), "washers": true, "nut": true,
              "points_mm": [[20, 30], [80, 30]] },
            { "kind": "standoff", "thread": "M3", "length": mm(12.), "across_flats": mm(5.5),
              "points_mm": [[50, 45]] }
        ] }),
    )
    .unwrap();
    assert_eq!(set["revision"], 3);
    assert_eq!(set["hardware"].as_array().unwrap().len(), 4);
    let list = run("sheet_hardware", json!({})).unwrap();
    let items = list["hardware"].as_array().unwrap();
    let find = |item: &str| items.iter().find(|r| r["item"] == item).unwrap();
    assert_eq!(find("screw")["designation"], "ISO 4762 M4 × 10");
    assert_eq!(find("screw")["quantity"], 2);
    assert_eq!(find("washer")["quantity"], 4);
    assert_eq!(find("nut")["quantity"], 2);
    assert_eq!(find("standoff")["source"], "User-specified dimensions");
    assert!(
        items.iter().all(|r| r["findings"] == json!([])),
        "{items:?}"
    );
    let sheets = run("sheet_metal", json!({})).unwrap();
    let pi = std::f64::consts::PI;
    near(
        &sheets["sheet_parts"][0]["volume_mm3"],
        100. * 60. * 2. - 2. * pi * 2.25f64.powi(2) * 2. - pi * 1.7f64.powi(2) * 2.,
    );
    // A pattern on a missing flange is refused without a change.
    let before = host.document();
    assert!(
        run(
            "set_sheet_fasteners",
            json!({ "expected_revision": 3, "feature": feature, "patterns": [
                { "kind": "screw", "thread": "M3", "length": mm(8.), "flange": 2,
                  "points_mm": [[5, 5]] }
            ] }),
        )
        .is_err()
    );
    assert_eq!(host.document(), before);
}

#[test]
fn mcp_reports_sheet_edges_guides_and_flange_findings() {
    let host = Headless::new(
        Workspace::new(Document::new("Sheet edges").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let steel = run(
        "create_sheet_stock",
        json!({ "expected_revision": 0, "name": "DC01 1.0", "material_name": "DC01",
        "thickness_mm": 1, "sheet_length_mm": 2000, "sheet_width_mm": 1000,
        "inside_bend_radius_mm": 1, "k_factor": 0.4 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    let created = run(
        "set_sheet_part",
        json!({ "expected_revision": 1, "name": "Front panel", "stock": steel,
        "plane": "xy", "length": mm(200.), "width": mm(100.) }),
    )
    .unwrap();
    let feature = created["feature"].as_str().unwrap().to_owned();
    run(
        "set_sheet_forming",
        json!({ "expected_revision": 2, "feature": feature,
        "flanges": [{ "edge": 0, "kind": "bend", "length": mm(20.) }] }),
    )
    .unwrap();
    let out = run("sheet_edges", json!({ "feature": feature })).unwrap();
    assert_eq!(out["revision"], 3);
    assert_eq!(out["candidate"], false);
    near(&out["thickness_mm"], 1.);
    assert_eq!(out["radius_source"], "stock");
    assert_eq!(out["material_direction"], json!([0., 0., 1.]));
    let edges = out["edges"].as_array().unwrap();
    assert_eq!(edges.len(), 4);
    assert_eq!(edges[0]["label"], "Edge 1");
    assert_eq!(edges[0]["end_mm"], json!([200., 0., 0.]));
    assert_eq!(edges[0]["outward"], json!([0., -1., 0.]));
    assert_eq!(edges[0]["flange"], 0);
    assert_eq!(edges[1]["flange"], Value::Null);
    let guide = &out["flanges"][0];
    assert_eq!(guide["edge"], 0);
    assert_eq!(guide["direction"], "up");
    near(&guide["bend_angles_deg"][0], 90.);
    near(&guide["leg_mm"], 20.);
    // Mid-thickness leg end: r + t/2 beyond the edge, t + r + 20 high.
    near(&guide["leg_end_mm"][1], -1.5);
    near(&guide["leg_end_mm"][2], 22.);
    assert_eq!(out["issues"], json!([]));

    // Candidate flanges are reviewed without changing the document.
    let before = host.document();
    let flanges = json!([
        { "edge": 0, "kind": "bend", "length": mm(20.) },
        { "edge": 1, "kind": "bend", "length": mm(20.) },
        { "edge": 2, "kind": "bend", "angle_deg": 200, "length": mm(20.) }
    ]);
    let candidate = run(
        "sheet_edges",
        json!({ "feature": feature, "flanges": flanges }),
    )
    .unwrap();
    assert_eq!(candidate["candidate"], true);
    let issues = candidate["issues"].as_array().unwrap();
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert_eq!(issues[0]["edges"], json!([2]));
    assert_eq!(issues[1]["edges"], json!([0, 1]));
    assert_eq!(candidate["flanges"].as_array().unwrap().len(), 2);
    assert_eq!(host.document(), before);
    // set_sheet_forming refuses the same flanges with every finding.
    let error = run(
        "set_sheet_forming",
        json!({ "expected_revision": 3, "feature": feature, "flanges": flanges }),
    )
    .unwrap_err();
    assert_eq!(error.code, "sheet_flanges_refused");
    assert!(
        error.message.contains("edge 3: the bend angle"),
        "{}",
        error.message
    );
    assert!(
        error.message.contains("edges 1 and 2 touch"),
        "{}",
        error.message
    );
    assert_eq!(host.document(), before);
}

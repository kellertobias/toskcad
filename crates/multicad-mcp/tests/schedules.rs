//! External control reads the BOM, member cut list and weld schedule of a
//! welded frame and writes them as CSV into the export folder in scope.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Entity, EntityData, EntityId},
    materials::{
        self, Grain, LibraryDefinition, PanelEdgeProfile, PanelStockLayout, Stock, StockKind,
    },
    model::{self, PanelPlane, length},
    project_file::{self, ProjectFile},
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
            id: "mcp:schedules".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}

#[test]
fn reopened_paneling_cut_list_and_csv_distinguish_cover_and_four_edge_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let mut session = Session::new(Document::new("Paneling schedule").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let wood = Entity::new(
        "Timber",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let board = LibraryDefinition::Stock(Stock {
        material: wood.id,
        specification: StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 400.,
            width_mm: 150.,
            grain: Grain::AlongLength,
        },
        paneling: Some(PanelStockLayout {
            cover_length_mm: 400.,
            cover_width_mm: 145.,
            edges: [
                PanelEdgeProfile::Square,
                PanelEdgeProfile::Square,
                PanelEdgeProfile::Groove,
                PanelEdgeProfile::Tongue,
            ],
        }),
    })
    .entity(EntityId::new(), "Board 18")
    .unwrap();
    let stock = board.id;
    let library = materials::prepare_library(&session, 0, actor(), &[wood, board]).unwrap();
    session.commit(library).unwrap();
    let ordinary = model::PanelRequest::new(
        "Ordinary panel",
        model::PanelDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            source: model::PanelSource::Rectangle {
                stock,
                plane: PanelPlane::Xy,
                origin: [length(0.), length(0.), length(500.)],
                length: length(100.),
                width: length(50.),
            },
            grain: model::GrainAxis::U,
            edges: model::PanelEdges {
                u_start: Some(model::Band {
                    thickness: length(1.),
                    allowance: None,
                }),
                ..Default::default()
            },
            oversize: None,
        },
    );
    let plain = model::prepare_panel(&session, session.revision(), actor(), &ordinary).unwrap();
    session.commit(plain.prepared).unwrap();
    let legacy_columns = json!([
        "Panel",
        "Role",
        "Stock",
        "T",
        "Finished L",
        "Finished W",
        "Core L",
        "Core W",
        "Grain",
        "Bands",
        "Fits sheet",
        "Stack",
        "Issues"
    ]);
    let plain_host = Headless::new(
        Workspace::new(session.document().clone()).unwrap(),
        None,
        false,
    );
    let plain_schedule = dispatch(
        &plain_host,
        &call(),
        "schedule",
        json!({"kind": "panel_cut_list"}),
    )
    .unwrap();
    assert_eq!(plain_schedule["columns"], legacy_columns);

    let plan = model::plan_paneling(
        session.document(),
        &model::PanelingInput {
            stock,
            plane: PanelPlane::Xz,
            origin_mm: [0.; 3],
            width_mm: 650.,
            height_mm: 200.,
            stagger: false,
        },
    )
    .unwrap();
    let layout = model::PanelingRequest::new("Wall", plan);
    let prepared = model::prepare_paneling(&session, session.revision(), actor(), &layout).unwrap();
    session.commit(prepared.prepared).unwrap();

    let path = dir.path().join("wall.tcd");
    project_file::write(
        &ProjectFile::new(session.document().clone()).unwrap(),
        &mut std::fs::File::create(&path).unwrap(),
        Default::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut std::fs::File::open(path).unwrap(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let host = Headless::new(
        Workspace::new(reopened.document).unwrap(),
        Some(dir.path().to_path_buf()),
        false,
    );
    let run = |tool, args| dispatch(&host, &call(), tool, args).unwrap();
    let list = run("cut_list", json!({}));
    let panels = list["panels"].as_array().unwrap();
    assert_eq!(panels.len(), 5);
    let ordinary = panels
        .iter()
        .find(|p| p["name"] == "Ordinary panel")
        .unwrap();
    assert!(ordinary.get("paneling").is_none());
    assert_eq!(ordinary["bands"][0]["edge"], "u_start");
    for panel in panels.iter().filter(|p| p["name"] != "Ordinary panel") {
        assert_eq!(panel["stock"], json!(stock));
        assert_eq!(panel["stock_name"], "Board 18");
        assert_eq!(panel["thickness_mm"], 18.);
        assert_eq!(panel["bands"], json!([]));
        assert_eq!(panel["paneling"]["edges"].as_object().unwrap().len(), 4);
    }
    let piece = |course: u64, position: u64| {
        panels
            .iter()
            .find(|p| p["paneling"]["course"] == course && p["paneling"]["position"] == position)
            .unwrap()
    };
    let full = piece(1, 1);
    let trimmed = piece(2, 2);
    assert_eq!(full["paneling"]["physical_cut_uv_mm"], json!([400., 150.]));
    assert_eq!(
        full["paneling"]["installed_cover_uv_mm"],
        json!([400., 145.])
    );
    assert_eq!(
        full["paneling"]["edges"],
        json!({
            "u_start": {"source": "factory", "profile": "square"},
            "u_end": {"source": "factory", "profile": "square"},
            "v_start": {"source": "factory", "profile": "groove"},
            "v_end": {"source": "factory", "profile": "tongue"},
        })
    );
    assert_eq!(
        trimmed["paneling"]["physical_cut_uv_mm"],
        json!([250., 55.])
    );
    assert_eq!(
        trimmed["paneling"]["installed_cover_uv_mm"],
        json!([250., 55.])
    );
    let cut_square = json!({"source": "cut", "profile": "square"});
    assert_eq!(trimmed["paneling"]["edges"]["u_end"], cut_square);
    assert_eq!(trimmed["paneling"]["edges"]["v_end"], cut_square);

    let schedule = run(
        "schedule",
        json!({"kind": "panel_cut_list", "file_name": "paneling.csv"}),
    );
    let columns = schedule["columns"].as_array().unwrap();
    let old_len = legacy_columns.as_array().unwrap().len();
    assert_eq!(&columns[..old_len], legacy_columns.as_array().unwrap());
    assert_eq!(
        &columns[old_len..],
        [
            "Cut U × V",
            "Cover U × V",
            "U start",
            "U end",
            "V start",
            "V end"
        ]
        .map(|s| json!(s))
    );
    let rows = schedule["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 5);
    assert!(
        rows.iter()
            .all(|r| r.as_array().unwrap().len() == columns.len())
    );
    let row = |name| {
        rows.iter()
            .find(|r| &r[0] == name)
            .unwrap()
            .as_array()
            .unwrap()
    };
    assert!(
        row(&ordinary["name"])[old_len..]
            .iter()
            .all(|cell| cell == "")
    );
    let csv = std::fs::read_to_string(dir.path().join("paneling.csv")).unwrap();
    assert!(csv.contains("Issues,Cut U × V,Cover U × V,U start,U end,V start,V end\n"));
    for (panel, suffix) in [
        (
            full,
            "400 × 150,400 × 145,Factory square,Factory square,Factory groove,Factory tongue",
        ),
        (
            trimmed,
            "250 × 55,250 × 55,Factory square,Cut square,Factory groove,Cut square",
        ),
    ] {
        assert_eq!(
            &row(&panel["name"])[old_len..],
            suffix.split(',').map(Value::from).collect::<Vec<_>>()
        );
        let name = panel["name"].as_str().unwrap();
        assert!(
            csv.lines()
                .any(|line| line.starts_with(name) && line.ends_with(suffix)),
            "{csv}"
        );
    }
}

#[test]
fn mcp_schedules_for_a_welded_frame_and_csv_files() {
    let dir = tempfile::tempdir().unwrap();
    let host = Headless::new(
        Workspace::new(Document::new("Frame").unwrap()).unwrap(),
        Some(dir.path().to_path_buf()),
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let shs = run(
        "create_profile_stock",
        json!({ "expected_revision": 0, "name": "SHS 40×40×2", "material_name": "S235",
        "shape": "rectangular", "width_mm": 40, "height_mm": 40, "wall_mm": 2 }),
    )
    .unwrap()["stock"]
        .as_str()
        .unwrap()
        .to_owned();
    // Two equal legs mitred to a rail at each end.
    let created = run(
        "create_members",
        json!({ "expected_revision": 1, "stock": shs,
        "extend_start": { "value": 20, "unit": "mm" },
        "segments": [
            { "name": "Rail", "start_mm": [0, 0, 0], "end_mm": [800, 0, 0] },
            { "name": "Left leg", "start_mm": [0, 0, 0], "end_mm": [0, 0, -600] },
            { "name": "Right leg", "start_mm": [800, 0, 0], "end_mm": [800, 0, -600] },
        ] }),
    )
    .unwrap();
    let part = |i: usize| created["parts"][i]["part"].clone();
    run(
        "edit_member",
        json!({ "expected_revision": 2, "member": part(0),
        "extend_end": { "value": 20, "unit": "mm" } }),
    )
    .unwrap();
    let mut revision = 3;
    let mut connections = vec![];
    for (name, leg) in [("Left", 1), ("Right", 2)] {
        let c = run(
            "connect_members",
            json!({ "expected_revision": revision, "name": name, "kind": "miter",
            "members": [part(0), part(leg)] }),
        )
        .unwrap();
        revision += 1;
        connections.push(c["connection"].clone());
    }
    for (mark, c) in [("W2", &connections[0]), ("W1", &connections[1])] {
        run(
            "set_weld",
            json!({ "expected_revision": revision, "connection": c, "mark": mark,
            "symbol": "fillet", "size": { "value": 3, "unit": "mm" }, "process": "135" }),
        )
        .unwrap();
        revision += 1;
    }
    let members = run(
        "schedule",
        json!({ "kind": "member_cut_list", "file_name": "members.csv" }),
    )
    .unwrap();
    // The two legs are one cut group with quantity 2.
    let rows = members["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{members}");
    let legs = rows.iter().find(|r| r[1] == "2").unwrap();
    assert_eq!(legs[2], "SHS 40×40×2");
    assert!(legs[4].as_str().unwrap().starts_with("miter 45"), "{legs}");
    let csv = std::fs::read_to_string(dir.path().join("members.csv")).unwrap();
    assert!(csv.starts_with("# MultiCAD member_cut_list schedule"));
    assert!(csv.contains("Mark,Qty,Section,Length,Start,End,Long points,Members"));
    assert!(!dir.path().join("members.csv.partial").exists());

    let welds = run("schedule", json!({ "kind": "weld_schedule" })).unwrap();
    let marks: Vec<_> = welds["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[1].clone())
        .collect();
    assert_eq!(marks, vec![json!("W2"), json!("W1")]);
    assert_eq!(welds["rows"][0][0], "1");
    assert_eq!(welds["rows"][1][0], "2");
    assert_eq!(welds["rows"][0][4], "fillet");

    let bom = run("schedule", json!({ "kind": "bom", "file_name": "bom.csv" })).unwrap();
    assert_eq!(bom["rows"].as_array().unwrap().len(), 3);
    assert!(
        bom["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r[2] == "1" && r[5] == "manufactured")
    );
    assert_eq!(bom["revision"], revision);

    let e = run(
        "schedule",
        json!({ "kind": "bom", "file_name": "../bom.csv" }),
    )
    .unwrap_err();
    assert_eq!(e.code, "out_of_scope");
}

#[test]
fn mcp_bend_schedule_lists_each_bend_with_its_allowance() {
    let host = Headless::new(
        Workspace::new(Document::new("Channel").unwrap()).unwrap(),
        None,
        false,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let mm = |v: f64| json!({ "value": v, "unit": "mm" });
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
    run(
        "set_sheet_forming",
        json!({ "expected_revision": 2, "feature": feature,
        "flanges": [
            { "edge": 0, "kind": "bend", "angle_deg": 90, "length": mm(20.) },
            { "edge": 2, "kind": "bend", "angle_deg": 90, "length": mm(20.), "direction": "down" }
        ] }),
    )
    .unwrap();
    let bends = run("schedule", json!({ "kind": "bend_schedule" })).unwrap();
    let rows = bends["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{bends}");
    assert_eq!(rows[0][0], "Channel");
    assert_eq!(rows[0][1], "flange.0.bend.0");
    assert_eq!(rows[0][2], "1");
    assert_eq!(rows[0][3], "UP");
    assert_eq!(rows[1][3], "DOWN");
    assert_eq!(rows[0][4], "90");
    // Allowance = π/2 × (2 + 0.5 × 2) = 4.712 mm.
    assert_eq!(rows[0][8], "4.712");
    assert_eq!(rows[0][9], "100");
}

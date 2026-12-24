//! External control creates an appearance and assigns it without touching
//! the Part's Material, stores a render scene, writes the Blender handoff
//! into the export folder, and is refused without an export folder or for
//! an invalid scene without changing the document.
use multicad_core::{
    commands::{Actor, Channel},
    document::{Document, Entity, EntityData, EntityId, Mutation},
    materials::{
        Appearance, Grain, HatchPattern, HatchStyle, LibraryDefinition, LibraryRef, MaterialStyle,
        ProfileShape, Resolver, Stock, StockAppearance, StockKind, StockPattern, material_style,
    },
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use multicad_model::GeometryBackend;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

fn call() -> Call {
    Call {
        actor: Actor {
            id: "mcp:render".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn mm(v: f64) -> Value {
    json!({ "value": v, "unit": "mm" })
}

#[test]
fn rust_mcp_sets_appearance_and_scene_and_writes_the_blender_handoff() {
    render_handoff(GeometryBackend::Rust);
}

#[test]
fn stock_appearance_command_updates_the_shared_material_and_preserves_legacy_records() {
    let material = Entity::new(
        "Shared wood",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 130, 255],
            section_hatch: None,
        },
    );
    let make_stock = |name, specification| {
        LibraryDefinition::Stock(Stock {
            material: material.id,
            paneling: None,
            specification,
        })
        .entity(EntityId::new(), name)
        .unwrap()
    };
    let panel = make_stock(
        "Panel stock",
        StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2440.,
            width_mm: 1220.,
            grain: Grain::AlongLength,
        },
    );
    let profile = make_stock(
        "Profile stock",
        StockKind::Profile {
            designation: "Rectangular bar".into(),
            length_mm: 2400.,
            width_mm: 30.,
            height_mm: 40.,
            wall_mm: None,
            shape: ProfileShape::Rectangular,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    );
    let legacy = [
        (panel.id, StockPattern::Osb),
        (profile.id, StockPattern::SolidWood),
    ]
    .map(|(stock, pattern)| {
        LibraryDefinition::StockAppearance(StockAppearance { stock, pattern })
            .entity(EntityId::new(), "Legacy stock appearance")
            .unwrap()
    });
    let appearance = LibraryDefinition::Appearance(Appearance::default())
        .entity(EntityId::new(), "Wood color")
        .unwrap();
    let hatch = LibraryDefinition::Hatch(HatchStyle::default())
        .entity(EntityId::new(), "Wood section")
        .unwrap();
    let document = Document::new("Shared material appearance")
        .unwrap()
        .edited(&[
            Mutation::Insert(material.clone()),
            Mutation::Insert(panel.clone()),
            Mutation::Insert(profile.clone()),
            Mutation::Insert(appearance.clone()),
            Mutation::Insert(hatch.clone()),
            Mutation::Insert(legacy[0].clone()),
            Mutation::Insert(legacy[1].clone()),
        ])
        .unwrap();
    let style_id = EntityId::new();
    let original_style = MaterialStyle {
        appearance: Some(LibraryRef::capture(&document, appearance.id).unwrap()),
        hatch: Some(LibraryRef::capture(&document, hatch.id).unwrap()),
        ..MaterialStyle::new(material.id)
    };
    let document = document
        .edited(&[Mutation::Insert(
            LibraryDefinition::MaterialStyle(original_style.clone())
                .entity(style_id, "Material defaults")
                .unwrap(),
        )])
        .unwrap();
    let resolver = Resolver::new(&document).unwrap();
    assert_eq!(resolver.stock_pattern(panel.id), StockPattern::Osb);
    assert_eq!(resolver.stock_pattern(profile.id), StockPattern::SolidWood);
    let host = Headless::new(Workspace::new(document).unwrap(), None, false);

    for (revision, stock, input, pattern) in [
        (0, panel.id, "plywood", StockPattern::Plywood),
        (1, profile.id, "material_color", StockPattern::MaterialColor),
    ] {
        let response = dispatch(
            &host,
            &call(),
            "set_stock_appearance",
            json!({ "expected_revision": revision, "stock": stock, "pattern": input }),
        )
        .unwrap();
        assert_eq!(response["revision"], json!(revision + 1));
        assert_eq!(response["stock"], json!(stock));
        assert_eq!(response["material"], json!(material.id));
        assert_eq!(response["appearance"], json!(style_id));
        assert_eq!(response["pattern"], json!(pattern));

        let document = host.document();
        let resolver = Resolver::new(&document).unwrap();
        assert_eq!(resolver.stock_pattern(panel.id), pattern);
        assert_eq!(resolver.stock_pattern(profile.id), pattern);
        let (id, style) = material_style(&document, material.id).unwrap().unwrap();
        assert_eq!(id, style_id);
        assert_eq!(
            style,
            MaterialStyle {
                stock_pattern: Some(pattern),
                ..original_style.clone()
            }
        );
        for entity in [&material, &panel, &profile, &legacy[0], &legacy[1]] {
            assert_eq!(document.get(entity.id), Some(entity));
        }
    }
}

#[test]
fn material_drawing_styles_update_independently_and_validate_atomically() {
    let material = Entity::new(
        "Masonry",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 130, 255],
            section_hatch: None,
        },
    );
    let document = Document::new("Drawing styles")
        .unwrap()
        .edited(&[Mutation::Insert(material.clone())])
        .unwrap();
    let host = Headless::new(Workspace::new(document).unwrap(), None, false);
    let edit = |revision: u64, mut args: Value| {
        args["material"] = json!(material.id);
        args["expected_revision"] = json!(revision);
        dispatch(&host, &call(), "set_material_drawing_style", args)
    };
    let result = edit(0, json!({
        "drawing_surface": {"pattern":"solid", "color_rgb":[140,175,207]},
        "drawing_cut": {"pattern":"brick", "color_rgb":[160,58,27], "angle_deg":0, "spacing_mm":4, "line_width_mm":0.3}
    }))
    .unwrap();
    assert_eq!(result["revision"], 1);
    let document = host.document();
    let (style_id, style) = material_style(&document, material.id).unwrap().unwrap();
    assert_eq!(result["style"], json!(style_id));
    assert_eq!(
        style.drawing_surface,
        Some(HatchStyle {
            pattern: HatchPattern::Solid,
            color_rgb: Some([140, 175, 207]),
            ..Default::default()
        })
    );
    assert_eq!(
        style.drawing_cut,
        Some(HatchStyle {
            pattern: HatchPattern::Brick,
            color_rgb: Some([160, 58, 27]),
            angle_deg: 0.,
            spacing_mm: 4.,
            line_width_mm: 0.3,
        })
    );

    assert!(edit(1, json!({})).is_err());
    assert!(edit(0, json!({"drawing_cut":null})).is_err());
    assert!(
        edit(
            1,
            json!({
                "drawing_surface":null,
                "drawing_cut":{"pattern":"lines","spacing_mm":1,"line_width_mm":2}
            })
        )
        .is_err()
    );
    assert_eq!(host.document(), document);

    let reset = edit(1, json!({"drawing_cut":null})).unwrap();
    assert_eq!(reset["revision"], 2);
    assert_eq!(reset["style"], json!(style_id));
    let document = host.document();
    let (_, updated) = material_style(&document, material.id).unwrap().unwrap();
    assert_eq!(updated.drawing_surface, style.drawing_surface);
    assert_eq!(updated.drawing_cut, None);
    assert_eq!(document.get(material.id), Some(&material));
}

fn render_handoff(backend: GeometryBackend) {
    let folder = tempfile::tempdir().unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Render").unwrap()).unwrap(),
        Some(folder.path().to_path_buf()),
        false,
        backend,
    );
    let run = |name: &str, arguments: Value| dispatch(&host, &call(), name, arguments);
    let sketch = run(
        "create_sketch",
        json!({ "expected_revision": 0, "plane": "xy", "name": "Base" }),
    )
    .unwrap()["sketch"]
        .as_str()
        .unwrap()
        .to_owned();
    run(
        "sketch_add_rectangle",
        json!({ "expected_revision": 1, "sketch": sketch, "origin_mm": [0, 0],
            "width": mm(40.), "height": mm(20.) }),
    )
    .unwrap();
    let block = run(
        "extrude",
        json!({ "expected_revision": 2, "sketch": sketch, "regions": [0],
            "distance": mm(10.), "operation": "new_body" }),
    )
    .unwrap();
    let part = block["created"][0]["part"].as_str().unwrap().to_owned();
    let appearance = run(
        "create_appearance",
        json!({ "expected_revision": 3, "name": "Blue", "color_rgba": [20, 60, 200, 255],
            "roughness": 0.2 }),
    )
    .unwrap();
    assert_eq!(appearance["revision"], 4);
    let assigned = run(
        "assign_appearance",
        json!({ "expected_revision": 4, "part": part, "appearance": appearance["appearance"] }),
    )
    .unwrap();
    assert_eq!(assigned["revision"], 5);
    // The Part keeps no Material: appearance is a separate assignment.
    let entity = run("get_entity", json!({ "id": part })).unwrap();
    assert!(entity.to_string().contains("\"material\":null"), "{entity}");

    let scene = run(
        "set_render_scene",
        json!({ "expected_revision": 5, "name": "Studio",
            "camera_eye_mm": [200, -300, 150], "camera_target_mm": [20, 10, 5],
            "fov_deg": 35, "background_rgb": [10, 10, 10], "display": "xray",
            "lights": [{ "kind": "sun", "name": "Sun", "direction": [0, 0, -1], "strength_w_m2": 4 }] }),
    )
    .unwrap();
    assert_eq!(scene["revision"], 6);
    let scene_id = scene["scene"].as_str().unwrap().to_owned();

    let handoff = run(
        "blender_handoff",
        json!({ "scene": scene_id, "name": "studio" }),
    )
    .unwrap();
    assert_eq!(handoff["parts"], 1);
    let glb = std::fs::read(folder.path().join("studio.glb")).unwrap();
    assert_eq!(&glb[0..4], b"glTF");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(folder.path().join("studio.render.json")).unwrap())
            .unwrap();
    assert_eq!(manifest["revision"], 6);
    assert_eq!(manifest["units"], "meter");
    assert_eq!(manifest["display"], "xray");
    assert_eq!(
        manifest["parts"][0]["appearance_rgba"],
        json!([20, 60, 200, 255])
    );
    assert_eq!(manifest["lights"][0]["blender_value"], 4.0);
    assert_eq!(manifest["glb_sha256"], handoff["glb_sha256"]);
    // No partial files are left behind.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);

    // An invalid scene is refused at the same revision.
    let refused = run(
        "set_render_scene",
        json!({ "expected_revision": 6, "name": "Bad",
            "camera_eye_mm": [0, 0, 100], "camera_target_mm": [0, 0, 0] }),
    )
    .unwrap_err();
    assert!(refused.to_string().contains("straight"), "{refused}");
    // A bad handoff name is refused before anything is written.
    assert!(
        run(
            "blender_handoff",
            json!({ "scene": scene_id, "name": "../escape" }),
        )
        .is_err()
    );
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);

    // Without an export folder the handoff is out of scope.
    let closed = Headless::new(Workspace::new(host.document()).unwrap(), None, false);
    let error = dispatch(
        &closed,
        &call(),
        "blender_handoff",
        json!({ "scene": scene_id, "name": "studio" }),
    )
    .unwrap_err();
    assert_eq!(error.code, "out_of_scope");
}

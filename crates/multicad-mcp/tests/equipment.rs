use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    model::{self, LevelDefinition, length},
};
use multicad_mcp::{
    Headless, Workspace,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};
fn call(cancel: bool) -> Call {
    Call {
        actor: Actor::local(Channel::Mcp),
        cancel: Arc::new(AtomicBool::new(cancel)),
    }
}
fn host() -> (Headless, EntityId) {
    let mut s = Session::new(Document::new("Equipment control").unwrap()).unwrap();
    let (floor, p) = model::prepare_level(
        &s,
        0,
        Actor::local(Channel::Mcp),
        "Ground floor",
        &LevelDefinition {
            elevation: length(100.),
            height: length(2800.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    (
        Headless::new(Workspace::new(s.document().clone()).unwrap(), None, false),
        floor,
    )
}
fn mm(value: f64) -> Value {
    json!({"value":value,"unit":"mm"})
}
fn run(h: &Headless, name: &str, args: Value) -> Value {
    dispatch(h, &call(false), name, args).unwrap()
}
fn placement(floor: EntityId) -> Value {
    json!({"expected_revision":0,"family":"washing_machine","floor":floor,"host":{"kind":"floor","xy":[mm(1000.),mm(2000.)],"height":mm(0.)},"label":"WM1"})
}
#[test]
fn native_equipment_edit_preserves_identity_pin_host_and_clearance_sources() {
    let (h, floor) = host();
    let created = run(&h, "set_equipment", placement(floor));
    let record = created["record"].clone();
    let first = run(&h, "inspect_equipment", json!({"record":record}));
    assert_eq!(first["pose"]["translation_mm"], json!([1000., 2000., 100.]));
    assert_eq!(first["size_mm"], json!([600., 600., 850.]));
    assert!(first["settings"]["service_envelope"].is_string());
    assert!(first["settings"]["door_envelope"].is_string());
    let changed = run(
        &h,
        "set_equipment",
        json!({"expected_revision":1,"record":record,"size":[mm(650.),mm(620.),mm(900.)],"built_in":true,"service_visible":true,"door_front":mm(500.),"label":""}),
    );
    assert_eq!(changed["instance"], created["instance"]);
    let current = h.document();
    let second = run(&h, "inspect_equipment", json!({"record":record}));
    assert_eq!(second["pin"], first["pin"]);
    assert_eq!(second["attachment"], first["attachment"]);
    assert_eq!(second["size_mm"], json!([650., 620., 900.]));
    assert_eq!(second["settings"]["installation"], "built_in");
    assert_eq!(second["settings"]["label"], Value::Null);
    assert_eq!(
        second["settings"]["service_envelope"],
        first["settings"]["service_envelope"]
    );
    run(&h, "undo", json!({"expected_revision":2}));
    assert_eq!(
        run(&h, "inspect_equipment", json!({"record":record}))["size_mm"],
        first["size_mm"]
    );
    run(&h, "redo", json!({"expected_revision":3}));
    assert_eq!(h.document(), current);
}
#[test]
fn cancelled_stale_wrong_units_or_mount_and_invalid_dimensions_leave_source_unchanged() {
    let (h, floor) = host();
    let before = h.document();
    let base = placement(floor);
    let mut invalid = vec![];
    let mut stale = base.clone();
    stale["expected_revision"] = json!(1);
    invalid.push(stale);
    let mut units = base.clone();
    units["size"] = json!([mm(600.),mm(600.),{"value":900.,"unit":"deg"}]);
    invalid.push(units);
    let mut mount = base.clone();
    mount["family"] = json!("power_outlet_type_f");
    invalid.push(mount);
    let mut size = base.clone();
    size["size"] = json!([mm(0.), mm(600.), mm(900.)]);
    invalid.push(size);
    for args in invalid {
        assert!(dispatch(&h, &call(false), "set_equipment", args).is_err());
        assert_eq!(h.document(), before);
    }
    assert!(dispatch(&h, &call(true), "set_equipment", base).is_err());
    assert_eq!(h.document(), before);
}

#[test]
fn junction_box_uses_the_shared_wall_host_and_applies_in_one_native_transaction() {
    let (h, floor) = host();
    let wall_type = run(&h, "create_wall_type", json!({"expected_revision":0,"name":"Generic wall","thickness":mm(200.),"height":mm(2800.)}))["wall_type"].clone();
    let wall = run(&h, "create_wall", json!({"expected_revision":1,"name":"Wall","wall_type":wall_type,"path_mm":[[0,0],[4000,0]]}))["wall"].clone();
    let before = h.document();
    let args = json!({"expected_revision":2,"family":"junction_box","floor":floor,"host":{"kind":"wall","wall":wall,"segment":0,"left_face":true,"along":mm(1000.),"height":mm(2000.)},"label":"JB1"});
    assert!(dispatch(&h, &call(true), "set_equipment", args.clone()).is_err());
    assert_eq!(h.document(), before);
    let created = run(&h, "set_equipment", args);
    assert_eq!(created["revision"], 3);
    let record = created["record"].clone();
    let inspected = run(&h, "inspect_equipment", json!({"record":record}));
    assert_eq!(inspected["family"], "junction_box");
    assert_eq!(inspected["size_mm"], json!([80., 40., 80.]));
    assert!(inspected["host_error"].is_null());
    let after = h.document();
    run(&h, "undo", json!({"expected_revision":3}));
    assert_eq!(h.document(), before);
    run(&h, "redo", json!({"expected_revision":4}));
    assert_eq!(h.document(), after);
}

#[test]
fn furniture_and_lifts_place_and_resize_on_the_named_floor() {
    for family in [
        "bed",
        "computer_desk",
        "dining_table_two",
        "dining_table_four",
        "dining_table_six",
        "lift_hydraulic",
        "lift_hydraulic_through",
        "lift_counterweight",
        "lift_counterweight_through",
    ] {
        let (h, floor) = host();
        let mut args = placement(floor);
        args["family"] = json!(family);
        let catalog = run(&h, "equipment_profiles", json!({}));
        let default_size = &catalog["families"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["family"] == family)
            .unwrap()["size_mm"];
        let created = run(&h, "set_equipment", args);
        let record = &created["record"];
        let inspect = || run(&h, "inspect_equipment", json!({"record":record}));
        let item = inspect();
        assert_eq!(&item["size_mm"], default_size);
        assert_eq!(item["family"], family);
        let dimensions = if family.starts_with("lift") {
            [2200., 2050., 2550.]
        } else if family == "bed" {
            [1800., 2100., 920.]
        } else {
            [1680., 1550., 1100.]
        };
        run(
            &h,
            "set_equipment",
            json!({"expected_revision":1,"record":record,"size":dimensions.map(mm)}),
        );
        let resized = inspect();
        assert_eq!(resized["size_mm"], json!(dimensions));
        assert_eq!(resized["instance"], created["instance"]);
        assert_eq!(resized["pin"], item["pin"]);
        assert_eq!(
            resized["pose"]["translation_mm"],
            json!([1000., 2000., 100.])
        );
    }
}

#[test]
fn vertical_equipment_edit_retains_settings_and_rejects_bad_stops_atomically() {
    for family in ["lift_hydraulic", "service_shaft"] {
        let (h, floor) = host();
        let levels=[("First",3000.),("Top",6400.)].into_iter().enumerate().map(|(index,(name,z))|{
            run(&h,"set_level",json!({"expected_revision":index,"name":name,"elevation":mm(z),"height":mm(2800.),"slab_thickness":mm(200.)}))["level"].clone()
        }).collect::<Vec<_>>();
        let mut args = placement(floor);
        args["expected_revision"] = json!(2);
        args["family"] = json!(family);
        args["end_level"] = levels[1].clone();
        args["skipped_levels"] = json!([levels[0]]);
        args["pit_depth"] = mm(900.);
        if family == "service_shaft" {
            assert!(dispatch(&h, &call(false), "set_equipment", args.clone()).is_err());
            args.as_object_mut().unwrap().remove("pit_depth");
        } else {
            args["machine_room_height"] = mm(2200.);
        }
        let created = run(&h, "set_equipment", args);
        let record = &created["record"];
        let inspect = || run(&h, "inspect_equipment", json!({"record":record}));
        let saved = inspect();
        assert_eq!(
            saved["stops"],
            json!([[0., true], [2900., false], [6300., true]])
        );
        let mut bad_edits = vec![
            json!({"skipped_levels":[levels[0],levels[0]]}),
            json!({"end_level":floor}),
            json!({"pit_depth":mm(-20.)}),
            json!({"size":[mm(1600.),mm(1200.),mm(3500.)]}),
        ];
        if family == "lift_hydraulic" {
            bad_edits.extend([
                json!({"skipped_levels":[floor]}),
                json!({"skipped_levels":[levels[1]]}),
                json!({"shaft_access":"floor_hatches"}),
            ]);
        }
        for bad in bad_edits {
            let mut request = bad;
            request["expected_revision"] = json!(3);
            request["record"] = record.clone();
            assert!(dispatch(&h, &call(false), "set_equipment", request).is_err());
        }
        assert_eq!(inspect(), saved);
        run(
            &h,
            "set_equipment",
            json!({"expected_revision":3,"record":record,"skipped_levels":[]}),
        );
        let all = inspect();
        assert_eq!(all["stops"][1], json!([2900., true]));
        if family == "lift_hydraulic" {
            assert_eq!(all["settings"]["vertical"]["pit_depth_mm"], 900.);
            assert_eq!(all["settings"]["vertical"]["machine_room_height_mm"], 2200.);
        }
        run(
            &h,
            "set_equipment",
            json!({"expected_revision":4,"record":record,"end_level":floor,"pit_depth":mm(0.),"machine_room_height":mm(0.)}),
        );
        if family == "lift_hydraulic" {
            assert!(inspect()["settings"]["vertical"].is_null());
        } else {
            run(
                &h,
                "set_equipment",
                json!({"expected_revision":5,"record":record,"end_level":levels[1],"skipped_levels":[floor,levels[1]],"shaft_access":"floor_hatches"}),
            );
            let floors = inspect();
            assert_eq!(
                floors["stops"],
                json!([[0., false], [2900., true], [6300., false]])
            );
            assert_eq!(floors["settings"]["vertical"]["access"], "floor_hatches");
            run(
                &h,
                "set_equipment",
                json!({"expected_revision":6,"record":record,"shaft_access":"wall_doors"}),
            );
            let walls = inspect();
            assert_eq!(walls["stops"], floors["stops"]);
            assert_eq!(walls["settings"]["vertical"]["access"], "wall_doors");
        }
    }
}

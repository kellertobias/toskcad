//! STEP exports of repaired and healed hardware also report the written
//! file's own raw boundary volume, separately from the decoded material.
use multicad_core::{
    commands::{Actor, Channel},
    document::Document,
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
        actor: Actor::local(Channel::Mcp),
        cancel: Arc::new(AtomicBool::new(false)),
    }
}
fn mm(v: f64) -> Value {
    json!({"value":v,"unit":"mm"})
}
fn deg(v: f64) -> Value {
    json!({"value":v,"unit":"deg"})
}
fn export(recipe: Value) -> Value {
    let directory = tempfile::tempdir().unwrap();
    let host = Headless::with_geometry_backend(
        Workspace::new(Document::new("Raw boundary").unwrap()).unwrap(),
        Some(directory.path().into()),
        false,
        GeometryBackend::Rust,
    );
    let created = dispatch(
        &host,
        &call(),
        "set_mechanical_part",
        json!({"expected_revision":0,"name":"Part","recipe":recipe}),
    )
    .unwrap();
    dispatch(
        &host,
        &call(),
        "export_step",
        json!({"part":created["part"],"file_name":"part.step"}),
    )
    .unwrap()["step_verification"]
        .clone()
}
fn pair(value: &Value) -> [f64; 2] {
    [0, 1].map(|i| value[i].as_f64().unwrap())
}
/// The raw volume agrees with the decoded interval within the provider's
/// stated error, and the trims it was read with are proved to 1e-7 mm.
fn assert_raw_agrees(label: &str, receipt: &Value, decoded: [f64; 2]) {
    let raw = &receipt["raw_boundary"];
    let volume = raw["volume_mm3"].as_f64().unwrap();
    let error = raw["volume_error_mm3"].as_f64().unwrap();
    assert!(
        volume > 0. && (0. ..=1e-4).contains(&error),
        "{label} {raw}"
    );
    let middle = decoded[0].midpoint(decoded[1]);
    let half = (decoded[1] - decoded[0]) / 2.;
    assert!(
        (volume - middle).abs() <= error + half,
        "{label} raw {volume} ± {error} decoded {decoded:?}"
    );
    assert!(raw["trim_edges_checked"].as_u64().unwrap() > 0);
    assert!(raw["trim_maximum_deviation_mm"].as_f64().unwrap() <= 1e-7);
}

#[test]
fn phillips_exports_report_their_raw_boundary_beside_the_decoded_repair() {
    for (fit, members, method) in [
        (
            "metric_6g_external",
            "authored_phillips_members",
            "decoded_authored_repair",
        ),
        (
            "nominal_basic",
            "periodic_members",
            "decoded_periodic_repair",
        ),
    ] {
        let mut thread = json!({"plane":"yz","origin":[mm(10.),mm(20.),mm(30.)],
            "family":"iso_metric","major_diameter":mm(3.),"pitch":mm(0.5),"length":mm(8.),
            "representation":"modeled","fit":fit,"hand":"right"});
        if fit == "metric_6g_external" {
            thread["metric_fit_engagement"] = json!({"kind":"normal_group_assumed"});
        }
        let receipt = export(json!({
            "kind":"machine_screw","underhead_length":mm(9.),"shank_diameter":mm(3.),
            "head":{"kind":"pan","diameter":mm(5.6),"height":mm(2.4),"crown_radius":mm(3.),
                "top_land_diameter":mm(4.2),"neck_radius":mm(0.1)},
            "drive":{"kind":"phillips_h","profile":{"size":"h1","mouth_diameter":mm(3.),
                "mouth_radius":mm(0.5),"b_width":mm(0.955),"g_diameter":mm(1.27),
                "tilt_angle":deg(7.),"outer_flank_angle":deg(26.5),"floor_angle":deg(28.),
                "outer_corner_angle":deg(92.),
                "inner":{"kind":"shallow_v","angle":deg(138.),"e_width":mm(0.435)}}},
            "thread":thread}));
        assert_eq!(receipt["method"], method);
        let decoded = pair(&receipt[members][0]["decoded_volume_bounds_mm3"]);
        assert_raw_agrees(fit, &receipt, decoded);
    }
}

#[test]
fn hanger_exports_report_their_raw_boundary_beside_the_healed_material() {
    for recipe in [
        json!({"kind":"hanger_bolt"}),
        json!({"kind":"hanger_bolt","origin":[mm(10.),mm(20.),mm(30.)],"plane":"yz"}),
    ] {
        let receipt = export(recipe);
        assert_eq!(receipt["method"], "decoded_support_healing");
        let healed = pair(&receipt["healed_members"][0]["healed_volume_bounds_mm3"]);
        assert_raw_agrees("hanger", &receipt, healed);
        // The raw faces also lie inside the healed interval itself.
        let volume = receipt["raw_boundary"]["volume_mm3"].as_f64().unwrap();
        assert!(healed[0] <= volume && volume <= healed[1]);
    }
}

#[test]
fn other_exports_keep_their_existing_receipts_without_a_raw_boundary() {
    // A clipped NPT head is verified against its sewn reference only.
    use multicad_core::model;
    let intent = model::NptThreadIntent {
        form: model::NptThreadForm::External,
        size: model::NptThreadSize::OneEighth,
        gauge: model::NptGaugeConvention::Nbs1959PlainFace,
        truncation: model::NptTruncationTarget::MidpointConeParallel,
    };
    let (major, length) = (intent.base_major_mm(), intent.default_length_mm());
    let thread = json!({"family":"npt","fit":"npt_historical_midpoint",
        "representation":"modeled","major_diameter":mm(major),
        "pitch":mm(intent.preset().pitch_mm),"length":mm(length),"plane":"xy",
        "origin":[mm(0.),mm(0.),mm(0.)],"npt":intent});
    let receipt = export(json!({"kind":"machine_screw","underhead_length":mm(length),
        "shank_diameter":mm(major),
        "head":{"kind":"external_hex","across_flats":mm(18.),"height":mm(3.)},
        "drive":{"kind":"external_hex"},"thread":thread}));
    assert_eq!(receipt["method"], "authored_mapped_head_reference");
    assert!(receipt.get("raw_boundary").is_none_or(Value::is_null));
}

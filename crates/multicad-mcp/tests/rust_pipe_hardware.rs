//! Real pipe-hardware commands preserve source intent and transaction state.
use multicad_core::{
    commands::{Actor, Channel},
    document::{Document, EntityId},
    model,
    project_file::{self, ProjectFile},
};
use multicad_mcp::{
    Headless, Storage, Workspace,
    tools::{Call, dispatch},
};
use multicad_model::GeometryBackend;
use serde_json::{Value, json};
use std::sync::{Arc, atomic::AtomicBool};

struct Store;
impl Storage for Store {
    fn open(&mut self, path: &std::path::Path) -> Result<ProjectFile, String> {
        project_file::read(
            &mut std::fs::File::open(path).map_err(|e| e.to_string())?,
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .map(|read| read.project)
    }
    fn save(&mut self, path: &std::path::Path, project: &ProjectFile) -> Result<(), String> {
        project_file::write(
            project,
            &mut std::fs::File::create(path).map_err(|e| e.to_string())?,
            Default::default(),
        )
        .map_err(|e| e.to_string())
    }
}
fn call(cancel: bool) -> Call {
    Call {
        actor: Actor {
            id: "mcp:original-pipe-hardware".into(),
            channel: Channel::Mcp,
        },
        cancel: Arc::new(AtomicBool::new(cancel)),
    }
}
fn run(host: &Headless, tool: &str, args: Value) -> Value {
    dispatch(host, &call(false), tool, args).unwrap()
}
fn mm(value: f64) -> Value {
    json!({"value":value,"unit":"mm"})
}
fn recipe(npt: bool, head: bool) -> Value {
    let (family, fit, field, intent, major, pitch, length) = if npt {
        let intent = model::NptThreadIntent {
            form: if head {
                model::NptThreadForm::External
            } else {
                model::NptThreadForm::Internal
            },
            size: model::NptThreadSize::OneEighth,
            gauge: model::NptGaugeConvention::Nbs1959PlainFace,
            truncation: model::NptTruncationTarget::MidpointConeParallel,
        };
        (
            "npt",
            "npt_historical_midpoint",
            "npt",
            json!(intent),
            intent.base_major_mm(),
            intent.preset().pitch_mm,
            intent.default_length_mm(),
        )
    } else {
        let intent = model::PipeThreadIntent {
            form: if head {
                model::PipeThreadForm::R
            } else {
                model::PipeThreadForm::Rc
            },
            size: model::PipeThreadSize::OneEighth,
            gauge: model::PipeGaugeConvention::Iso7Nominal1994,
        };
        (
            "bspt",
            "bspt_nominal",
            "pipe",
            json!(intent),
            intent.base_major_mm(),
            intent.preset().pitch_mm,
            intent.default_length_mm(),
        )
    };
    let mut thread = json!({
        "family":family,"fit":fit,"representation":"modeled",
        "major_diameter":mm(major),"pitch":mm(pitch),"length":mm(length),
        "plane":"yz","origin":[mm(11.),mm(-7.),mm(5.)]
    });
    thread[field] = intent;
    if head {
        json!({"kind":"machine_screw","underhead_length":mm(length),"shank_diameter":mm(major),
            "head":{"kind":"external_hex","across_flats":mm(18.),"height":mm(3.)},
            "drive":{"kind":"external_hex"},"thread":thread})
    } else {
        json!({"kind":"hex_nut","across_flats":mm(18.),"thread":thread})
    }
}

#[test]
fn original_pipe_hardware_commands_edit_undo_reopen_and_export_supported_npt_heads_atomically() {
    for npt in [true, false] {
        for head in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("original-pipe-hardware.tcd");
            Store
                .save(
                    &path,
                    &ProjectFile::new(Document::new("Original pipe hardware").unwrap()).unwrap(),
                )
                .unwrap();
            let open = || {
                Headless::with_geometry_backend(
                    Workspace::project(path.clone(), Box::new(Store)).unwrap(),
                    Some(directory.path().into()),
                    false,
                    GeometryBackend::Rust,
                )
            };
            let host = open();
            let support = run(&host, "mechanical_part_profiles", json!({}));
            assert_eq!(
                support["active_geometry_support"]["pipe_hardware"]["manufacturing_mesh"],
                true
            );
            assert_eq!(
                support["active_geometry_support"]["pipe_hardware"]["step"],
                true
            );
            assert_eq!(
                support["active_geometry_support"]["pipe_hardware"]["step_supported"],
                json!([
                    {"thread_family":"npt","kind":"machine_screw"},
                    {"thread_family":"npt","kind":"hex_nut"},
                    {"thread_family":"bspt","kind":"machine_screw"},
                    {"thread_family":"bspt","kind":"hex_nut"}
                ])
            );
            let pipe_support = &support["active_geometry_support"]["pipe_hardware"];
            assert_eq!(pipe_support["hand"], "right");
            assert_eq!(pipe_support["starts"], 1);
            assert_eq!(pipe_support["end_treatments"], false);
            let request =
                json!({"expected_revision":0,"name":"Original pipe law","recipe":recipe(npt,head)});
            let before = host.document();
            assert_eq!(
                dispatch(&host, &call(true), "set_mechanical_part", request.clone())
                    .unwrap_err()
                    .code,
                "cancelled"
            );
            assert_eq!(host.document(), before);
            let created = run(&host, "set_mechanical_part", request);
            let feature: EntityId = serde_json::from_value(created["feature"].clone()).unwrap();
            let original = model::read_mechanical_part(&host.document(), feature)
                .unwrap()
                .parameters;
            let mut edit = json!({"kind":if head {"machine_screw"} else {"hex_nut"}});
            if head {
                edit["head"] = json!({"kind":"external_hex","across_flats":mm(20.)});
            } else {
                edit["across_flats"] = mm(20.);
            }
            let changed = run(
                &host,
                "set_mechanical_part",
                json!({"expected_revision":1,"feature":feature,"recipe":edit}),
            );
            assert_eq!(changed["part"], created["part"]);
            let saved = host.document();
            let source = model::read_mechanical_part(&saved, feature)
                .unwrap()
                .parameters;
            let thread = match &source {
                model::MechanicalPartParameters::MachineScrew { thread, .. }
                | model::MechanicalPartParameters::HexNut { thread, .. } => thread,
                _ => unreachable!(),
            };
            assert_eq!(
                thread.family,
                if npt {
                    model::ThreadFamily::Npt
                } else {
                    model::ThreadFamily::Bspt
                }
            );
            let initial_thread = match &original {
                model::MechanicalPartParameters::MachineScrew { thread, .. }
                | model::MechanicalPartParameters::HexNut { thread, .. } => thread,
                _ => unreachable!(),
            };
            assert_eq!(
                thread, initial_thread,
                "an across-flats edit must preserve the original law and datum"
            );
            run(&host, "undo", json!({"expected_revision":2}));
            assert_eq!(
                model::read_mechanical_part(&host.document(), feature)
                    .unwrap()
                    .parameters,
                original
            );
            run(&host, "redo", json!({"expected_revision":3}));
            assert_eq!(host.document(), saved);
            let mut invalid = json!({"kind":if head {"machine_screw"} else {"hex_nut"}});
            if head {
                invalid["head"] = json!({"kind":"external_hex","across_flats":mm(1.)});
            } else {
                invalid["across_flats"] = mm(1.);
            }
            assert!(
                dispatch(
                    &host,
                    &call(false),
                    "set_mechanical_part",
                    json!({"expected_revision":4,"feature":feature,"recipe":invalid})
                )
                .is_err()
            );
            assert_eq!(host.document(), saved);
            let output = directory.path().join("unavailable.step");
            std::fs::write(&output, b"existing output").unwrap();
            let arguments = json!({"part":created["part"],"file_name":"unavailable.step"});
            // A superseded export never replaces the existing file.
            assert!(dispatch(&host, &call(true), "export_step", arguments.clone()).is_err());
            assert_eq!(std::fs::read(&output).unwrap(), b"existing output");
            // Clipped NPT heads write one mapped item; BSPT heads and all nuts
            // keep their retained thread tables beside exact hex stock.
            let exported = run(&host, "export_step", arguments);
            let receipt = &exported["step_verification"];
            let mapped = npt && head;
            assert_eq!(
                receipt["method"],
                if mapped {
                    "authored_mapped_head_reference"
                } else {
                    "authored_retained_hex_stock"
                }
            );
            let proof = &receipt["authored_head"];
            let volume = proof["world_sewn_volume_bounds_mm3"].as_array().unwrap();
            let [lo, hi] = [0, 1].map(|i| volume[i].as_f64().unwrap());
            assert!(0. < lo && lo <= hi);
            for field in [
                "world_sewn_reference_position_error_mm",
                "head_author_corner_error_mm",
                "factor_chain_discrepancy_mm",
            ] {
                assert!(proof[field].as_f64().unwrap() <= 1e-7, "{field}");
            }
            assert_eq!(
                std::fs::read_to_string(&output)
                    .unwrap()
                    .contains("MAPPED_ITEM"),
                mapped
            );
            // Retained hex-stock files import back as typed pipe hardware in
            // a fresh project with the exported volume.
            if !mapped {
                let other = directory.path().join("imported-pipe-hardware.tcd");
                Store
                    .save(
                        &other,
                        &ProjectFile::new(Document::new("Imported pipe hardware").unwrap())
                            .unwrap(),
                    )
                    .unwrap();
                let importer = Headless::with_geometry_backend(
                    Workspace::project(other, Box::new(Store)).unwrap(),
                    Some(directory.path().into()),
                    false,
                    GeometryBackend::Rust,
                );
                let bytes = std::fs::metadata(&output).unwrap().len() as usize;
                let imported = run(
                    &importer,
                    "import_step",
                    json!({"expected_revision":0,"file_name":"unavailable.step"}),
                );
                assert_eq!(imported["parts"].as_array().unwrap().len(), 1);
                // Files over the 8 MiB stored-source budget are kept in the
                // exact compact form (approved 2026-11-26).
                let source = EntityId::parse(imported["source"].as_str().unwrap()).unwrap();
                let stored =
                    multicad_core::model::imports::read_step_source(&importer.document(), source)
                        .unwrap();
                assert_eq!(
                    stored.encoding == multicad_core::model::imports::StepEncoding::RustStepCompact,
                    bytes > multicad_core::model::imports::MAX_STEP_BREP_BYTES,
                    "{bytes}"
                );
                assert!(
                    stored.solids[0].brep.len()
                        <= multicad_core::model::imports::MAX_STEP_BREP_BYTES
                );
                let model = run(&importer, "evaluate_model", json!({}));
                let volume = model["parts"][0]["volume_mm3"].as_f64().unwrap();
                let expected = exported["model_volume_mm3"].as_f64().unwrap();
                assert!(
                    (volume - expected).abs() <= 1e-6 * expected,
                    "{volume} {expected}"
                );
            }
            assert_eq!(host.document(), saved);
            run(&host, "save_project", json!({"expected_revision":4}));
            drop(host);
            let cold = open();
            assert_eq!(cold.document(), saved);
            assert_eq!(
                model::read_mechanical_part(&cold.document(), feature)
                    .unwrap()
                    .parameters,
                source
            );
            let model = run(&cold, "evaluate_model", json!({}));
            assert_eq!(model["parts"][0]["solid_count"], 1);
        }
    }
}

#[test]
fn exported_clipped_npt_heads_import_from_their_mapped_file_in_a_fresh_project() {
    for (plane, origin) in [("xy", [0., 0., 0.]), ("yz", [11., -7., 5.])] {
        let directory = tempfile::tempdir().unwrap();
        let open = |title: &str| {
            Headless::with_geometry_backend(
                Workspace::new(Document::new(title).unwrap()).unwrap(),
                Some(directory.path().into()),
                false,
                GeometryBackend::Rust,
            )
        };
        let host = open("Clipped NPT head");
        let mut recipe = recipe(true, true);
        recipe["thread"]["plane"] = json!(plane);
        recipe["thread"]["origin"] = json!(origin.map(mm));
        let created = run(
            &host,
            "set_mechanical_part",
            json!({"expected_revision":0,"name":"NPT head","recipe":recipe}),
        );
        let exported = run(
            &host,
            "export_step",
            json!({"part":created["part"],"file_name":"head.step"}),
        );
        assert_eq!(
            exported["step_verification"]["method"],
            "authored_mapped_head_reference"
        );
        let text = std::fs::read_to_string(directory.path().join("head.step")).unwrap();
        assert_eq!(text.matches("MAPPED_ITEM(").count(), 1);
        let source = run(&host, "evaluate_model", json!({}))["parts"][0].clone();
        let importer = open("Imported NPT head");
        let imported = run(
            &importer,
            "import_step",
            json!({"expected_revision":0,"file_name":"head.step"}),
        );
        assert_eq!(imported["parts"].as_array().unwrap().len(), 1, "{plane}");
        let part = run(&importer, "evaluate_model", json!({}))["parts"][0].clone();
        assert_eq!(part["solid_count"], 1);
        let volume = part["volume_mm3"].as_f64().unwrap();
        let expected = source["volume_mm3"].as_f64().unwrap();
        assert!(
            (volume - expected).abs() <= 1e-9 * expected,
            "{plane} {volume} {expected}"
        );
        for side in ["min", "max"] {
            for axis in 0..3 {
                let a = part["bounds_mm"][side][axis].as_f64().unwrap();
                let b = source["bounds_mm"][side][axis].as_f64().unwrap();
                assert!((a - b).abs() <= 1e-9, "{plane} {side} {axis} {a} {b}");
            }
        }
    }
}

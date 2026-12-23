//! The `multicad-mcp` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod actual_clipped_head_import;
mod architectural_symbols;
mod bevel_gears;
mod cabinetry;
mod cascade_delete;
mod compound_cutouts;
mod curved_region_extrude;
mod custom_connection_commands;
mod dimension_preflight;
mod drawing_definition;
mod drawing_export;
mod engraving;
mod equipment;
mod extrude_targets;
mod face_extrude;
mod fdm;
mod fences;
mod filleted_box_face_circle;
mod fixture_tables;
mod frame;
mod frame_outputs;
mod gear_coverage;
mod gear_pairs;
mod gears;
mod guides;
mod imports;
mod internal_gears;
mod levels;
mod mechanical_parts;
mod metric_internal_entry;
mod metric_internal_relief;
mod npt_source_lifecycle;
mod open_section_stock;
mod owner_reconciliation;
mod panel_grain;
mod parameter_preflight;
mod plants;
mod profile_connections;
mod raw_step_boundary;
mod reference_repair;
mod render;
mod rounded_threads;
mod rust_double_helical;
mod rust_drawing_guides;
mod rust_hanger_step;
mod rust_hexalobular_screws;
mod rust_internal_thread_treatments;
mod rust_phillips_screws;
mod rust_pipe_hardware;
mod rust_pipe_threads;
mod rust_scene_family_drawings;
mod rust_wood_insert_step;
mod schedules;
mod screw_connections;
mod screw_profiles;
mod sheet_metal;
mod sketch_profile_stock;
mod standard_section_stock;
mod surface_bodies;
mod surface_placement;
mod surface_split;
mod surface_structure;
mod symbol_plans;
mod symbols;
mod text;
mod threads;
mod tools;
mod walls;
mod weldment;
mod wood_boxes;
mod wood_screws;
mod worm_gears;

// Helpers shared by several test modules, loaded once.
#[path = "metric_single_internal_support/mod.rs"]
mod metric_single_internal_support;

/// Every top-level test file is built: as a module of this binary or as a
/// test target of its own. With `autotests = false`, a new `tests/*.rs` file
/// declared nowhere would otherwise never build or run.
#[test]
fn every_test_file_is_built() {
    let declared: std::collections::BTreeSet<&str> = include_str!("main.rs")
        .lines()
        .filter_map(|line| line.strip_prefix("mod ")?.strip_suffix(';'))
        .collect();
    let files: std::collections::BTreeSet<String> =
        std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|e| e == "rs"))
            .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
            .filter(|stem| stem != "main")
            .collect();
    // Files whose helpers load further modules or crate sources stay test
    // binaries of their own, listed as [[test]] targets in Cargo.toml.
    let separate: std::collections::BTreeSet<&str> = include_str!("../Cargo.toml")
        .lines()
        .filter_map(|line| line.strip_prefix("path = \"tests/")?.strip_suffix(".rs\""))
        .collect();
    let missing: Vec<_> = files
        .iter()
        .filter(|f| !declared.contains(f.as_str()) && !separate.contains(f.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "declare each tests/*.rs file as `mod name;` in tests/main.rs \
         or as a [[test]] target in Cargo.toml: {missing:?}"
    );
}

//! The `multicad-core` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod analytic_references;
mod cascade_delete;
mod commands;
mod compound_cutouts;
mod control_ledger;
mod dimension_literals;
mod document;
mod drawing_annotations;
mod drawing_pages;
mod drawing_scales;
mod drawing_views;
mod equipment_attachment;
mod equipment_catalog;
mod exact_trim;
mod export_sets;
mod fence_construction;
mod fence_layout;
mod fence_records;
mod hexalobular_contours;
mod hierarchy;
mod instance_placement;
mod library_symbol_placement;
mod materials;
mod measurements;
mod model_advanced;
mod model_assembly;
mod model_automatic_operation;
mod model_bevel_gears;
mod model_boolean;
mod model_buttress_threads;
mod model_cardinal;
mod model_connection_receivers;
mod model_custom_connection_hardware;
mod model_edge_treatment;
mod model_evaluation;
mod model_extrude;
mod model_extrude_boolean;
mod model_extrude_group;
mod model_gear_coverage;
mod model_gear_pairs;
mod model_gears;
mod model_internal_gears;
mod model_lead_screw_threads;
mod model_machine_screws;
mod model_mechanical_catalog;
mod model_mechanical_parts;
mod model_metric_engagement;
mod model_metric_fits;
mod model_npt_threads;
mod model_pipe_threads;
mod model_primitives_revolve;
mod model_rack_gears;
mod model_reshape;
mod model_round_threads;
mod model_rounded_threads;
mod model_scale;
mod model_screw_connection_axis;
mod model_screw_connection_seating;
mod model_screw_length_input;
mod model_screw_profiles;
mod model_sheet_profile_cut;
mod model_shifted_external_gears;
mod model_split;
mod model_surface_split;
mod model_taper;
mod model_termination;
mod model_thread_mating;
mod model_threads;
mod model_transfer;
mod model_transform;
mod model_unified_threads;
mod model_weld_schedule_order;
mod model_wood_screws;
mod model_worm_gears;
mod occurrence_external;
mod outward_attachment;
mod parameters;
mod placement_batch;
mod plants;
mod preparation_snapshot;
mod print_plate;
mod project_file;
mod references;
mod sketch;
mod sketch_bindings;
mod sketch_circular_trim;
mod sketch_corner_shapes;
mod sketch_draw;
mod sketch_external;
mod sketch_external_compose;
mod sketch_import;
mod sketch_line_cells;
mod sketch_overlap_cells;
mod sketch_pattern;
mod sketch_planes;
mod sketch_point;
mod sketch_regions;
mod sketch_shapes;
mod sketch_spline;
mod sketch_transform;
mod sketch_trim;
mod symbols;
mod thread_representation_capability;
mod thread_representation_parameter;
mod thread_representation_update;
mod wall_junctions;
mod wall_layers;
mod wood_boxes;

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

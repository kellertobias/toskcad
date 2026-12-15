//! The `multicad-model` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod advanced;
mod alignment;
mod architectural_symbols;
mod assemblies;
mod assembly_definition_sources;
mod assembly_exports;
mod assembly_inspection;
mod bend_schedule_preview;
mod bevel_gears;
mod booleans;
mod buttress_threads;
mod cabinetry;
mod cabinetry_joint_component;
mod cabinetry_joint_follow;
mod cabinetry_joints;
mod cabinetry_loose_tenon;
mod cabinetry_machining;
mod cabinetry_shelf_pins;
mod cached_compile_probe;
mod cardinal;
mod compiler;
mod composition_cache;
mod compound_cutouts;
mod concave_scale;
mod connection_parallel_queries;
mod connection_receivers;
mod connection_root_retry_factory;
mod connection_seating;
mod countersunk_import;
mod curved_region_extrude;
mod custom_connection_hardware;
mod custom_screw_connections;
mod cylinder_chamfer;
mod cylinder_draft;
mod derived_boolean_references;
mod developed_sheet_budget;
mod drawing_annotations;
mod drawing_concurrency;
mod drawing_exports;
mod drawing_scales;
mod drawings;
mod edge_treatment;
mod equipment_catalog;
mod equipment_exports;
mod export_sets;
mod extrude_group;
mod extrude_group_conversion;
mod extrude_targets;
mod face_profiles;
mod face_sketch_cells;
mod fdm_aids;
mod fdm_contact;
mod fences;
mod filleted_box_face_circle;
mod fixture_tables;
mod fractional_cylinder;
mod frame;
mod frame_fasteners;
mod frame_joints;
mod frame_outputs;
mod gear_coverage;
mod gear_pairs;
mod gears;
mod guides;
mod hanger_material_stack;
mod headed_thread_import;
mod hex_nut_step;
mod imported_convex_booleans;
mod imported_face_identity;
mod imports;
mod internal_gears;
mod layered_walls;
mod lead_screw_threads;
mod levels;
mod machine_screw_catalog;
mod machine_screw_profiles;
mod machine_screws;
mod measurements;
mod mechanical_bom;
mod mechanical_parts;
mod mesh_exports;
mod metric_engagement;
mod metric_fit_threads;
mod metric_internal_entry;
mod metric_internal_relief;
mod metric_treatment_exact_extent;
mod modeling_copy;
mod multistart_threads;
mod native_intersection_proofs;
mod npt_threads;
mod nut_representation_binding;
mod occurrence_external;
mod occurrence_external_review;
mod occurrences;
mod open_section_joints;
mod open_section_member;
mod overrun_thread_prefix;
mod panel_grain_drawings;
mod panel_placement;
mod parallel_cylinder_queries;
mod parameter_workflow;
mod partial_chain_fillet;
mod partial_thread_receivers;
mod phillips_supplied_source;
mod pipe_threads;
mod placement_batch;
mod planar_dxf;
mod planar_intersection;
mod plant_plans;
mod planting_exports;
mod planting_step;
mod primitive_box_admission;
mod print_packages;
mod prism_fillet;
mod prism_hole_fillet;
mod profile_connections;
mod project_references;
mod rack_gears;
mod raw_concave_booleans;
mod render_handoff;
mod reshape;
mod round_threads;
mod rounded_tube_corner_copes;
mod rounded_tube_cuts;
mod rounded_tube_member;
mod runtime;
mod rust_annulus_mirror;
mod rust_apartment_drawing;
mod rust_architecture;
mod rust_authored_hanger;
mod rust_authored_taper;
mod rust_backend;
mod rust_bevel_compound;
mod rust_bevel_gears;
mod rust_blind_tap;
mod rust_box_booleans;
mod rust_chamfered_drawing;
mod rust_coaxial_cuts;
mod rust_coaxial_join;
mod rust_connection_washers;
mod rust_cosmetic_fasteners;
mod rust_cosmetic_thread_families;
mod rust_cosmetic_threads;
mod rust_countersinks;
mod rust_countersunk_connection;
mod rust_curved_drawer;
mod rust_curved_drawer_cut;
mod rust_custom_wood_screws;
mod rust_cylinder_blind_counterbore;
mod rust_cylinder_fillet;
mod rust_cylinder_mirror;
mod rust_direct_wood_contact;
mod rust_double_helical;
mod rust_drawer_axial_cut;
mod rust_drawer_bosses;
mod rust_drawer_coupon;
mod rust_external_threads;
mod rust_formed_sheet;
mod rust_front_panel_drawing;
mod rust_gearbox_drawing;
mod rust_hanger_connections;
mod rust_hardware_material_booleans;
mod rust_helical_tube_cut;
mod rust_hexalobular_heads;
mod rust_internal_gears;
mod rust_internal_thread_treatments;
mod rust_lead_buttress_threads;
mod rust_literal_npt_import;
mod rust_normal_sweep;
mod rust_occurrences;
mod rust_orthogonal_bores;
mod rust_pattern_step;
mod rust_phillips_heads;
mod rust_pierced_channel_drawing;
mod rust_pierced_sheet;
mod rust_pipe_hardware;
mod rust_planar_drawer;
mod rust_profiled_heads;
mod rust_provider_routing;
mod rust_rack_cut;
mod rust_receiving_entry_chamfer;
mod rust_receiving_terminal_relief;
mod rust_retained_step;
mod rust_rounded_threads;
mod rust_seated_blind_tap;
mod rust_spline_drawing;
mod rust_spline_extrude;
mod rust_spur_gears;
mod rust_thread_end_relief;
mod rust_thread_entry_chamfer;
mod rust_threads;
mod rust_toolcase_handle;
mod rust_twisted_compound;
mod rust_unified_threads;
mod rust_wood_insert;
mod rust_wood_insert_connection;
mod rust_wood_insert_step;
mod rust_worm_gears;
mod scale;
mod schedule_outputs;
mod schedules;
mod screw_connection_axis;
mod screw_connection_kinematics;
mod screw_connection_library;
mod screw_connections;
mod shared_pair_cycles;
mod sheet_dxf;
mod sheet_flange_guides;
mod sheet_forming;
mod sheet_hardware;
mod sheet_metal;
mod sheet_profile_cut;
mod sheet_unfold;
mod shifted_helical_coverage;
mod sketch_external;
mod sketch_import;
mod sketch_profile_member;
mod slotted_profile_member;
mod source_repair;
mod spline_cap_relief;
mod spline_trim;
mod split;
mod split_explicit;
mod stairwells;
mod standard_section_member;
mod surface_drawings;
mod surface_exports;
mod surface_imports;
mod surface_placement;
mod surface_split;
mod surface_structure;
mod symbol_definition_gate;
mod symbol_occurrence_cache;
mod symbol_template_proofs;
mod taper;
mod targets;
mod terminations;
mod thread_mating;
mod threads;
mod three_mf_indexed_manifold;
mod tilted_draft;
mod transfer;
mod transform;
mod vertical_cutouts;
mod walls;
mod washer_catalog;
mod weldment;
mod whitworth_threads;
mod wood_boxes;
mod wood_screws;
mod worm_gears;

// Helpers shared by several test modules, loaded once.
#[path = "support/axis_solids.rs"]
mod axis_solids;
#[path = "common/mod.rs"]
#[allow(dead_code)]
mod common;
#[path = "support/custom_screw_connections.rs"]
mod custom_screw_connections_support;
#[path = "support/drawer_oracle.rs"]
mod drawer_oracle;
#[path = "metric_single_internal_support/mod.rs"]
mod metric_single_internal_support;
#[path = "support/rust_panel.rs"]
mod rust_panel;
#[path = "support/rust_polygon.rs"]
#[allow(dead_code)]
mod rust_polygon;
#[path = "support/saved_prism.rs"]
mod saved_prism;
#[path = "../../multicad-mcp/tests/support/screw_connection.rs"]
mod screw_connection;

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

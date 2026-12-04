//! The `multicad-kernel` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod actual_clipped_head_embedding;
mod actual_clipped_head_provider;
mod actual_clipped_head_public_import;
mod actual_clipped_head_step;
mod advanced_basics;
mod advanced_concurrency;
mod advanced_profiles;
mod advanced_solids;
mod affine;
mod analytic_geometry;
mod anonymous_round_cut_references;
mod asymmetric_root_threads;
mod axial_pipe_threads;
mod blind_thread_frame_precision;
mod box_corner_chamfer;
mod cap_roles;
mod clearance_booleans;
mod coaxial_circle_distance;
mod compound_thread_display;
mod concave_scale;
mod connection_blind_bore;
mod connection_bore_placement;
mod counterbored_blind_thread;
mod counterbored_stock;
mod countersunk_stock;
mod curved_minimum_distance;
mod curved_region_box_booleans;
mod curves;
mod cylinder_cap_frames;
mod cylinder_chamfer;
mod cylinder_draft;
mod cylinder_frame_precision;
mod cylinder_point_distance;
mod cylinder_prism_inspection;
mod derived_boolean_references;
mod display;
mod distance;
mod drawing;
mod drawing_inventory;
mod drilled_box_intersection;
mod edge_treatment;
mod exact_text;
mod external_receiving_threads;
mod face_measurements;
mod factored_planar_queries;
mod gears;
mod geometry;
mod headed_thread_import;
mod hex_nut_source;
mod hex_nut_step;
mod imported_convex_booleans;
mod interference;
mod internal_gears;
mod knuckle_threads;
mod long_metric_threads;
mod manufacturing_mesh;
mod metric_analytic_frames;
mod metric_entry_chamfer_source;
mod metric_helical_frames;
mod metric_sweep_frames;
mod multi_box_chamfer;
mod multistart_thread_step;
mod normal_relief;
mod normal_relief_source;
mod oblique_bore_step;
mod oblique_cylinder_cut;
mod occurrence_origins;
mod overrun_thread_prefix;
mod parallel_cylinder_pairs;
mod partial_thread_receivers;
mod planar_contours;
mod planar_cut_overlap;
mod planar_intersection;
mod pocket_clear_cuts;
mod posed_void_overlap;
mod prismatic_cap_depth;
mod profile_capacity;
mod provenance;
mod raw_concave_booleans;
mod raw_planar_intersection;
mod receiving_entry_chamfer;
mod receiving_import_intervals;
mod receiving_terminal_relief;
mod receiving_tool_placement;
mod revolve;
mod rounded_blind_bore;
mod rounded_box_face_booleans;
mod rounded_cylinder_step;
mod rounded_thread_bore;
mod rounded_thread_bore_facade;
mod rounded_thread_facade;
mod rounded_thread_profile;
mod rounded_thread_step;
mod rounded_threads;
mod rust_annulus;
mod rust_annulus_mirror;
mod rust_annulus_section;
mod rust_aperture_drawing;
mod rust_bevel;
mod rust_bevel_drawing;
mod rust_bore_chamfer_step;
mod rust_bored_prism_drawing;
mod rust_circular_pockets;
mod rust_coaxial_union;
mod rust_compound_step;
mod rust_cross_bore;
mod rust_curved_drawing;
mod rust_cylinder_fillet;
mod rust_cylinder_mirror;
mod rust_cylinder_noop_cut;
mod rust_distance;
mod rust_double_helical;
mod rust_drawing;
mod rust_gear_engagement;
mod rust_gear_section_drawing;
mod rust_helical_step;
mod rust_helical_thread;
mod rust_helical_tube_cut;
mod rust_herringbone;
mod rust_hollow_planar_boolean;
mod rust_internal_gears;
mod rust_internal_thread_partition;
mod rust_linear_extrude;
mod rust_machined_distance;
mod rust_manufacturing_mesh;
mod rust_mixed_pockets;
mod rust_normal_sweep_step;
mod rust_oblique_bore_drawing;
mod rust_orthogonal_bore_step;
mod rust_panel_drawing;
mod rust_pierced_sweep_step;
mod rust_prism;
mod rust_prism_fillet;
mod rust_prism_partial_chain;
mod rust_profiled_screw;
mod rust_provider_routing;
mod rust_revolution;
mod rust_rounded_plate_drawing;
mod rust_rounded_slots;
mod rust_scene_bevel;
mod rust_scene_bore;
mod rust_scene_gear;
mod rust_scene_prism;
mod rust_scene_twisted;
mod rust_scene_worm;
mod rust_section_hatches;
mod rust_sections;
mod rust_separated_scene_drawing;
mod rust_solid_components;
mod rust_sphere_drawing;
mod rust_spline_profile;
mod rust_step_import;
mod rust_thread_step_import;
mod rust_warped_union_step;
mod rust_worm;
mod share;
mod sketch_references;
mod sketch_text;
mod solid_components;
mod sphere_point_distance;
mod spherical_bevel;
mod spline_cap_relief;
mod spline_counter_loops;
mod spline_edits;
mod spline_through_wall;
mod split;
mod step_exchange;
mod step_file_provider;
mod stepped_pocket;
mod straight_rack;
mod taper;
mod tapered_rounded_threads;
mod tapered_thread_source;
mod tapered_thread_step;
mod thread_descriptors;
mod thread_end_relief;
mod thread_entry_chamfer;
mod thread_stock_frames;
mod threads;
mod tilted_draft;
mod to_plane;
mod transferred_cuts;
mod translated_prism_bores;
mod trimmed_support_threads;
mod vector_extrusion;
mod warped_prism_intersection;
mod worker;
mod worm_gears;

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

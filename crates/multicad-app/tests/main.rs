//! The `multicad-app` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod cabinetry_table;
mod cli;
mod command;
mod control_desk;
mod custom_connection_command;
mod exchange_corpus;
mod exchange_robustness;
mod front_panel;
mod hex_shank_step_command;
mod house;
mod incremental_rebuild;
mod logo;
mod makerspace;
mod mcp;
mod mcp_bevel;
mod mcp_internal_ring;
mod mcp_worm;
mod mechanical_catalog_matrix;
mod profile_library;
mod rack_plate_timing;
mod release_hardening;
mod simulation_demo;
mod step_assembly;
mod tool_case;

// Helpers shared by several test modules, loaded once.
#[path = "../examples/cabinetry_table_review.rs"]
#[allow(dead_code)]
mod cabinetry_table_review;
#[path = "../examples/control_desk_review.rs"]
#[allow(dead_code)]
mod control_desk_review;
#[path = "../examples/makerspace_review.rs"]
#[allow(dead_code)]
mod makerspace_review;
#[path = "../../multicad-mcp/tests/support/screw_connection.rs"]
mod screw_connection;
#[path = "../examples/tool_case_review.rs"]
#[allow(dead_code)]
mod tool_case_review;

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

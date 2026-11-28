//! The `multicad-solver` integration tests in one binary. Each file in `tests/`
//! is a module here rather than its own test binary, so CI links one
//! executable instead of one per file. Files whose helpers load further
//! modules or crate sources stay [[test]] targets in Cargo.toml.
mod bound_dimensions;
mod circular_trim;
mod constraints;
mod draw;
mod draw_modes;
mod point_edit;
mod sketch_batch;
mod sketch_corner;
mod sketch_external;
mod sketch_import;
mod sketch_operations;
mod sketch_pattern;
mod sketch_text;
mod snap_projection;
mod spline;
mod spline_operations;
mod transactions;
mod trim;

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

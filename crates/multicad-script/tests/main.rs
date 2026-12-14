mod generator;

#[test]
fn every_test_file_is_built() {
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("main.rs") {
            let name = path.file_stem().unwrap().to_str().unwrap();
            let module = format!("mod {name};");
            assert!(
                include_str!("main.rs").lines().any(|line| line == module),
                "Add {module} to tests/main.rs"
            );
        }
    }
}

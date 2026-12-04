#[allow(dead_code)]
#[path = "../examples/plant_library.rs"]
mod library;
use multicad_core::{plants, project_file};
#[test]
fn included_plant_projects_match_native_generation_and_the_creation_tool_pin() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../library");
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("library.json")).unwrap()).unwrap();
    let active = manifest["entries"].as_array().unwrap();
    let required = manifest["requires"].as_array().unwrap();
    for (kind, name) in library::INCLUDED_PLANTS {
        let project = library::build(kind).unwrap();
        let mut bytes = vec![];
        project_file::write(&project, &mut bytes, Default::default()).unwrap();
        assert_eq!(bytes, std::fs::read(root.join(name)).unwrap());
        let entry = active.iter().find(|entry| entry["file"] == name).unwrap();
        assert_eq!(entry["document"], project.document.id().to_string());
        assert_eq!(
            entry["sha256"],
            project_file::ContentHash::of(&bytes).to_string()
        );
        let definitions = multicad_core::symbols::definitions(&project.document).unwrap();
        assert_eq!(definitions.len(), 1);
        assert_eq!(
            definitions[0].1.pin().unwrap(),
            plants::generic_definition(kind).unwrap().pin().unwrap()
        );
        let template = plants::template_for(&definitions[0].1.template, definitions[0].1.root)
            .unwrap()
            .unwrap();
        assert_eq!(template.kind, kind);
        assert!(plants::required_capability(&project.document));
    }
    for legacy in ["plant-generic-tree.tcd", "plant-generic-shrub.tcd"] {
        assert!(required.iter().any(|entry| entry == legacy));
        assert!(active.iter().all(|entry| entry["file"] != legacy));
    }
}

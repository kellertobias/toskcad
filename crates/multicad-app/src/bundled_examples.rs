//! Production wiring and packaged verification for bundled examples (CAD-186).
use multicad_ui::{
    application::DocumentStorage,
    examples::{self, ExampleLibrary},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

/// Cross-file project references (CAD-185): an example's referenced
/// projects are bundled dependencies copied next to the user's copy, where
/// the reference finds them again.
pub fn resolver() -> examples::DependencyResolver {
    Arc::new(|path: &Path| multicad_model::project_references::referenced_files(path))
}

/// A standalone package owns its example data, including its reference files.
pub fn locate() -> (Option<PathBuf>, Vec<PathBuf>) {
    if crate::portable_resources::embedded() {
        let bundle = crate::portable_resources::root().map(|root| root.join("examples"));
        return (bundle.clone(), bundle.into_iter().collect());
    }
    examples::locate_bundled()
}

/// Bundled examples; copies in the user's documents.
pub fn library() -> ExampleLibrary {
    let (bundle, searched) = locate();
    let copies = examples::default_copies_folder().unwrap_or_else(|| {
        let recovery = crate::files::ProjectStore::default().recovery_directory;
        recovery
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or(recovery)
            .join(examples::COPIES_FOLDER)
    });
    ExampleLibrary {
        bundle,
        searched,
        copies,
        resolver: Some(resolver()),
    }
}

/// Open every bundled example through the production project store and
/// check that each listed dependency is present. Returns a short receipt.
pub fn verify(root: Option<&Path>, searched: &[PathBuf]) -> Result<String, String> {
    let root = root.ok_or_else(|| {
        format!(
            "No bundled examples folder was found (looked in {})",
            searched
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    })?;
    let catalog = examples::load(root)?;
    if catalog.entries.is_empty() {
        return Err(format!("{} lists no example projects", root.display()));
    }
    let mut store = crate::files::ProjectStore::default();
    let mut names = Vec::new();
    for (index, entry) in catalog.entries.iter().enumerate() {
        let card = entry.card.as_ref().map_err(Clone::clone)?;
        if card.info.preview.is_none() || card.info.description.trim().is_empty() {
            return Err(format!(
                "The example {} has no saved description or preview",
                entry.file
            ));
        }
        store
            .open_project(&entry.path)
            .map_err(|e| format!("The example {} does not open: {e}", entry.file))?;
        catalog.dependencies(index, Some(&resolver()))?;
        names.push(card.info.name.clone());
    }
    Ok(format!(
        "Bundled examples: {} opened ({}) from {}",
        names.len(),
        names.join(", "),
        root.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use multicad_core::{commands::Session, symbols::ProjectSourceState};
    use multicad_model::{Compiler, project_references::check_references};
    use multicad_ui::{model_tree::ModelTree, storage::SaveMode};

    #[test]
    fn development_examples_open_through_the_production_store() {
        let (root, searched) = examples::locate(&std::env::current_exe().unwrap());
        let receipt = verify(root.as_deref(), &searched).unwrap();
        assert!(receipt.contains("C-channel front panel"), "{receipt}");
        let error = verify(None, &[PathBuf::from("/nowhere/examples")]).unwrap_err();
        assert!(error.contains("/nowhere/examples"), "{error}");
    }

    fn paths(tree: &mut ModelTree, session: &Session) -> Vec<Vec<String>> {
        let mut path = vec![];
        tree.rows(session)
            .unwrap()
            .iter()
            .filter_map(|row| {
                path.truncate(row.depth);
                path.push(row.name.clone());
                (row.depth > 0).then(|| path[1..].to_vec())
            })
            .collect()
    }

    #[test]
    fn bundled_example_copies_keep_their_named_components_after_save_and_rebuild() {
        let (root, searched) = examples::locate(&std::env::current_exe().unwrap());
        let catalog =
            examples::load(&root.unwrap_or_else(|| panic!("Searched {searched:?}"))).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let mut store = crate::files::ProjectStore::new(directory.path().join("recovery"));
        for (index, entry) in catalog.entries.iter().enumerate() {
            let copies = directory.path().join(index.to_string());
            let copy = examples::instantiate(&catalog, index, &copies, Some(&resolver())).unwrap();
            let mut project = store.open_project(&copy.path).unwrap().file;
            let edited_name = format!("{} copy", project.document.name());
            project.document.rename(&edited_name).unwrap();
            let saved = copies.join("edited.tcd");
            store
                .save_project(&saved, &project, SaveMode::Create)
                .unwrap();
            let reopened = store.open_project(&saved).unwrap().file;
            assert_eq!(reopened.document, project.document);
            let session = Session::new(reopened.document).unwrap();
            for check in check_references(session.document(), Some(&saved), &[]).unwrap() {
                assert_eq!(
                    check.state,
                    ProjectSourceState::Current,
                    "{}",
                    check.summary()
                );
            }
            let evaluated = Compiler {
                omit_display: true,
                ..Compiler::default()
            }
            .compile(session.document(), session.revision())
            .unwrap();
            let consumed = &evaluated.snapshot().consumed_bodies;
            let mut tree = ModelTree::default();
            tree.set_consumed_bodies(consumed);
            let required: &[&[&str]] = match entry.file.as_str() {
                "cabinet.tcd" => &[&["Cabinet", "Carcass"], &["Cabinet", "Drawers", "Drawer 1"]],
                "welded-workbench.tcd" => &[
                    &["Workbench", "Frame", "Top rails"],
                    &["Workbench", "Vise", "Jaws"],
                ],
                "front-panel.tcd" => &[
                    &[
                        "Front panel",
                        "Front panel assembly",
                        "Controls",
                        "Push button 1",
                    ],
                    &["Front panel", "Front panel assembly", "Mounting hardware"],
                    &["Front panel", "Assembled front panel"],
                ],
                "drill-guide.tcd" => &[
                    &["Drill guide", "Body", "Printed drill-guide body"],
                    &["Drill guide", "Sliding fence", "Left clamp"],
                ],
                "pantry-shelves.tcd" => &[&["Pantry shelves"]],
                "kitchen-base.tcd" => &[&["Kitchen base"]],
                "dining-table.tcd" => &[&["Dining table"]],
                "reading-table.tcd" => &[&["Reading table"]],
                "sofa.tcd" => &[&["Sofa"]],
                "window-seat.tcd" => &[&["Window seat"]],
                "bed.tcd" => &[&["Bed"]],
                "wardrobe.tcd" => &[&["Wardrobe"]],
                "vanity.tcd" => &[&["Vanity"]],
                "mirror.tcd" => &[&["Mirror"]],
                "linen-cabinet.tcd" => &[&["Linen cabinet"]],
                "towel-rail.tcd" => &[&["Towel rail"]],
                "house.tcd" => &[
                    &["Linden Street"],
                    &["Basement", "Furnishings", "Workbench"],
                    &["Basement", "Furnishings", "Cabinet"],
                    &["Upper floor", "Furnishings", "Bed"],
                    &["Ground floor"],
                    &["Upper floor"],
                    &["Attic"],
                    &["Hipped roof"],
                ],
                "toolcase.tcd" => {
                    let first = tree
                        .rows(&session)
                        .unwrap()
                        .iter()
                        .filter(|row| row.depth == 1)
                        .take(3)
                        .map(|row| row.name.as_str())
                        .collect::<Vec<_>>();
                    assert_eq!(first, ["Lower drawer", "Upper drawer", "Small drawer rack"]);
                    for name in ["Small drawer rack", "Rack and small drawers"] {
                        let row = tree
                            .rows(&session)
                            .unwrap()
                            .iter()
                            .find(|row| row.name == name && row.expandable)
                            .unwrap()
                            .id;
                        tree.set_expanded(row, true);
                    }
                    &[
                        &["Lower drawer"],
                        &["Upper drawer"],
                        &[
                            "Small drawer rack",
                            "Rack and small drawers",
                            "Small drawer 1",
                        ],
                        &[
                            "Small drawer rack",
                            "Rack and small drawers",
                            "Small-drawer rack · 8 bays",
                        ],
                    ]
                }
                "linked-motion.tcd" => &[&["Three-stage rail"], &["Crank and slider"]],
                "heavy-books.tcd" => &[&["Bookcase"]],
                "screw-shear.tcd" => &[&["Screw shear"]],
                "weld-load.tcd" => &[&["Weld load"]],
                "wall-plug.tcd" => &[&["Wall plug"]],
                other => panic!("Add expected Model tree paths for {other}"),
            };
            if entry.file == "house.tcd" {
                let furnishings: Vec<_> = tree
                    .rows(&session)
                    .unwrap()
                    .iter()
                    .filter(|row| row.name == "Furnishings")
                    .map(|row| row.id)
                    .collect();
                for id in furnishings {
                    tree.set_expanded(id, true);
                }
            }
            let visible = paths(&mut tree, &session);
            for path in required {
                assert!(
                    visible.iter().any(|actual| actual == path),
                    "{} is missing {path:?}. Visible paths: {visible:?}",
                    entry.file
                );
            }
            let expandable_groups: &[(&str, &str)] = match entry.file.as_str() {
                "welded-workbench.tcd" => {
                    &[("Top rails", "Top rail 1"), ("Jaws", "Vise fixed jaw")]
                }
                "drill-guide.tcd" => &[("Left clamp", "Printed thumb knob 1")],
                _ => &[],
            };
            for &(group, child) in expandable_groups {
                let row = tree
                    .rows(&session)
                    .unwrap()
                    .iter()
                    .find(|row| row.name == group)
                    .unwrap();
                assert!(row.expandable && !row.expanded);
                let id = row.id;
                tree.set_expanded(id, true);
                assert!(
                    paths(&mut tree, &session)
                        .iter()
                        .any(|path| path.ends_with(&[group.into(), child.into()]))
                );
            }
            if matches!(
                entry.file.as_str(),
                "welded-workbench.tcd" | "drill-guide.tcd"
            ) {
                assert!(!consumed.is_empty());
                assert!(
                    !visible
                        .iter()
                        .any(|path| path.as_slice() == ["Construction tools"])
                );
                tree.set_show_sources(true);
                let tools = tree
                    .rows(&session)
                    .unwrap()
                    .iter()
                    .find(|row| row.name == "Construction tools")
                    .unwrap()
                    .id;
                tree.set_expanded(tools, true);
                let shown = tree.rows(&session).unwrap();
                assert!(
                    consumed
                        .iter()
                        .all(|id| shown.iter().any(|row| row.id == *id))
                );
            }
        }
    }
}

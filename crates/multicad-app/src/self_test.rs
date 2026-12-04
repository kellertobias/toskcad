//! A headless packaged-runtime smoke check, not a CAD workspace acceptance test.
use multicad_kernel::{Error, Mesh};
use std::path::Path;

pub fn run(directory: &Path) -> Result<(), Error> {
    std::fs::create_dir_all(directory)?;
    rust_smoke(directory)?;
    crate::modeling::smoke(directory).map_err(|e| -> Error { e.into() })?;
    // The packaged executable must find and open its bundled examples.
    let (examples, searched) = crate::bundled_examples::locate();
    let receipt = crate::bundled_examples::verify(examples.as_deref(), &searched)
        .map_err(|e| -> Error { e.into() })?;
    println!("{receipt}");
    if crate::portable_resources::embedded() {
        portable_smoke(
            directory,
            examples.as_deref().ok_or("Missing embedded examples")?,
        )?;
    }
    println!("Native runtime smoke check passed");
    Ok(())
}

fn portable_smoke(directory: &Path, examples_root: &Path) -> Result<(), Error> {
    use multicad_core::{
        commands::{Actor, Channel, Session},
        document::EntityId,
        project_file::ProjectFile,
        symbols::{self, SymbolPlaceRequest},
    };
    use multicad_ui::{
        examples,
        library::LibraryStore,
        storage::{DocumentStorage, SaveMode},
    };

    let library_root = crate::bundled_library::locate().ok_or("Missing embedded Library")?;
    let mut library = crate::library::LibraryFileStore::new(directory.join("library-index"))
        .with_bundled(Some(library_root));
    let entries = library.load()?;
    if entries.iter().any(|entry| entry.problem.is_some()) {
        return Err("An embedded Library entry failed validation".into());
    }
    let washer = entries
        .iter()
        .find(|entry| {
            entry
                .path
                .file_name()
                .is_some_and(|name| name == "washer-normal-m6.tcd")
        })
        .ok_or("Missing embedded M6 washer")?;
    let mut store = crate::files::ProjectStore::new(directory.join("recovery"));
    let source = store
        .open_project(&washer.path)
        .map_err(|error| error.to_string())?;
    let (_, definition) = symbols::definitions(&source.file.document)?
        .into_iter()
        .next()
        .ok_or("The embedded washer has no reusable definition")?;

    let catalog = examples::load(examples_root)?;
    let copies = directory.join("examples");
    let resolver = crate::bundled_examples::resolver();
    let instantiate = |file: &str| -> Result<_, Error> {
        let index = catalog
            .entries
            .iter()
            .position(|example| example.file == file)
            .ok_or_else(|| format!("Missing embedded example {file}"))?;
        Ok(examples::instantiate(
            &catalog,
            index,
            &copies,
            Some(&resolver),
        )?)
    };
    let apartment = instantiate("apartment.tcd")?;
    if !copies
        .join("libraries/cabinet-hardware-library.tcd")
        .is_file()
    {
        return Err("The embedded example did not copy its linked Library".into());
    }
    store
        .open_project(&apartment.path)
        .map_err(|error| error.to_string())?;
    let drill_guide = instantiate("drill-guide.tcd")?;
    let original = std::fs::read(&drill_guide.path)?;
    let loaded = store
        .open_project(&drill_guide.path)
        .map_err(|error| error.to_string())?;
    let mut session = Session::new(loaded.file.document)?;
    let request = SymbolPlaceRequest::from_definition(
        EntityId::new(),
        &definition,
        "Portable smoke washer",
        Default::default(),
        Default::default(),
    )?;
    let placed = symbols::prepare_library_place(
        &session,
        session.revision(),
        Actor::local(Channel::CommandLine),
        &definition,
        &request,
        None,
    )?;
    session.commit(placed.prepared)?;
    let edited = ProjectFile::with_resources(session.document().clone(), loaded.file.resources)?;
    let saved = tempfile::Builder::new()
        .prefix("edited-example-")
        .tempdir_in(directory)?;
    let project = saved.path().join("drill-guide.tcd");
    store
        .save_project(&project, &edited, SaveMode::Create)
        .map_err(|error| error.to_string())?;
    let reopened = store
        .open_project(&project)
        .map_err(|error| error.to_string())?;
    let instance = symbols::read_instance(&reopened.file.document, request.instance)?;
    if instance.definition != request.definition || std::fs::read(&drill_guide.path)? != original {
        return Err("The editable example did not preserve the placed part or its original".into());
    }
    println!(
        "Embedded Library: {} usable entries; placed and reopened an M6 washer in an editable example",
        entries.len()
    );
    Ok(())
}

fn rust_smoke(directory: &Path) -> Result<(), Error> {
    use multicad_core::document::EntityId;
    use multicad_kernel::{
        BooleanOperation, GeometryPolicy, PlaneFrame, Solid, rust_kernel::Rational,
    };

    let policy = GeometryPolicy::default();
    let box_at = |id, size: [i64; 3], origin| {
        Solid::rust_box(
            id,
            size.map(|value| Rational::new(value, 1).expect("small integer dimension")),
            PlaneFrame {
                origin,
                ..Default::default()
            },
            policy,
        )
    };
    let stock = box_at(1, [120, 80, 24], [0.; 3])?;
    let tool = box_at(2, [30, 80, 24], [90., 0., 0.])?;
    let cut = stock
        .boolean(&tool, BooleanOperation::Subtract, policy)?
        .ok_or("Rust Boolean cut returned no material")?;
    let verify = |solid: &Solid| -> Result<(), Error> {
        if solid.solid_count()? != 1 || (solid.volume_mm3()? - 172800.).abs() > 1e-5 {
            return Err("Rust solid volume or identity smoke check failed".into());
        }
        Ok(())
    };
    verify(&cut)?;
    verify_mesh(&cut.mesh(Default::default())?)?;
    let step = directory.join("native-smoke.step");
    cut.write_step(&step)?;
    let imported =
        Solid::import_rust_step(&std::fs::read_to_string(&step)?, EntityId::new(), policy)?;
    verify(&imported)?;
    std::fs::write(
        directory.join("native-smoke.txt"),
        "MultiCAD Rust; valid solid; Boolean cut; tessellation; STEP round-trip: passed\n",
    )?;
    Ok(())
}

fn verify_mesh(mesh: &Mesh) -> Result<(), Error> {
    if mesh.indices.is_empty()
        || !mesh.indices.as_chunks::<3>().1.is_empty()
        || mesh.vertices.iter().any(|v| !v.is_finite())
        || mesh
            .indices
            .iter()
            .any(|i| *i as usize >= mesh.vertices.len() / 3)
    {
        return Err("Native tessellation smoke check failed".into());
    }
    Ok(())
}

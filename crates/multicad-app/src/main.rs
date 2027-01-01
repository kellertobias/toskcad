// SPDX-License-Identifier: GPL-3.0-or-later
// The loader decides whether to allocate a console before main runs.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod app_control;
mod assembly_inspection;
mod bundled_examples;
mod bundled_library;
mod capture;
mod command;
mod desktop_update;
mod drawing_cli;
mod drawings;
mod exchange;
mod external_queries;
mod file_picker;
mod files;
mod inspection;
mod library;
mod mcp;
mod mechanical_imports;
mod modeling;
mod portable_notices;
mod portable_resources;
mod preferences;
mod print;
mod profile;
mod recent_projects;
mod record;
mod reference_repairs;
mod self_test;
mod sheet_pattern;

use multicad_core::BuildInfo;
use multicad_model::GeometryBackend;
use std::{env, ffi::OsString, path::PathBuf, process::ExitCode};

enum Action {
    /// Launch the window, optionally opening a project, 3D model or DXF.
    Run(Option<PathBuf>),
    RunRustModel(Option<PathBuf>),
    Help,
    Version,
    Diagnostics,
    Notices,
    SelfTest(PathBuf),
    Capture(PathBuf, PathBuf),
    Record(PathBuf, PathBuf),
    FinishUpdate(PathBuf),
    Mcp(mcp::Options),
    Command(command::Options),
    Drawing(drawing_cli::Options),
}
fn desktop_document(value: &str) -> bool {
    !value.starts_with('-')
        && multicad_core::project_path::is_desktop_document(std::path::Path::new(value))
}

fn parse_action(arguments: impl Iterator<Item = OsString>) -> Result<Action, String> {
    let arguments: Vec<_> = arguments.collect();
    if matches!(
        arguments.first().and_then(|a| a.to_str()),
        Some("--list-drawings" | "--export-drawing")
    ) {
        return drawing_cli::parse(&arguments).map(Action::Drawing);
    }
    if arguments.first().is_some_and(|a| a == "--command") {
        return command::parse(&arguments[1..]).map(Action::Command);
    }
    if arguments.first().is_some_and(|a| a == "--mcp") {
        return mcp::parse(&arguments[1..]).map(Action::Mcp);
    }
    match arguments.as_slice() {
        [] => Ok(Action::Run(None)),
        [option] => match option.to_str() {
            Some("--help" | "-h") => Ok(Action::Help),
            Some("--version" | "-V") => Ok(Action::Version),
            Some("--diagnostics") => Ok(Action::Diagnostics),
            Some("--notices") => Ok(Action::Notices),
            Some("--rust-model") => Ok(Action::RunRustModel(None)),
            // File associations on Windows and Linux pass the document path.
            Some(path) if desktop_document(path) => Ok(Action::Run(Some(PathBuf::from(path)))),
            _ => Err(format!(
                "unsupported argument {:?}; see --help",
                option.to_string_lossy()
            )),
        },
        [option, manifest, out] if option == "--record" => {
            Ok(Action::Record(manifest.into(), out.into()))
        }
        [option, manifest, out] if option == "--capture" => {
            Ok(Action::Capture(manifest.into(), out.into()))
        }
        [option, path] if option == "--self-test" => Ok(Action::SelfTest(PathBuf::from(path))),
        [option, path] if option == "--finish-update" => {
            Ok(Action::FinishUpdate(PathBuf::from(path)))
        }
        [option, path]
            if option == "--rust-model" && path.to_str().is_some_and(desktop_document) =>
        {
            Ok(Action::RunRustModel(Some(PathBuf::from(path))))
        }
        _ => Err("unsupported arguments; see --help".into()),
    }
}
#[cfg(any(windows, test))]
fn needs_terminal(action: &Result<Action, String>) -> bool {
    !matches!(
        action,
        Ok(Action::Run(_) | Action::RunRustModel(_) | Action::FinishUpdate(_))
    )
}

fn main() -> ExitCode {
    let action = parse_action(env::args_os().skip(1));
    #[cfg(windows)]
    if needs_terminal(&action) {
        multicad_ui::attach_parent_terminal();
    }
    let action = match action {
        Ok(action) => action,
        Err(error) => {
            eprintln!("toskcad: {error}");
            return ExitCode::from(2);
        }
    };
    let build = BuildInfo::current();
    match perform(action, build) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("toskcad: {error}");
            ExitCode::FAILURE
        }
    }
}

fn perform(action: Action, build: BuildInfo) -> Result<(), String> {
    let _runtime = match &action {
        Action::Run(_)
        | Action::RunRustModel(_)
        | Action::SelfTest(_)
        | Action::Capture(_, _)
        | Action::Record(_, _)
        | Action::Mcp(_)
        | Action::Drawing(_)
        | Action::Command(_) => Some(portable_resources::activate().inspect_err(|error| {
            if matches!(action, Action::Run(_) | Action::RunRustModel(_)) {
                record_startup_error(error);
            }
        })?),
        Action::Help
        | Action::Version
        | Action::Diagnostics
        | Action::Notices
        | Action::FinishUpdate(_) => None,
    };
    match action {
        Action::Run(project) => run_application(project, GeometryBackend::default())
            .inspect_err(|error| record_startup_error(error)),
        Action::RunRustModel(project) => run_application(project, GeometryBackend::Rust)
            .inspect_err(|error| record_startup_error(error)),
        Action::Help => {
            println!(
                "{} {}\n\nUsage: toskcad [PROJECT.tcd | DRAWING.dxf | MODEL.step | MODEL.stp | MODEL.3mf | MODEL.obj | BOARD.kicad_pcb | --help | --version | --diagnostics | --notices | --self-test OUTPUT_DIRECTORY]\n       toskcad --record TRUSTED_TIMELINE.json NEW_OUTPUT_DIRECTORY\n       toskcad --capture TRUSTED_RECIPE.json NEW_OUTPUT_DIRECTORY\n       toskcad --rust-model [PROJECT.tcd | DRAWING.dxf | MODEL.step | MODEL.stp | MODEL.3mf | MODEL.obj | BOARD.kicad_pcb]\n       toskcad --mcp [--project FILE.tcd] [--export-dir DIRECTORY] [--read-only] [--rust-model]\n       toskcad --mcp --app [--socket PATH]\n       toskcad --list-drawings --project FILE.tcd\n       toskcad --export-drawing BOOK --project FILE.tcd [--page PAGE] --output FILE.pdf|FILE.dxf|FILE.svg\n       toskcad --command REQUEST.json --project FILE.tcd [--read-only] [--save] [--rust-model]\n\nLaunches the native application host. Pass PROJECT.tcd to open a project or DRAWING.dxf to preview a drawing read-only. Open STEP (.step, .stp), 3MF, OBJ or KiCad PCB in Model to view and measure an independent copy.\nIncludes Project, constrained Sketch and initial New body extrusion. Native .tcd project containers include atomic saves, embedded payloads, explicit JSON import and recovery copies; existing .multicad projects still open and save in place. Advanced modeling and manufacturing exports remain under development.\n\n--rust-model selects the experimental Rust geometry backend for the window or headless commands. STEP import embeds the source in the project and supports flat groups of analytic solids in millimeters, including straight and rounded sweeps, orthogonal stock, blind pockets and circular annuli.\n\n--mcp serves the Model Context Protocol on stdin/stdout for a local client that launches this process. It controls one headless document: the --project file (opened, or created on first save), else an unsaved document. Exports write only into --export-dir. --mcp --app instead bridges to the open window once \"Allow local MCP connections\" is on (macOS and Linux; same-user local socket). The bridge follows the window’s selected geometry backend. No network port is opened.\n\nDrawing commands read an existing project and print a JSON receipt. Select a book by ID or unique name and a page by ID, sheet number or unique title. PDF includes the whole book by default. DXF and SVG require one page. Select a new file in an existing folder.\n\n--command dispatches one JSON {{tool,arguments}} through the same canonical MCP/native validation path. It prints one JSON receipt and exits. Changes remain memory-only unless --save is present; failed commands never save. --read-only refuses mutations.",
                build.product, build.version
            );
            if portable_resources::embedded() {
                println!(
                    "\nDouble-click the Windows executable to start. The welcome screen lists the bundled examples. Use Library to browse included parts. --diagnostics reports build identity and --notices prints the software licenses."
                );
            }
            Ok(())
        }
        Action::Version => {
            println!("{} {}", build.product, build.version);
            Ok(())
        }
        Action::Diagnostics => {
            let kernel = "ToskCAD Rust";
            println!(
                "{} {}\nStage: native-integration\nTarget: {}/{}\nSource commit: {}\nCAD kernel: {}\nSketch solver: sketch-solver 0.1.0\nNative UI: eframe 0.36.2 / wgpu\nCAD workspaces: Project; constrained Sketch; initial New body extrusion\nNative project format: versioned .tcd container (legacy .multicad accepted); atomic saves and explicit recovery copies\nMCP server: local stdio (toskcad --mcp), rmcp 3.8.0\nRuntime: compiled Rust and native libraries; no Python or Node.js dependency",
                build.product,
                build.version,
                build.target_os,
                build.target_arch,
                build.commit.unwrap_or("not stamped"),
                kernel
            );
            if portable_resources::embedded() {
                println!("Bundled resources: embedded");
            }
            Ok(())
        }
        Action::Notices => portable_notices::write(std::io::stdout().lock()),
        Action::Record(manifest, out) => record::run(&manifest, &out).map_err(|e| e.to_string()),
        Action::Capture(manifest, out) => capture::run(&manifest, &out).map_err(|e| e.to_string()),
        Action::SelfTest(path) => self_test::run(&path).map_err(|e| e.to_string()),
        Action::FinishUpdate(path) => {
            desktop_update::finish_update(&path).inspect_err(|error| record_startup_error(error))
        }
        Action::Mcp(options) => mcp::run(options),
        Action::Command(options) => command::run(options),
        Action::Drawing(options) => drawing_cli::run(options),
    }
}
/// Finder launches have no attached terminal. Retain a private temporary
/// diagnostic so startup failures remain inspectable instead of disappearing.
fn record_startup_error(error: &str) {
    use std::io::Write;
    if let Ok(mut log) = tempfile::Builder::new()
        .prefix("toskcad-startup-")
        .suffix(".log")
        .tempfile()
        && writeln!(log, "{error}").is_ok()
    {
        let _ = log.keep();
    }
}
fn run_application(project: Option<PathBuf>, model_backend: GeometryBackend) -> Result<(), String> {
    profile::migrate(files::ProjectStore::user_directory())?;
    // Opt-in input-to-frame diagnostics (CAD-347); off unless the variable is set.
    if let Some(path) = multicad_core::response_trace::install_from_env()? {
        eprintln!("toskcad: writing response trace to {}", path.display());
    }
    let mut app =
        multicad_ui::application::Application::welcome(Box::new(files::ProjectStore::default()))?;
    app.set_system_language(multicad_ui::localization::Language::system());
    app.request_open_documents(project);
    app.set_recent_store(Box::new(recent_projects::RecentFileStore::default()));
    app.set_library_store(Box::new(library::LibraryFileStore::default()));
    app.set_example_library(bundled_examples::library());
    app.set_preference_store(Box::new(preferences::PreferenceFileStore::default()));
    if let Some(home) = files::ProjectStore::default().recovery_directory.parent() {
        app.set_script_root(home.join("Script Workspaces"));
    }
    let pair_proofs = install_backends(&mut app, model_backend)?;
    let update = desktop_update::startup(BuildInfo::current());
    let restart = update.map(|(controller, restart)| {
        app.set_startup_update(Box::new(controller));
        restart
    });
    multicad_ui::launch_with(Box::new(move |context| {
        app.set_file_picker(Box::new(file_picker::NativePicker::new(context)));
        app.set_external_control(Box::new(multicad_model::with_pair_cycle_proofs(
            pair_proofs.clone(),
            || app_control::WindowControl::desktop(context.egui_ctx.clone(), model_backend),
        )));
        Ok(Box::new(app))
    }))?;
    if let Some(restart) = restart {
        restart.handoff()?;
    }
    Ok(())
}

/// Native geometry, drawing, export and inspection providers for a window.
/// Returns the pair-cycle proof store the window's MCP bridge shares.
fn install_backends(
    app: &mut multicad_ui::application::Application,
    model_backend: GeometryBackend,
) -> Result<multicad_model::PairCycleProofStore, String> {
    app.set_sketch_queries(std::sync::Arc::new(move || {
        let queries = match model_backend {
            GeometryBackend::OpenCascade => multicad_kernel::NativeRegionQueries::default(),
            GeometryBackend::Rust => {
                multicad_kernel::NativeRegionQueries::analytic(Default::default())
                    .map_err(|error| error.to_string())?
            }
        };
        Ok(Box::new(queries))
    }));
    // One detached store survives project/editor/connection changes in this app.
    let pair_proofs = multicad_model::PairCycleProofStore::default();
    let models = multicad_model::with_pair_cycle_proofs(pair_proofs.clone(), || {
        modeling::Backend::factory(model_backend)
    })?;
    app.set_scene_backends(std::sync::Arc::clone(&models));
    // Preview and canonical lanes share a model worker while their request
    // stamps, cancellation and authoritative publications stay separate.
    app.set_model_backends(models);
    app.set_external_query_backends(std::sync::Arc::new(move || {
        Ok(Box::new(match model_backend {
            GeometryBackend::OpenCascade => external_queries::Backend::new(),
            GeometryBackend::Rust => {
                external_queries::Backend::with_geometry_backend(model_backend)
            }
        }))
    }))?;
    app.set_repair_set_checker(std::sync::Arc::new(
        move |snapshot, set, resources, cancel| {
            reference_repairs::check_with_geometry_backend(
                model_backend,
                snapshot,
                set,
                resources,
                cancel,
            )
        },
    ));
    let proofs = pair_proofs.clone();
    app.set_measurement_backends(std::sync::Arc::new(move || {
        multicad_model::with_pair_cycle_proofs(proofs.clone(), || {
            Box::new(inspection::Backend::with_geometry_backend(model_backend))
        })
    }));
    let proofs = pair_proofs.clone();
    app.set_assembly_query_backends(std::sync::Arc::new(move || {
        multicad_model::with_pair_cycle_proofs(proofs.clone(), || {
            Box::new(assembly_inspection::Backend::with_geometry_backend(
                model_backend,
            ))
        })
    }));
    let proofs = pair_proofs.clone();
    app.set_drawing_backends(std::sync::Arc::new(move || {
        multicad_model::with_pair_cycle_proofs(proofs.clone(), || {
            Box::new(match model_backend {
                GeometryBackend::OpenCascade => drawings::Backend::new(),
                GeometryBackend::Rust => drawings::Backend::with_geometry_backend(model_backend),
            })
        })
    }));
    app.set_mechanical_import_backend(std::sync::Arc::new(
        mechanical_imports::Backend::with_geometry_backend(model_backend),
    ));
    let proofs = pair_proofs.clone();
    app.set_export_backends(std::sync::Arc::new(move || {
        multicad_model::with_pair_cycle_proofs(proofs.clone(), || {
            Box::new(match model_backend {
                GeometryBackend::OpenCascade => exchange::Backend::new(),
                GeometryBackend::Rust => exchange::Backend::with_geometry_backend(model_backend),
            })
        })
    }))?;
    let proofs = pair_proofs.clone();
    app.set_print_backends(std::sync::Arc::new(move || {
        multicad_model::with_pair_cycle_proofs(proofs.clone(), || {
            Box::new(match model_backend {
                GeometryBackend::OpenCascade => print::Backend::new(),
                GeometryBackend::Rust => print::Backend::with_geometry_backend(model_backend),
            })
        })
    }))?;
    let proofs = pair_proofs.clone();
    app.set_sheet_pattern_backends(std::sync::Arc::new(move || {
        Box::new(sheet_pattern::Backend::new(proofs.clone(), model_backend))
    }));
    Ok(pair_proofs)
}

#[cfg(test)]
#[path = "response_harness.rs"]
mod response_harness;

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn parse(values: &[&str]) -> Result<Action, String> {
        parse_action(values.iter().map(OsString::from))
    }
    #[test]
    fn only_desktop_launches_and_the_update_helper_skip_terminal_setup() {
        for args in [
            &[][..],
            &["C:\\User Files\\House.tcd"],
            &["--rust-model", "A.tcd"],
            &["--finish-update", "update.json"],
        ] {
            assert!(!needs_terminal(&parse(args)), "{args:?}");
        }
        for args in [
            &["--version"][..],
            &["--diagnostics"],
            &["--help"],
            &["--mcp"],
            &["--self-test", "out"],
            &["--unknown"],
        ] {
            assert!(needs_terminal(&parse(args)), "{args:?}");
        }
    }

    #[test]
    fn a_single_project_path_launches_the_window_with_that_document() {
        for name in ["Cabinet.tcd", "/p/UPPER.TCD", "legacy.multicad"] {
            assert!(
                matches!(parse(&[name]), Ok(Action::Run(Some(path))) if path == Path::new(name)),
                "{name}"
            );
        }
        assert!(matches!(parse(&[]), Ok(Action::Run(None))));
        for rejected in ["project.mcad", "board.step.bak", "-x.tcd", "a.tcd.json"] {
            assert!(parse(&[rejected]).is_err(), "{rejected}");
        }
        assert!(parse(&["a.tcd", "b.tcd"]).is_err());
    }

    #[test]
    fn desktop_launchers_accept_one_drawing_or_model() {
        for name in [
            "dimensions.dxf",
            "/p/PART.DXF",
            "Folder/My plate.DxF",
            "Part.STP",
            "My part.StEp",
            "Printing/Model.3mF",
            "chair.OBJ",
            "My Board.KICAD_PCB",
        ] {
            let action = parse(&[name]);
            assert!(!needs_terminal(&action));
            assert!(matches!(action, Ok(Action::Run(Some(path))) if path == Path::new(name)));
            let action = parse(&["--rust-model", name]);
            assert!(!needs_terminal(&action));
            assert!(
                matches!(action, Ok(Action::RunRustModel(Some(path))) if path == Path::new(name))
            );
        }
        assert!(parse(&["-option.dxf"]).is_err());
        assert!(parse(&["--rust-model", "-option.dxf"]).is_err());
        assert!(parse(&["one.dxf", "two.dxf"]).is_err());
        assert!(parse(&["--mcp", "--project", "drawing.dxf"]).is_err());
    }

    #[test]
    fn offscreen_modes_require_manifest_and_new_destination() {
        for flag in ["--capture", "--record"] {
            assert!(parse(&[flag]).is_err());
            assert!(parse(&[flag, "take.json"]).is_err());
            assert!(parse(&[flag, "take.json", "output", "--extra"]).is_err());
            let action = parse(&[flag, "take.json", "output"]).unwrap();
            let (source, target) = match (flag, action) {
                ("--capture", Action::Capture(source, target))
                | ("--record", Action::Record(source, target)) => (source, target),
                _ => panic!("Expected an offscreen action"),
            };
            assert_eq!(source, Path::new("take.json"));
            assert_eq!(target, Path::new("output"));
        }
    }

    #[test]
    fn offscreen_modes_preserve_existing_output_and_reject_bad_steps_before_recording() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("take.json");
        let recipe = r#"{"mode":"Project","steps":["click:Model"]}"#;
        std::fs::write(&file, recipe).unwrap();
        for error in [
            capture::run(&file, root.path()).unwrap_err(),
            record::run(&file, root.path()).unwrap_err(),
        ] {
            assert_eq!(
                error.downcast_ref::<std::io::Error>().unwrap().kind(),
                std::io::ErrorKind::AlreadyExists
            );
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), recipe);
        let destination = root.path().join("fresh");
        std::fs::write(&file, recipe.replace("click:Model", "invoke:box")).unwrap();
        assert!(record::run(&file, &destination).is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn rust_model_launch_accepts_an_optional_native_project() {
        assert!(matches!(
            parse(&["--rust-model"]),
            Ok(Action::RunRustModel(None))
        ));
        assert!(
            matches!(parse(&["--rust-model", "Panel.tcd"]), Ok(Action::RunRustModel(Some(path))) if path == Path::new("Panel.tcd"))
        );
        assert!(parse(&["--mcp", "--project", "part.step"]).is_err());
        assert!(parse(&["--rust-model", "-x.tcd"]).is_err());
    }
}

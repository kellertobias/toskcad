//! Read-only shortcuts for the same drawing queries and exports used by MCP.
use crate::mcp;
use multicad_core::commands::{Actor, Channel};
use multicad_mcp::{
    ToolError,
    tools::{Call, dispatch},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

pub(crate) struct Options {
    project: PathBuf,
    directory: Option<PathBuf>,
    tool: &'static str,
    arguments: Value,
}

fn value<'a>(next: Option<&'a OsString>, flag: &str) -> Result<&'a OsString, String> {
    next.filter(|s| !s.is_empty() && !s.as_encoded_bytes().starts_with(b"--"))
        .ok_or_else(|| format!("{flag} needs a value"))
}

pub(crate) fn parse(arguments: &[OsString]) -> Result<Options, String> {
    let mut args = arguments.iter();
    let book = match args.next().and_then(|a| a.to_str()) {
        Some("--list-drawings") => None,
        Some("--export-drawing") => Some(
            value(args.next(), "--export-drawing BOOK")?
                .to_str()
                .ok_or("BOOK must be valid UTF-8")?,
        ),
        _ => return Err("Expected --list-drawings or --export-drawing BOOK".into()),
    };
    let mut project = None;
    let mut page = None;
    let mut output = None;
    while let Some(flag) = args.next() {
        match flag.to_str() {
            Some("--project") if project.is_none() => {
                project = Some(PathBuf::from(value(args.next(), "--project")?));
            }
            Some("--page") if book.is_some() && page.is_none() => {
                page = Some(
                    value(args.next(), "--page")?
                        .to_str()
                        .ok_or("PAGE must be valid UTF-8")?,
                );
            }
            Some("--output") if book.is_some() && output.is_none() => {
                output = Some(
                    value(args.next(), "--output")?
                        .to_str()
                        .ok_or("--output must be valid UTF-8")?,
                );
            }
            _ => {
                return Err(format!(
                    "Unsupported or duplicate drawing argument {flag:?}. See --help"
                ));
            }
        }
    }
    let project = project.ok_or("Drawing commands require --project FILE.tcd")?;
    if !multicad_core::project_path::is_project_path(&project) {
        return Err("--project must name a .tcd (or legacy .multicad) file".into());
    }
    let (tool, arguments, directory) = if let Some(book) = book {
        let output =
            output.ok_or("--export-drawing requires --output FILE.pdf, FILE.dxf or FILE.svg")?;
        let path = Path::new(output);
        let file_name = path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|&name| output.ends_with(name))
            .ok_or("--output must name a file")?;
        let directory = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        (
            "export_drawing",
            json!({"book":book,"page":page,"file_name":file_name}),
            Some(directory.to_owned()),
        )
    } else {
        ("list_drawings", json!({}), None)
    };
    Ok(Options {
        project,
        directory,
        tool,
        arguments,
    })
}

fn execute(options: Options) -> Result<Value, ToolError> {
    // Unlike the stdio server these commands never start an empty document.
    if !options.project.is_file() {
        return Err(ToolError::new(
            "not_found",
            format!(
                "--project must be an existing file: {}",
                options.project.display()
            ),
        ));
    }
    let host = mcp::headless(
        mcp::Options {
            project: Some(options.project),
            export_directory: options.directory,
            read_only: true,
            ..Default::default()
        },
        false,
    )
    .map_err(|error| ToolError::new("open_failed", error))?;
    let call = Call {
        actor: Actor::local(Channel::CommandLine),
        cancel: Default::default(),
    };
    dispatch(&host, &call, options.tool, options.arguments)
}

pub(crate) fn run(options: Options) -> Result<(), String> {
    let tool = options.tool;
    match execute(options) {
        Ok(result) => {
            println!(
                "{}",
                json!({"ok":true,"tool":tool,"result":result,"persistence":"read_only"})
            );
            Ok(())
        }
        Err(error) => {
            println!("{}", json!({"ok":false,"tool":tool,"error":error}));
            Err(error.to_string())
        }
    }
}

#[test]
fn drawing_arguments_require_one_project_and_an_explicit_export_destination() {
    for args in [
        &["--list-drawings"][..],
        &["--list-drawings", "--project", "desk.step"],
        &[
            "--list-drawings",
            "--project",
            "a.tcd",
            "--project",
            "b.tcd",
        ],
        &["--list-drawings", "--project", "a.tcd", "--save"],
        &["--list-drawings", "--project", "a.tcd", "--page", "A"],
        &[
            "--export-drawing",
            "--project",
            "a.tcd",
            "--output",
            "a.pdf",
        ],
        &["--export-drawing", "Desk", "--project", "a.tcd"],
        &[
            "--export-drawing",
            "Desk",
            "--project",
            "a.tcd",
            "--output",
            "dir/",
        ],
    ] {
        let arguments = args.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(parse(&arguments).is_err(), "{args:?}");
    }
}

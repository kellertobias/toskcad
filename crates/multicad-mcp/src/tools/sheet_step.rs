//! Saved folded-sheet jobs use the same set, preflight and writer as Export.
use super::{
    Host, NoArgs, Request, ToolError, ToolResult, commit, id, output, revision_guard, with,
};
use multicad_core::{
    document::{Document, EntityId},
    exchange::{self, OutputSubject, ScopeRoot, SetDefinition},
    model,
};
use multicad_model::export::Exporter;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSheetStep {
    expected_revision: u64,
    /// Omit to create. Supply a sheet_step_exports set ID to edit.
    set: Option<String>,
    /// Complete selection of distinct sheet part IDs, not feature IDs.
    parts: Vec<String>,
    /// Name shown in Export. Omit to keep the current name.
    name: Option<String>,
    /// Base filename template, e.g. shop-{part}. Omit to keep current naming.
    filename_template: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportSheetStep {
    expected_revision: u64,
    /// Saved sheet metal STEP export set ID.
    set: String,
    /// Only evaluate and return the file plan and warnings. Defaults to false.
    #[serde(default)]
    preview_only: bool,
}

fn read(document: &Document, set: EntityId) -> Result<SetDefinition, ToolError> {
    let definition =
        exchange::read(document, set).map_err(|e| ToolError::invalid(e.message).involving(set))?;
    if !definition.is_sheet_step() {
        return Err(ToolError::invalid("Choose a sheet metal STEP export set").involving(set));
    }
    Ok(definition)
}

fn configuration(set: EntityId, name: &str, definition: &SetDefinition) -> ToolResult {
    let ScopeRoot::Explicit { entities } = &definition.scope.root else {
        return Err(
            ToolError::invalid("Expected an explicit selection of sheet parts").involving(set),
        );
    };
    Ok(
        json!({"set":set,"name":name,"parts":entities,"filename_template":definition.naming.template}),
    )
}

pub(super) fn list(host: &dyn Host, _: &Request, _: NoArgs) -> ToolResult {
    with(host, |target| {
        let session = target.session();
        let doc = session.document();
        let mut sets = Vec::new();
        for set in exchange::sets(doc) {
            let definition = exchange::read(doc, set)
                .map_err(|e| ToolError::invalid(e.message).involving(set))?;
            if definition.is_sheet_step() {
                sets.push(configuration(
                    set,
                    &doc.get(set).unwrap().name,
                    &definition,
                )?);
            }
        }
        Ok(json!({"revision":session.revision(),"sets":sets}))
    })?
}

pub(super) fn configure(host: &dyn Host, call: &Request, args: SetSheetStep) -> ToolResult {
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let session = target.session();
        let doc = session.document();
        let entities = args
            .parts
            .iter()
            .map(|value| {
                let part = id(value)?;
                if model::sheet_feature(doc, part).is_none()
                    || model::sheet_profile_head(doc, part).is_none()
                {
                    return Err(
                        ToolError::invalid("Select a current sheet part from sheet_metal")
                            .involving(part),
                    );
                }
                Ok(part)
            })
            .collect::<Result<Vec<_>, ToolError>>()?;
        let (set, mut definition) = if let Some(value) = args.set {
            let set = id(&value)?;
            let mut definition = read(doc, set)?;
            definition.scope.root = ScopeRoot::Explicit { entities };
            (set, definition)
        } else {
            (EntityId::new(), SetDefinition::sheet_step(entities))
        };
        if let Some(template) = args.filename_template {
            definition.naming.template = template;
        }
        let name = args
            .name
            .as_deref()
            .or_else(|| doc.get(set).map(|e| e.name.as_str()))
            .unwrap_or("Sheet metal STEP");
        let prepared = exchange::prepare_set(
            session,
            args.expected_revision,
            call.actor.clone(),
            set,
            name,
            &definition,
        )?;
        let mut result = configuration(set, name, &definition)?;
        result["revision"] = json!(commit(target, &call, prepared)?);
        Ok(result)
    })?
}

pub(super) fn export(host: &dyn Host, call: &Request, args: ExportSheetStep) -> ToolResult {
    let set = id(&args.set)?;
    let revision = args.expected_revision;
    let document = with(host, move |target| {
        revision_guard(target, revision)?;
        Ok::<_, ToolError>(target.session().document().clone())
    })??;
    read(&document, set)?;
    let staging = if args.preview_only {
        None
    } else {
        let root = output::destination(host)?;
        output::ensure_directory(host, &root)?;
        Some(
            tempfile::Builder::new()
                .prefix(".toskcad-sheet-")
                .tempdir_in(root)
                .map_err(output::io_error)?,
        )
    };
    let result = Exporter::default().evaluate_set(
        (&document, revision),
        set,
        call.backend,
        staging.as_ref().map(|dir| dir.path()),
        &call.actor,
        Some(&|| call.cancelled()),
    );
    call.check()?;
    let (preview, receipt) =
        result.map_err(|e| ToolError::new("export_failed", e.message).involving(set))?;
    let directory = if let Some(receipt) = receipt {
        // Publish the verified bundle as one operation on the document owner.
        // Dropping the outer temporary directory cleans up failed or stale runs.
        let destination = output::destination(host)?.join(format!("sheet-{}", EntityId::new()));
        let call = call.call.clone();
        let source = document.id();
        Some(with(host, move |target| {
            call.check()?;
            revision_guard(target, revision)?;
            if target.session().document().id() != source {
                return Err(ToolError::new(
                    "stale_revision",
                    "The active document changed",
                ));
            }
            std::fs::rename(receipt.directory, &destination).map_err(output::io_error)?;
            Ok(destination)
        })??)
    } else if !args.preview_only {
        return Err(ToolError::new(
            "export_failed",
            "Sheet export blocked. Run with preview_only=true to inspect the findings.",
        )
        .involving(set));
    } else {
        None
    };
    let files = preview
        .artifacts
        .iter()
        .filter_map(|file| {
            let OutputSubject::Part(subject) = &file.output.subject else {
                return None;
            };
            let filename = &file.output.filename;
            Some(
                json!({"part":subject.part,"filename":filename,"sheet_step":file.sheet_step,
            "path":directory.as_ref().map(|dir|dir.join(filename))}),
            )
        })
        .collect::<Vec<_>>();
    Ok(
        json!({"revision":revision,"set":set,"can_run":preview.can_run(),"files":files,
        "directory":directory,"recipes":preview.recipes,"excluded":preview.excluded}),
    )
}

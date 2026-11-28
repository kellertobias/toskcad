//! Frame fabrication outputs over MCP (CAD-443): cope wrap templates with
//! their 1:1 PDF, bar nesting with saw kerf, the generated cutting sheet
//! drawing page and per-member STEP files for tube-laser CAM. Each reads
//! the same native model API the window uses.
use super::{Request, ToolResult, commit, compile, id, revision_guard, snapshot};
use crate::{
    error::ToolError,
    host::{Host, with},
};
use multicad_core::{
    document::EntityData,
    materials::{self, LibraryDefinition, StockKind},
};
use multicad_model::frame_outputs::{self, CUTTING_SHEET_TITLE};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopeTemplatePdfArgs {
    /// Bare file name ending in .pdf, written into the export folder.
    pub file_name: String,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CuttingSheetArgs {
    pub expected_revision: u64,
    /// Drawing document that receives the page.
    pub drawing: String,
    /// The cutting sheet page to regenerate in place. Omit to regenerate
    /// the drawing's existing cutting sheet, or to add one when it has none.
    #[serde(default)]
    pub page: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemberStepArgs {
    /// Optional subfolder of the export folder (a bare name, created if
    /// missing); omit to write into the export folder itself.
    #[serde(default)]
    pub folder: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StockKerfArgs {
    pub expected_revision: u64,
    /// Profile stock entity.
    pub stock: String,
    /// Saw kerf per cut in millimeters, 0 to under the bar length. Omit to
    /// use the 3 mm default.
    #[serde(default)]
    pub saw_kerf_mm: Option<f64>,
}

fn bare(name: &str, extensions: &[&str]) -> bool {
    !name.is_empty()
        && name.len() <= 200
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':', '\0'])
        && (extensions.is_empty()
            || extensions
                .iter()
                .any(|e| name.to_ascii_lowercase().ends_with(e)))
}
fn export_folder(host: &dyn Host) -> Result<PathBuf, ToolError> {
    host.scope().export_directory.ok_or_else(|| {
        ToolError::new(
            "out_of_scope",
            "No export folder is in scope; start the server with --export-dir",
        )
    })
}

fn template_json(t: &frame_outputs::CopeTemplate, mark: &str) -> Value {
    json!({
        "mark": mark, "part": t.part, "name": t.name, "stock": t.stock,
        "designation": t.designation,
        "end": match t.end { multicad_core::model::MemberEnd::Start => "start", multicad_core::model::MemberEnd::End => "end" },
        "connection": t.connection, "partner": t.partner,
        "branch_angle_deg": t.branch_angle_deg,
        "outside_diameter_mm": t.outside_diameter_mm,
        "circumference_mm": t.circumference_mm,
        "max_depth_mm": t.max_depth_mm,
        "tip_angle_deg": t.tip_angle_deg, "deepest_angle_deg": t.deepest_angle_deg,
        "into_tube": t.into_tube, "zero_direction": t.zero_direction,
        "quarter_direction": t.quarter_direction,
        "depth_table": t.depth_table().iter().map(|(angle, arc, depth)| json!({
            "angle_deg": angle, "arc_mm": arc, "depth_mm": depth,
        })).collect::<Vec<_>>(),
        "samples": t.samples.len(),
    })
}

pub(super) fn cope_templates(host: &dyn Host, call: &Request, _: super::NoArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let templates = model.marked_cope_templates(&document)?;
    Ok(json!({
        "revision": revision,
        "scope": "Coped ends of round members. Each cut line is measured on the member's exact cut solid every 0.5° around the branch axis (plane sections through the axis; points solved on the exact saddle edge). Depth is along the tube from the tip, the point reaching farthest toward the joint; angles run from the section +x (width) direction toward +y; arc is the distance around the outside circumference. Square-section copes have no wrap template.",
        "templates": templates.iter().map(|(t, mark)| template_json(t, mark)).collect::<Vec<_>>(),
    }))
}

pub(super) fn export_cope_templates(
    host: &dyn Host,
    call: &Request,
    args: CopeTemplatePdfArgs,
) -> ToolResult {
    let directory = export_folder(host)?;
    if !bare(&args.file_name, &[".pdf"]) {
        return Err(ToolError::new(
            "out_of_scope",
            "file_name must be a bare name ending in .pdf",
        ));
    }
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let templates = model.marked_cope_templates(&document)?;
    if templates.is_empty() {
        return Err(ToolError::invalid("There are no coped round members"));
    }
    let refs: Vec<_> = templates.iter().map(|(t, m)| (t, m.clone())).collect();
    let pdf = frame_outputs::templates_pdf(&refs, &format!("{} cope templates", document.name()));
    let path = directory.join(&args.file_name);
    std::fs::write(&path, &pdf).map_err(|e| ToolError::new("export_failed", e.to_string()))?;
    Ok(json!({
        "revision": revision,
        "path": path,
        "bytes": pdf.len(),
        "pages": templates.iter().map(|(t, m)| frame_outputs::template_pages(t, m).len()).sum::<usize>(),
        "print": "Print at 100 % (actual size); check the 100 mm bar on every page.",
        "templates": templates.iter().map(|(t, mark)| json!({
            "mark": mark, "name": t.name, "circumference_mm": t.circumference_mm,
            "max_depth_mm": t.max_depth_mm,
        })).collect::<Vec<_>>(),
    }))
}

pub(super) fn bar_nesting(host: &dyn Host, call: &Request, _: super::NoArgs) -> ToolResult {
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let plans = model.bar_nesting(&document)?;
    Ok(json!({
        "revision": revision,
        "scope": "Per profile stock: the measured overall member lengths placed first-fit decreasing into stock bars. Each cut takes the stock's saw kerf (3 mm when the stock sets none); the last piece needs none when it ends exactly at the bar end. The plan is not proven minimal: lower_bound_bars is ceil(Σ(length + kerf) / (bar + kerf)).",
        "stocks": plans.iter().map(|n| json!({
            "stock": n.stock, "stock_name": n.stock_name, "designation": n.designation,
            "bar_length_mm": n.bar_length_mm, "kerf_mm": n.kerf_mm, "default_kerf": n.default_kerf,
            "bars_used": n.bars.len(), "lower_bound_bars": n.lower_bound_bars,
            "pieces_mm": n.pieces_mm, "offcut_total_mm": n.offcut_total_mm,
            "summary": n.summary(),
            "bars": n.bars.iter().map(|b| json!({
                "pieces": b.pieces.iter().map(|p| json!({
                    "part": p.part, "name": p.name, "mark": p.mark, "length_mm": p.length_mm,
                })).collect::<Vec<_>>(),
                "summary": b.summary(),
                "kerf_total_mm": b.kerf_total_mm, "offcut_mm": b.offcut_mm,
            })).collect::<Vec<_>>(),
            "too_long": n.too_long.iter().map(|p| json!({
                "part": p.part, "name": p.name, "mark": p.mark, "length_mm": p.length_mm,
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
    }))
}

pub(super) fn place_cutting_sheet(
    host: &dyn Host,
    call: &Request,
    args: CuttingSheetArgs,
) -> ToolResult {
    use multicad_core::drawings::{self, PageAction};
    let (document, revision, _) = snapshot(host)?;
    if args.expected_revision != revision {
        return Err(ToolError::new(
            "stale_revision",
            format!(
                "Request is based on revision {}, but the document is at {revision}",
                args.expected_revision
            ),
        )
        .at_revision(revision));
    }
    let book_id = id(&args.drawing)?;
    let book = drawings::read(&document, book_id).map_err(ToolError::from)?;
    let existing = match &args.page {
        Some(page) => {
            let page = id(page)?;
            Some(
                book.pages
                    .iter()
                    .find(|p| p.id == page)
                    .ok_or_else(|| ToolError::invalid("The page is not in this drawing"))?,
            )
        }
        None => book
            .pages
            .iter()
            .find(|p| p.info.title == CUTTING_SHEET_TITLE),
    };
    let number = (book.pages.len() + 1).to_string();
    let model = compile(&document, revision, call)?;
    let page = model.cutting_sheet(&document, revision, existing, &number)?;
    let (page_id, regenerated) = (page.id, existing.is_some());
    let rows = model.member_cut_list(&document)?;
    let groups = multicad_model::group_cuts(&rows).len();
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, revision)?;
        let action = if regenerated {
            PageAction::Replace(page)
        } else {
            PageAction::Add(page)
        };
        let prepared = drawings::prepare(
            target.session(),
            revision,
            call.actor.clone(),
            book_id,
            action,
        )
        .map_err(ToolError::from)?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({
            "revision": revision, "page": page_id, "regenerated": regenerated,
            "cut_groups": groups,
            "note": "The page holds the member cut list as a linked schedule table: after a geometry edit it reports stale until the sheet is placed again, which regenerates this page in place.",
        }))
    })?
}

pub(super) fn export_member_steps(
    host: &dyn Host,
    call: &Request,
    args: MemberStepArgs,
) -> ToolResult {
    let mut directory = export_folder(host)?;
    if let Some(folder) = &args.folder {
        if !bare(folder, &[]) {
            return Err(ToolError::new("out_of_scope", "folder must be a bare name"));
        }
        directory = directory.join(folder);
        std::fs::create_dir_all(&directory)
            .map_err(|e| ToolError::new("export_failed", e.to_string()))?;
    }
    let (document, revision, _) = snapshot(host)?;
    let model = compile(&document, revision, call)?;
    let files = model.write_member_steps(&document, &directory)?;
    Ok(json!({
        "revision": revision,
        "frame": "Each file holds one straight member: its axis along +X from X = 0 to its overall length, the section width direction along +Y and the height along +Z. One file per cut group, from its first member, named by the cut-group mark; read back and checked before it is kept.",
        "files": files.iter().map(|f| json!({
            "mark": f.mark, "part": f.part, "name": f.name, "designation": f.designation,
            "quantity": f.quantity, "length_mm": f.length_mm, "path": f.path,
            "readback_volume_mm3": f.readback_volume_mm3,
        })).collect::<Vec<_>>(),
    }))
}

pub(super) fn set_stock_kerf(host: &dyn Host, call: &Request, args: StockKerfArgs) -> ToolResult {
    let call = call.clone();
    with(host, move |target| {
        revision_guard(target, args.expected_revision)?;
        let session = target.session();
        let stock_id = id(&args.stock)?;
        let entity = session
            .document()
            .get(stock_id)
            .ok_or_else(|| ToolError::invalid(format!("{} is not in the document", args.stock)))?;
        let Some(LibraryDefinition::Stock(mut stock)) = materials::read(entity)? else {
            return Err(ToolError::invalid(format!("{} is not stock", args.stock)));
        };
        let StockKind::Profile { saw_kerf_mm, .. } = &mut stock.specification else {
            return Err(ToolError::invalid("Saw kerf applies to profile stock only"));
        };
        *saw_kerf_mm = args.saw_kerf_mm;
        let edited = LibraryDefinition::Stock(stock);
        edited
            .validate()
            .map_err(|e| ToolError::invalid(e.to_string()))?;
        let mut replacement = entity.clone();
        let EntityData::Extension { definition, .. } = &mut replacement.data else {
            unreachable!("stock is an extension")
        };
        definition.data =
            serde_json::to_value(&edited).map_err(|e| ToolError::invalid(e.to_string()))?;
        let prepared = materials::prepare_library(
            session,
            args.expected_revision,
            call.actor.clone(),
            &[replacement],
        )?;
        let revision = commit(target, &call, prepared)?;
        Ok(json!({
            "revision": revision, "stock": stock_id,
            "saw_kerf_mm": args.saw_kerf_mm.unwrap_or(frame_outputs::DEFAULT_KERF_MM),
            "default": args.saw_kerf_mm.is_none(),
        }))
    })?
}

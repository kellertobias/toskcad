//! Native paper exports use the same checked sheet plan as the desktop.
use super::{
    Request, ToolResult,
    drawings::{book_id, selector},
    output,
};
use crate::{error::ToolError, host::Host};
use multicad_core::{
    drawings::{self, dxf, pdf, svg},
    exchange::{LengthUnit, PageRef},
};
use multicad_model::{Compiler, DrawingProviders, export};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DrawingExportArgs {
    /// Drawing book ID or unique exact name from list_drawings.
    pub book: String,
    /// Page ID, exact sheet number or unique sheet title. Omit for all pages in a PDF or for a single-page book.
    pub page: Option<String>,
    /// Bare name with .pdf, .svg or .dxf extension. DXF uses paper millimetres.
    pub file_name: String,
    /// If supplied, reject a drawing from any other document revision.
    pub expected_revision: Option<u64>,
}

pub(super) fn export_drawing(
    host: &dyn Host,
    call: &Request,
    args: DrawingExportArgs,
) -> ToolResult {
    call.check()?;
    let (document, revision, path) = output::source(
        host,
        &args.file_name,
        &["pdf", "svg", "dxf"],
        args.expected_revision,
    )?;
    let extension = path
        .extension()
        .unwrap()
        .to_string_lossy()
        .to_ascii_lowercase();
    let book = book_id(&document, &args.book)?;
    let drawing = drawings::read(&document, book)?;
    let pages = if let Some(page) = args.page {
        let page = selector(
            &page,
            "sheet",
            drawing
                .pages
                .iter()
                .filter(|p| p.number == page || p.info.title == page)
                .map(|p| p.id),
        )?;
        let selected = drawing
            .pages
            .iter()
            .find(|p| p.id == page)
            .ok_or_else(|| ToolError::not_found(page, "Drawing page").involving(book))?;
        std::slice::from_ref(selected)
    } else {
        drawing.pages.as_slice()
    };
    if pages.is_empty() || (extension != "pdf" && pages.len() != 1) {
        return Err(ToolError::invalid(
            "Select a single page for SVG or DXF, or one or more pages for PDF",
        ));
    }

    let selected = pages.iter().map(|page| page.id).collect();
    let compiler = Compiler {
        omit_display: true,
        ..Compiler::default()
    };
    let model = call.finish(compiler.compile_drawing_pages(
        &document,
        revision,
        &selected,
        call.backend,
        Some(&|| call.cancelled()),
    ))?;
    let evaluation = call.finish(model.drawing_pages(
        &document,
        revision,
        &DrawingProviders::default(),
        &selected,
    ))?;
    let mut sheets = Vec::with_capacity(pages.len());
    for page in pages {
        call.check()?;
        let reference = PageRef {
            book,
            page: page.id,
        };
        sheets.push(
            export::render_drawing_page(&model, &document, revision, &reference, &evaluation)
                .map_err(|e| {
                    ToolError::new(
                        "export_failed",
                        format!("Page {} cannot export: {e}", page.number),
                    )
                    .involving(book)
                    .involving(page.id)
                })?,
        );
    }
    let bytes = match extension.as_str() {
        "pdf" => pdf::render_pdf(&sheets, document.name()),
        "svg" => svg::render_svg(&sheets[0]).into_bytes(),
        "dxf" => {
            let (scale, code) = export::dxf::unit_scale(LengthUnit::Millimeter);
            dxf::render_dxf(&sheets[0], scale, code).into_bytes()
        }
        _ => unreachable!("checked drawing file extension"),
    };
    call.check()?;
    let path = output::publish(host, call, revision, path, &bytes)?;
    let pages = sheets
        .iter()
        .map(|p| {
            json!({
                "id": p.id, "number": p.number, "size_mm": p.size_mm,
                "vectors": p.polylines.len() + p.arcs.len() + p.fills.len(), "texts": p.texts.len(),
            })
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "revision": revision, "book": book, "pages": pages,
        "format": extension, "path": path, "bytes": bytes.len(),
    }))
}

//! The default project title block, lower right inside the printable border.
//!
//! ```text
//! +---------------------------------------+-----------+
//! | Project                               |           |
//! +---------------------------------------+    logo   |
//! | Title                                 |           |
//! +-----------+----------------+----------+-----------+
//! | Sheet     | Units / scale  | Drawn by | Revision  |
//! +-----------+----------------+----------+-----------+
//! ```
//!
//! Without the logo both identity fields span the full width. Values wrap
//! within their cells and rows grow to keep the printed information readable.
use super::{Page, TextCell, source::invalid};
use crate::document::DocumentError;

/// Label text height in every cell.
pub const LABEL_MM: f64 = 1.8;
/// Ordinary value text height.
pub const VALUE_MM: f64 = 2.3;
/// Drawing title text height.
pub const TITLE_MM: f64 = 3.;
/// Line pitch relative to text height.
pub const PITCH: f64 = 1.25;
/// Monospaced advance relative to text height (matches the page layout).
const ADVANCE: f64 = super::CHAR_MM / super::FONT_MM;
/// Outer frame and inner cell line widths.
pub const FRAME_MM: f64 = 0.5;
pub const CELL_MM: f64 = 0.25;
const MAX_WIDTH_MM: f64 = 140.;
/// Insets shared by the paper renderer and inline editor.
pub const TITLE_PAD_MM: f64 = 1.;
pub const TITLE_LABEL_GAP_MM: f64 = 0.6;
/// The bundled application logo: an 8-bit RGB, non-interlaced PNG.
pub const LOGO_PNG: &[u8] =
    include_bytes!("../../../../assets/branding/toskcad-logo-titleblock.png");

/// The logo's pixel size, read from its PNG header.
pub fn logo_size() -> [u32; 2] {
    let w = u32::from_be_bytes(LOGO_PNG[16..20].try_into().unwrap_or_default());
    let h = u32::from_be_bytes(LOGO_PNG[20..24].try_into().unwrap_or_default());
    [w, h]
}
/// Concatenated IDAT payload: a zlib stream of PNG-filtered scanlines,
/// directly usable as a PDF FlateDecode image with PNG predictors.
pub fn logo_idat() -> Vec<u8> {
    let mut out = vec![];
    let mut i = 8;
    while i + 8 <= LOGO_PNG.len() {
        let n = u32::from_be_bytes(LOGO_PNG[i..i + 4].try_into().unwrap_or_default()) as usize;
        let kind = &LOGO_PNG[i + 4..i + 8];
        if kind == b"IDAT" {
            out.extend_from_slice(&LOGO_PNG[i + 8..i + 8 + n]);
        }
        i += 12 + n;
    }
    out
}

pub(super) struct TitleBlock {
    pub cells: Vec<TextCell>,
    pub logo: Option<[f64; 4]>,
    pub top_mm: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitleField {
    Project,
    Title,
    Author,
    Checker,
    Revision,
    Number,
}

impl TitleField {
    fn select<T>(self, project: T, title: T, author: T, checker: T, revision: T, number: T) -> T {
        match self {
            Self::Project => project,
            Self::Title => title,
            Self::Author => author,
            Self::Checker => checker,
            Self::Revision => revision,
            Self::Number => number,
        }
    }

    pub fn value(self, page: &Page) -> &str {
        self.select(
            &page.info.project,
            &page.info.title,
            &page.info.author,
            &page.info.checker,
            &page.info.revision,
            &page.number,
        )
    }

    pub fn value_mut(self, page: &mut Page) -> &mut String {
        self.select(
            &mut page.info.project,
            &mut page.info.title,
            &mut page.info.author,
            &mut page.info.checker,
            &mut page.info.revision,
            &mut page.number,
        )
    }
}

struct Field {
    label: &'static str,
    value: String,
    height: f64,
    editable: Option<TitleField>,
}
fn field(label: &'static str, value: &str, height: f64) -> Field {
    Field {
        label,
        value: if value.trim().is_empty() {
            "—".into()
        } else {
            value.into()
        },
        height,
        editable: None,
    }
}
fn editable(key: TitleField, label: &'static str, page: &Page, height: f64) -> Field {
    Field {
        editable: Some(key),
        ..field(label, key.value(page), height)
    }
}
fn chars(width: f64, height: f64) -> usize {
    ((width - 2. * TITLE_PAD_MM) / (height * ADVANCE))
        .floor()
        .max(0.) as usize
}
fn cell_height(lines: usize, height: f64) -> f64 {
    2. * TITLE_PAD_MM + LABEL_MM + TITLE_LABEL_GAP_MM + lines.max(1) as f64 * height * PITCH
}

/// Lay out the title block for page `index` of `total`, bottom-right inside
/// `printable` (`[x0, y0, x1, y1]`).
pub(super) fn title_block(
    page: &Page,
    index: usize,
    total: usize,
    printable: [f64; 4],
) -> Result<TitleBlock, DocumentError> {
    let [px0, py0, px1, py1] = printable;
    let width = (px1 - px0).min(MAX_WIDTH_MM);
    let sheet_width = 0.20 * width;
    let units_width = 0.31 * width;
    let author_width = 0.30 * width;
    let revision_width = width - sheet_width - units_width - author_width;
    if chars(revision_width, LABEL_MM) < "Revision".len() {
        return Err(invalid(
            "The printable area is too narrow for a title block",
        ));
    }
    let logo_width = if page.settings.app_logo {
        0.22 * width
    } else {
        0.
    };
    let identity_width = width - logo_width;
    let number = page.number.trim();
    let count = format!("{index} / {total}");
    let sheet = if number.is_empty() || number == index.to_string() {
        count
    } else {
        format!("{count} · {number}")
    };
    let rows = [
        vec![(
            editable(TitleField::Project, "Project", page, VALUE_MM),
            identity_width,
        )],
        vec![(
            editable(TitleField::Title, "Title", page, TITLE_MM),
            identity_width,
        )],
        vec![
            (field("Sheet", &sheet, VALUE_MM), sheet_width),
            (
                field(
                    "Units / scale",
                    &format!("mm / {}", super::sheet_scale_label(page)),
                    VALUE_MM,
                ),
                units_width,
            ),
            (
                editable(TitleField::Author, "Drawn by", page, VALUE_MM),
                author_width,
            ),
            (
                editable(TitleField::Revision, "Revision", page, VALUE_MM),
                revision_width,
            ),
        ],
    ];
    let wrapped: Vec<Vec<(Field, f64, Vec<String>)>> = rows
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|(f, span)| {
                    let lines = super::wrap_text(&f.value, chars(span, f.height));
                    (f, span, lines)
                })
                .collect()
        })
        .collect();
    let heights: Vec<f64> = wrapped
        .iter()
        .map(|row| {
            row.iter()
                .map(|(f, _, lines)| cell_height(lines.len(), f.height))
                .fold(0., f64::max)
        })
        .collect();
    let total_height: f64 = heights.iter().sum();
    if total_height > py1 - py0 - 10. {
        return Err(invalid(
            "Title block text does not fit this paper. Shorten the fields or select larger paper; required text will not be clipped",
        ));
    }
    let x0 = px1 - width;
    let top = py1 - total_height;
    let mut cells = vec![];
    let mut y = top;
    for (row, height) in wrapped.into_iter().zip(&heights) {
        let mut x = x0;
        for (f, span, lines) in row {
            cells.push(TextCell {
                rect_mm: [x, y, x + span, y + height],
                label: f.label.into(),
                lines,
                height_mm: f.height,
                title_field: f.editable,
            });
            x += span;
        }
        y += height;
    }
    let logo_rect = page.settings.app_logo.then(|| {
        let identity_height = heights[0] + heights[1];
        let [pw, ph] = logo_size().map(f64::from);
        let bw = logo_width - 2. * TITLE_PAD_MM;
        let bh = identity_height - 2. * TITLE_PAD_MM;
        let scale = (bw / pw).min(bh / ph);
        let (lw, lh) = (pw * scale, ph * scale);
        let cx = px1 - logo_width * 0.5;
        let cy = top + identity_height * 0.5;
        [cx - lw * 0.5, cy - lh * 0.5, cx + lw * 0.5, cy + lh * 0.5]
    });
    // The title row's cell order puts the title first, then the project, so
    // consumers can find both without knowing the geometry.
    cells.swap(0, 1);
    Ok(TitleBlock {
        cells,
        logo: logo_rect,
        top_mm: top,
    })
}

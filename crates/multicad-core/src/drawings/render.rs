//! One device-independent description of a checked drawing page, in paper
//! millimeters with y down. The SVG, PDF and drawing-DXF writers all consume
//! it, so every format shows the same geometry, text and line weights.
use super::{
    AnnotationEvaluation, AnnotationGraphic, AnnotationKind, DrawingEvaluation, LINE_MM,
    PageLayout, VectorRole, ViewEvaluation, layout_page, sheet_dimension, sheet_graphic,
};
use crate::document::{Document, EntityId};
use multicad_precision::PortableMath as _;

/// What an item is, for layers, classes and styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Border,
    Title,
    Visible,
    Hidden,
    Section,
    Hatch,
    /// Display-only panel wood grain.
    Grain,
    Dimension,
    Note,
    Leader,
    Weld,
    Table,
    Draft,
    /// View names and their actual paper:model scales.
    ViewLabel,
}
impl Layer {
    pub fn name(self) -> &'static str {
        match self {
            Self::Border => "border",
            Self::Title => "title",
            Self::Visible => "visible",
            Self::Hidden => "hidden",
            Self::Section => "section",
            Self::Hatch => "hatch",
            Self::Grain => "grain",
            Self::Dimension => "dimension",
            Self::Note => "note",
            Self::Leader => "leader",
            Self::Weld => "weld",
            Self::Table => "table",
            Self::Draft => "draft",
            Self::ViewLabel => "view_label",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pub color_rgb: Option<[u8; 3]>,
    pub layer: Layer,
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub width_mm: f64,
    pub dashed: bool,
}
/// Counterclockwise on paper from `start_rad` to `end_rad` (y down).
#[derive(Clone, Debug, PartialEq)]
pub struct Arc {
    pub layer: Layer,
    pub center: [f64; 2],
    pub radius_mm: f64,
    pub start_rad: f64,
    pub end_rad: f64,
    pub width_mm: f64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub color_rgb: Option<[u8; 3]>,
    pub layer: Layer,
    pub points: Vec<[f64; 2]>,
}
/// One line of text; `at` is the left end of its baseline. `angle_deg`
/// turns clockwise on paper.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub layer: Layer,
    pub at: [f64; 2],
    pub height_mm: f64,
    pub angle_deg: f64,
    pub text: String,
}
impl Text {
    /// Place each row at the left end of its own baseline in paper coordinates.
    pub fn lines(
        layer: Layer,
        at: [f64; 2],
        height_mm: f64,
        angle_deg: f64,
        value: &str,
    ) -> impl Iterator<Item = Self> + '_ {
        let (s, c) = angle_deg.to_radians().portable_sin_cos();
        value.lines().enumerate().map(move |(i, line)| {
            let down = i as f64 * LINE_MM;
            Self {
                layer,
                at: [at[0] - s * down, at[1] + c * down],
                height_mm,
                angle_deg,
                text: line.to_owned(),
            }
        })
    }
}

/// Shared paper baselines for a sheet's title fields and free text notes.
pub fn layout_texts(layout: &PageLayout) -> Vec<Text> {
    use super::{LABEL_MM, PITCH, TITLE_LABEL_GAP_MM, TITLE_PAD_MM};
    let mut texts = Vec::new();
    for cell in &layout.title_cells {
        let [x, y, _, _] = cell.rect_mm;
        let left = x + TITLE_PAD_MM;
        texts.push(Text {
            layer: Layer::Title,
            at: [left, y + TITLE_PAD_MM + LABEL_MM],
            height_mm: LABEL_MM,
            angle_deg: 0.,
            text: cell.label.clone(),
        });
        let h = cell.height_mm;
        for (i, line) in cell.lines.iter().enumerate() {
            texts.push(Text {
                layer: Layer::Title,
                at: [
                    left,
                    y + TITLE_PAD_MM + LABEL_MM + TITLE_LABEL_GAP_MM + h + i as f64 * h * PITCH,
                ],
                height_mm: h,
                angle_deg: 0.,
                text: line.trim_end().to_owned(),
            });
        }
    }
    for cell in &layout.notes {
        let [x, y, _, _] = cell.rect_mm;
        for (i, line) in cell.lines.iter().enumerate() {
            texts.push(Text {
                layer: Layer::Note,
                at: [x, y + cell.height_mm + i as f64 * LINE_MM],
                height_mm: cell.height_mm,
                angle_deg: 0.,
                text: line.trim_end().to_owned(),
            });
        }
    }
    texts
}

pub fn annotation_texts<'a>(
    kind: &AnnotationKind,
    graphic: &'a AnnotationGraphic,
) -> impl Iterator<Item = Text> + 'a {
    let layer = annotation_layer(kind);
    Text::lines(
        layer,
        graphic.text_mm,
        super::ANNOTATION_TEXT_MM,
        graphic.text_angle_deg,
        &graphic.text,
    )
    .chain(
        graphic.labels.iter().flat_map(move |(at, label)| {
            Text::lines(layer, *at, super::ANNOTATION_TEXT_MM, 0., label)
        }),
    )
}

fn annotation_layer(kind: &AnnotationKind) -> Layer {
    match kind {
        AnnotationKind::Dimension { .. }
        | AnnotationKind::DraftDimension { .. }
        | AnnotationKind::SheetDimension { .. } => Layer::Dimension,
        AnnotationKind::Note { .. } => Layer::Note,
        AnnotationKind::Leader { .. } => Layer::Leader,
        AnnotationKind::Weld { .. } => Layer::Weld,
        AnnotationKind::Table { .. } => Layer::Table,
        AnnotationKind::Draft { .. } => Layer::Draft,
    }
}
pub const REFERENCE_IMAGE_CAPABILITY: &str = "drawings.reference_images.1";

/// Model and paper coordinates are independent of zoom, resolution and DPI.
pub fn project_reference(
    view: &super::DrawingView,
    corners: [[f64; 3]; 4],
) -> Option<[[f64; 2]; 4]> {
    let points = corners.map(|world| view.paper_point(super::view_coordinates(view, world)));
    let [a, b, _, d] = points;
    let area = (b[0] - a[0]) * (d[1] - a[1]) - (d[0] - a[0]) * (b[1] - a[1]);
    (area.abs() > 1e-10 && area.is_finite()).then_some(points)
}

#[derive(Clone, Debug, PartialEq)]
pub struct PaperImage {
    pub view: EntityId,
    pub corners_mm: [[f64; 2]; 4],
    pub size: [u32; 2],
    pub hash: crate::project_file::ContentHash,
    pub opacity: f32,
    pub rgba: std::sync::Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PageRender {
    pub images: Vec<PaperImage>,
    pub id: EntityId,
    pub number: String,
    pub title: String,
    pub size_mm: [f64; 2],
    pub polylines: Vec<Polyline>,
    pub arcs: Vec<Arc>,
    pub fills: Vec<Fill>,
    pub texts: Vec<Text>,
    /// Paper rectangles showing the bundled application logo
    /// (`drawings::LOGO_PNG`), on the title layer.
    pub logos: Vec<[f64; 4]>,
}
impl PageRender {
    /// Paint adjacent triangles of one material as a single compound path.
    /// Separate antialiased fills leave pale seams along the triangulation.
    pub(super) fn hatch_batches(&self) -> impl Iterator<Item = &[Fill]> {
        self.fills
            .chunk_by(|a, b| a.layer == b.layer && a.color_rgb == b.color_rgb)
            .filter(|batch| batch[0].layer == Layer::Hatch)
    }

    /// Pattern strokes follow the fills and precede outlines and annotations,
    /// independent of the order in which the geometry was projected.
    pub(super) fn paint_lines(&self) -> impl Iterator<Item = &Polyline> {
        let lines = |hatch| {
            self.polylines
                .iter()
                .filter(move |line| (line.layer == Layer::Hatch) == hatch)
        };
        lines(true).chain(lines(false))
    }

    pub(super) fn foreground_fills(&self) -> impl Iterator<Item = &Fill> {
        self.fills.iter().filter(|fill| fill.layer != Layer::Hatch)
    }

    fn graphic(&mut self, kind: &AnnotationKind, g: &AnnotationGraphic, width: f64) {
        let layer = annotation_layer(kind);
        for [a, b] in &g.lines {
            self.polylines.push(Polyline {
                color_rgb: None,
                layer,
                points: vec![*a, *b],
                closed: false,
                width_mm: width,
                dashed: false,
            });
        }
        for (center, r, start, end) in &g.arcs {
            self.arcs.push(Arc {
                layer,
                center: *center,
                radius_mm: *r,
                start_rad: *start,
                end_rad: *end,
                width_mm: width,
            });
        }
        for (tip, dir) in &g.arrows {
            let back = [
                tip[0] - dir[0] * super::ARROW_MM,
                tip[1] - dir[1] * super::ARROW_MM,
            ];
            let n = [-dir[1] * 0.45, dir[0] * 0.45];
            self.fills.push(Fill {
                color_rgb: None,
                layer,
                points: vec![
                    *tip,
                    [back[0] + n[0], back[1] + n[1]],
                    [back[0] - n[0], back[1] - n[1]],
                ],
            });
        }
        self.texts.extend(annotation_texts(kind, g));
    }
    /// Bounds of everything drawn, for clipping checks.
    pub fn content_bounds(&self) -> Option<[f64; 4]> {
        let mut b = [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ];
        let mut grow = |p: [f64; 2]| {
            b = [
                b[0].min(p[0]),
                b[1].min(p[1]),
                b[2].max(p[0]),
                b[3].max(p[1]),
            ];
        };
        self.polylines
            .iter()
            .flat_map(|p| &p.points)
            .for_each(|p| grow(*p));
        self.fills
            .iter()
            .flat_map(|f| &f.points)
            .for_each(|p| grow(*p));
        for a in &self.arcs {
            grow([a.center[0] - a.radius_mm, a.center[1] - a.radius_mm]);
            grow([a.center[0] + a.radius_mm, a.center[1] + a.radius_mm]);
        }
        for t in &self.texts {
            grow(t.at);
        }
        b[0].is_finite().then_some(b)
    }
}

/// Render one page from a current, checked evaluation. Stale results,
/// unresolved views and detached dimensions are refused.
pub fn render_page(
    document: &Document,
    revision: u64,
    book: EntityId,
    page: EntityId,
    evaluation: &DrawingEvaluation,
) -> Result<PageRender, String> {
    let checked = evaluation.checked_page(document, revision, book, page)?;
    let drawing = super::read(document, book).map_err(|e| e.to_string())?;
    let (index, page) = drawing
        .pages
        .iter()
        .enumerate()
        .find(|(_, p)| p.id == page)
        .ok_or("Drawing page is missing")?;
    let layout = layout_page(page, index + 1, drawing.pages.len()).map_err(|e| e.to_string())?;
    let mut out = PageRender {
        id: page.id,
        number: page.number.clone(),
        title: page.info.title.clone(),
        size_mm: layout.paper_mm,
        texts: layout_texts(&layout),
        ..Default::default()
    };
    let [x0, y0, x1, y1] = layout.printable_mm;
    out.polylines.push(Polyline {
        color_rgb: None,
        layer: Layer::Border,
        points: vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
        closed: true,
        width_mm: 0.5,
        dashed: false,
    });
    title_block(&mut out, &layout);
    out.polylines.extend(super::detail_guides(page));
    if !page.reference_image_views.is_empty() {
        use crate::model::imports::raster;
        for entity in raster::images(document) {
            let image = raster::read(entity).map_err(|e| e.to_string())?;
            let corners = image.placement.corners(image.size);
            let mut decoded = None;
            for (result, view) in &checked {
                if !page.reference_image_views.contains(&view.id)
                    || !matches!(result, ViewEvaluation::Ready { .. })
                {
                    continue;
                }
                let Some(corners_mm) = project_reference(view, corners) else {
                    continue;
                };
                if decoded.is_none() {
                    decoded = Some(std::sync::Arc::<[u8]>::from(
                        image.rgba().map_err(|e| e.to_string())?,
                    ));
                }
                out.images.push(PaperImage {
                    view: view.id,
                    corners_mm,
                    size: image.size,
                    hash: image.hash,
                    opacity: image.placement.opacity,
                    rgba: decoded.as_ref().unwrap().clone(),
                });
            }
        }
    }
    for render in &page.renders {
        let [x0, y0, x1, y1] = render.rect_mm();
        out.images.push(PaperImage {
            view: render.id,
            corners_mm: [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
            size: render.image.size,
            hash: render.image.hash,
            opacity: 1.,
            rgba: render.image.rgba().map_err(|e| e.to_string())?.into(),
        });
    }
    for (result, view) in &checked {
        let ViewEvaluation::Ready {
            vectors, labels, ..
        } = result
        else {
            continue;
        };
        for label in labels {
            out.texts.extend(Text::lines(
                Layer::Note,
                view.paper_point(label.at_mm),
                super::SOURCE_LABEL_MM,
                0.,
                &label.text,
            ));
        }
        for vector in vectors {
            if let super::VectorCurve::HatchTriangle { points } = vector.curve {
                // Nonzero winding in PDF and SVG must not cancel overlapping
                // facets of the same color if their source normals differ.
                let [a, b, c] = points.map(|p| view.paper_point(p));
                let area = (b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1]);
                out.fills.push(Fill {
                    color_rgb: vector.color_rgb,
                    layer: Layer::Hatch,
                    points: if area < 0. {
                        vec![a, c, b]
                    } else {
                        vec![a, b, c]
                    },
                });
                continue;
            }
            out.polylines.push(Polyline {
                color_rgb: vector.color_rgb,
                layer: match vector.role {
                    VectorRole::Visible => Layer::Visible,
                    VectorRole::Hidden => Layer::Hidden,
                    VectorRole::Section => Layer::Section,
                    VectorRole::Hatch => Layer::Hatch,
                    VectorRole::Grain => Layer::Grain,
                },
                points: vector
                    .preview_mm
                    .iter()
                    .map(|p| view.paper_point(*p))
                    .collect(),
                closed: false,
                width_mm: vector.line_width_mm,
                dashed: vector.role == VectorRole::Hidden,
            });
        }
        for symbol in evaluation.placed_weld_symbols(page, view) {
            out.graphic(&symbol.kind, &sheet_graphic(&symbol), 0.18);
        }
    }
    for caption in super::view_captions(page, &layout, Some(evaluation)) {
        out.texts.extend(Text::lines(
            Layer::ViewLabel,
            caption.at,
            caption.height_mm,
            0.,
            &caption.text,
        ));
    }
    for annotation in &page.annotations {
        let (g, width) = match &annotation.kind {
            AnnotationKind::Dimension { .. } => match evaluation.annotations.get(&annotation.id) {
                Some(AnnotationEvaluation::Ready { graphic }) => (graphic.clone(), 0.18),
                _ => return Err("A dimension is not evaluated".into()),
            },
            AnnotationKind::DraftDimension {
                a,
                b,
                offset_mm,
                precision,
                paper_space,
            } => (
                sheet_dimension(page, *a, *b, *offset_mm, *precision, *paper_space),
                0.18,
            ),
            AnnotationKind::Draft { line_width_mm, .. } => {
                (sheet_graphic(annotation), *line_width_mm)
            }
            _ => (sheet_graphic(annotation), 0.18),
        };
        out.graphic(&annotation.kind, &g, width);
    }
    Ok(out)
}

/// The title block's frame, cell rules, and optional logo.
fn title_block(out: &mut PageRender, layout: &super::PageLayout) {
    use super::{CELL_MM, FRAME_MM};
    let rect = |r: [f64; 4], width: f64| Polyline {
        color_rgb: None,
        layer: Layer::Title,
        points: vec![[r[0], r[1]], [r[2], r[1]], [r[2], r[3]], [r[0], r[3]]],
        closed: true,
        width_mm: width,
        dashed: false,
    };
    for cell in &layout.title_cells {
        out.polylines.push(rect(cell.rect_mm, CELL_MM));
    }
    if let Some(frame) = super::title_block_rect(layout) {
        out.polylines.push(rect(frame, FRAME_MM));
    }
    out.logos.extend(layout.logo_mm);
}

#[test]
fn colored_materials_paint_below_linework_and_dimension_arrows_in_each_export() {
    use super::{dxf, pdf, svg};

    let [a, b, c, d] = [[2., 2.], [8., 2.], [8., 8.], [2., 8.]];
    let line = |layer, color_rgb| Polyline {
        layer,
        color_rgb,
        points: vec![a, b],
        width_mm: 0.25,
        closed: false,
        dashed: false,
    };
    let triangle = |points| Fill {
        layer: Layer::Hatch,
        color_rgb: Some([51, 102, 204]),
        points,
    };
    let page = PageRender {
        size_mm: [10., 10.],
        polylines: vec![
            line(Layer::Visible, None),
            line(Layer::Hatch, Some([255, 0, 0])),
        ],
        fills: vec![
            Fill {
                layer: Layer::Dimension,
                color_rgb: None,
                points: vec![a, [3., 1.8], [3., 2.2]],
            },
            triangle(vec![a, b, c]),
            triangle(vec![a, c, d]),
        ],
        ..Default::default()
    };
    let svg = svg::render_svg(&page);
    let pdf = pdf::render_pdf(std::slice::from_ref(&page), "Color");
    let pdf = String::from_utf8_lossy(&pdf);
    let dxf = dxf::render_dxf(&page, 1., 4);
    let ordered = |output: &str, markers: [&str; 4]| {
        let positions = markers.map(|marker| {
            output
                .find(marker)
                .unwrap_or_else(|| panic!("Missing {marker}"))
        });
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{markers:?}"
        );
    };
    ordered(
        &svg,
        [
            r##"fill="#3366CC""##,
            r##"stroke="#FF0000""##,
            r#"class="visible""#,
            r#"class="dimension""#,
        ],
    );
    assert_eq!(svg.matches("ZM").count(), 1, "one compound fill");
    ordered(
        &pdf,
        ["q 0.2 0.4 0.8 rg", "q 1 0 0 RG", "\n0.709 w", " h f\n"],
    );
    assert_eq!(pdf.matches(" h f Q").count(), 1, "one compound fill");
    ordered(
        &dxf,
        [
            "SOLID\n8\nVIEW_HATCH\n62\n",
            "LINE\n8\nVIEW_HATCH\n62\n1\n",
            "LINE\n8\nVIEW_VISIBLE",
            "SOLID\n8\nDIMENSIONS",
        ],
    );
    assert_eq!(dxf.matches("SOLID\n8\nVIEW_HATCH\n62\n").count(), 2);
}

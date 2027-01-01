use super::guided::ViewPlacement;
use super::loading::{self, PreviewState};
use super::title_edit::TitleCellTarget;
use crate::egui;
use multicad_core::{
    document::EntityId,
    drawings::{
        self, DrawingEvaluation, Page, VectorCurve, VectorRole, ViewEvaluation,
        render::{self, Layer, Text},
    },
};
use multicad_precision::PortableMath as _;

/// Screen-space navigation for the current sheet. Drawing coordinates and the
/// evaluated geometry stay the same when the camera moves.
#[derive(Default)]
pub(super) struct SheetView {
    pub(super) blueprint: bool,
    page: Option<EntityId>,
    zoom: f32,
    pan: egui::Vec2,
    middle: Option<egui::Pos2>,
    image_stamp: Option<multicad_core::commands::SessionStamp>,
    images: Vec<Underlay>,
    pub(super) renders: super::renders::RenderCanvas,
}

/// Display colors never enter the drawing book or its export evaluation.
#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub paper: egui::Color32,
    pub ink: egui::Color32,
    pub hidden: egui::Color32,
    pub border: egui::Color32,
    pub accent: egui::Color32,
    pub warning: egui::Color32,
    pub selection: egui::Color32,
}

impl Palette {
    fn vector_color(self, role: VectorRole, rgb: Option<[u8; 3]>) -> egui::Color32 {
        match rgb {
            Some([r, g, b]) => egui::Color32::from_rgb(r, g, b),
            None if matches!(role, VectorRole::Hidden | VectorRole::Grain) => self.hidden,
            None => self.ink,
        }
    }
}

// A raw mesh shares the exact edges of neighboring triangles. Feathering
// each triangle separately would draw pale seams through solid regions.
fn add_fill(mesh: &mut egui::Mesh, points: [egui::Pos2; 3], color: egui::Color32) {
    let first = mesh.vertices.len() as u32;
    for point in points {
        mesh.colored_vertex(point, color);
    }
    mesh.indices.extend([first, first + 1, first + 2]);
}

impl SheetView {
    pub(super) fn palette(&self) -> Palette {
        use egui::Color32;
        if self.blueprint {
            Palette {
                paper: Color32::from_rgb(48, 116, 164),
                ink: Color32::WHITE,
                hidden: Color32::from_rgb(191, 224, 242),
                border: Color32::from_rgb(149, 199, 230),
                accent: Color32::from_rgb(255, 223, 100),
                warning: Color32::from_rgb(255, 203, 184),
                selection: Color32::from_rgb(20, 56, 90),
            }
        } else {
            Palette {
                paper: Color32::from_gray(250),
                ink: Color32::BLACK,
                hidden: Color32::from_gray(115),
                border: Color32::from_gray(170),
                accent: Color32::from_rgb(30, 110, 180),
                warning: Color32::DARK_RED,
                selection: Color32::from_rgb(184, 215, 251),
            }
        }
    }
}

struct Underlay {
    texture: egui::TextureHandle,
    corners: [[f64; 3]; 4],
    opacity: f32,
}

impl SheetView {
    pub(super) fn sync_images(
        &mut self,
        ctx: &egui::Context,
        session: &multicad_core::commands::Session,
        page: &Page,
    ) {
        use multicad_core::model::imports::raster;
        if page.reference_image_views.is_empty() {
            self.images.clear();
            self.image_stamp = None;
            return;
        }
        let stamp = session.stamp();
        if self.image_stamp.as_ref() == Some(&stamp) {
            return;
        }
        self.images.clear();
        for entity in raster::images(session.document()) {
            let Ok(image) = raster::read(entity) else {
                continue;
            };
            let Ok(pixels) = image.rgba() else { continue };
            let data =
                egui::ColorImage::from_rgba_unmultiplied(image.size.map(|v| v as usize), &pixels);
            self.images.push(Underlay {
                texture: ctx.load_texture(
                    format!("drawing-reference-{}", image.hash),
                    data,
                    egui::TextureOptions::LINEAR,
                ),
                corners: image.placement.corners(image.size),
                opacity: image.placement.opacity,
            });
        }
        self.image_stamp = Some(stamp);
    }

    fn paint_images(&self, painter: &egui::Painter, paper: egui::Rect, scale: f32, page: &Page) {
        let painter = painter.with_clip_rect(paper.intersect(painter.clip_rect()));
        for image in &self.images {
            for view in &page.views {
                if !page.reference_image_views.contains(&view.id) {
                    continue;
                }
                let Some(points) = render::project_reference(view, image.corners) else {
                    continue;
                };
                let mut mesh = egui::Mesh::with_texture(image.texture.id());
                let color = egui::Color32::from_white_alpha((image.opacity * 255.).round() as u8);
                for ([x, y], [u, v]) in
                    points
                        .into_iter()
                        .zip([[0., 0.], [1., 0.], [1., 1.], [0., 1.]])
                {
                    mesh.vertices.push(egui::epaint::Vertex {
                        pos: paper.min + egui::vec2(x as f32, y as f32) * scale,
                        uv: egui::pos2(u, v),
                        color,
                    });
                }
                mesh.indices.extend([0, 1, 2, 2, 3, 0]);
                painter.add(egui::Shape::mesh(mesh));
            }
        }
    }

    pub(super) fn fit(&mut self) {
        self.zoom = 1.;
        self.pan = egui::Vec2::ZERO;
        self.middle = None;
    }

    fn paper(
        &mut self,
        ui: &egui::Ui,
        page: EntityId,
        viewport: egui::Rect,
        toolbar: egui::Rect,
        hint: Option<egui::Rect>,
        mm: [f64; 2],
    ) -> (egui::Rect, f32) {
        if self.page != Some(page) {
            self.page = Some(page);
            self.fit();
        }
        let dimensions = egui::vec2(mm[0] as f32, mm[1] as f32);
        let (center, fit) = fit_paper(viewport, toolbar, hint, dimensions);
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(viewport);
        ui.input(|input| {
            let pinch = input
                .events
                .iter()
                .any(|event| matches!(event, egui::Event::Zoom(_)));
            for event in &input.events {
                match *event {
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Middle,
                        pressed,
                        ..
                    } => {
                        // Own the drag from its initial press, including over
                        // drawing widgets that respond to the primary button.
                        self.middle = (pressed
                            && hovered
                            && viewport.contains(pos)
                            && !input.pointer.primary_down())
                        .then_some(pos);
                    }
                    egui::Event::PointerMoved(pos) if let Some(previous) = self.middle => {
                        self.pan += pos - previous;
                        self.middle = Some(pos);
                    }
                    egui::Event::WindowFocused(false) => self.middle = None,
                    egui::Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                        ..
                    } if hovered && delta.is_finite() && !input.pointer.primary_down() => {
                        let amount = match unit {
                            egui::MouseWheelUnit::Point if pinch => continue,
                            egui::MouseWheelUnit::Point
                                if !(modifiers.ctrl || modifiers.command) =>
                            {
                                self.pan += delta;
                                continue;
                            }
                            egui::MouseWheelUnit::Point => delta.y,
                            egui::MouseWheelUnit::Line => delta.y * 40.,
                            egui::MouseWheelUnit::Page => delta.y * 240.,
                        };
                        if let Some(pointer) = input.pointer.hover_pos() {
                            self.zoom_at(
                                center,
                                pointer,
                                (amount * 0.0035).clamp(-2., 2.).portable_exp(),
                            );
                        }
                    }
                    egui::Event::Zoom(factor)
                        if hovered
                            && !input.pointer.primary_down()
                            && factor.is_finite()
                            && factor > 0. =>
                    {
                        if let Some(pointer) = input.pointer.hover_pos() {
                            self.zoom_at(center, pointer, factor);
                        }
                    }
                    _ => {}
                }
            }
            if !input.pointer.button_down(egui::PointerButton::Middle) {
                self.middle = None;
            }
        });
        if self.middle.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        let scale = fit * self.zoom;
        let size = dimensions * scale;
        // Keep enough paper visible to recover it by dragging.
        let limit =
            (viewport.size() + size) * 0.5 - viewport.size().min(size).min(egui::Vec2::splat(32.));
        let offset = viewport.center() - center;
        self.pan = self.pan.clamp(offset - limit, offset + limit);
        (egui::Rect::from_center_size(center + self.pan, size), scale)
    }

    fn zoom_at(&mut self, center: egui::Pos2, pointer: egui::Pos2, factor: f32) {
        let zoom = (self.zoom * factor).clamp(0.25, 16.);
        let anchor = pointer - center;
        self.pan = anchor + (self.pan - anchor) * (zoom / self.zoom);
        self.zoom = zoom;
    }
}

fn fit_paper(
    viewport: egui::Rect,
    toolbar: egui::Rect,
    hint: Option<egui::Rect>,
    dimensions: egui::Vec2,
) -> (egui::Pos2, f32) {
    let padding = egui::vec2(24., 28.).min(viewport.size() * 0.25);
    let mut padded = viewport.shrink2(padding);
    if let Some(hint) = hint
        && hint.top() - 4. > padded.top()
    {
        padded.set_bottom(padded.bottom().min(hint.top() - 4.));
    }
    let fit = |area: egui::Rect| (area.width() / dimensions.x).min(area.height() / dimensions.y);
    let scale = fit(padded);
    let toolbar = toolbar.expand(4.);
    let paper = egui::Rect::from_center_size(padded.center(), dimensions * scale);
    if paper.intersects(toolbar) {
        // Keep the largest complete sheet that clears the corner control.
        // Its fit area can stop to the left or above without shrinking the canvas.
        let mut left = padded;
        left.set_right(toolbar.left());
        let mut above = padded;
        above.set_bottom(toolbar.top());
        if let Some((area, scale)) = [left, above]
            .into_iter()
            .filter(|area| area.is_positive())
            .map(|area| (area, fit(area)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
        {
            return (area.center(), scale);
        }
    }
    (padded.center(), scale)
}

fn fit_toolbar(
    ui: &egui::Ui,
    viewport: egui::Rect,
    blueprint: &mut bool,
) -> egui::InnerResponse<bool> {
    use crate::localization::localized_format;
    let light = localized_format!("Light", "Hell");
    let blue = localized_format!("Blueprint", "Blaupause");
    let display = localized_format!(
        "Sheet colors affect the display only. Exports keep their original colors.",
        "Die Blattfarben ändern nur die Anzeige. Exportierte Dateien behalten ihre Farben."
    );
    egui::Area::new(ui.id().with("drawing-viewport-toolbar"))
        .order(egui::Order::Foreground)
        .movable(false)
        .pivot(egui::Align2::RIGHT_BOTTOM)
        .fixed_pos(viewport.right_bottom() - egui::Vec2::splat(12.))
        .default_size(egui::vec2(176., 32.))
        .show(ui.ctx(), |ui| {
            ui.set_clip_rect(viewport);
            egui::Frame::new()
                .fill(egui::Color32::from_rgb(31, 38, 48))
                .corner_radius(8)
                .inner_margin(4)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        ui.selectable_value(blueprint, false, light).on_hover_text(&display);
                        ui.selectable_value(blueprint, true, blue).on_hover_text(&display);
                        crate::icons::compact_button(ui, crate::icons::Icon::Fit, "Fit sheet")
                            .on_hover_text(crate::localization::text(
                                "Reset the sheet view. Scroll to zoom or drag with the wheel button to pan.",
                            ))
                            .clicked()
                    }).inner
                })
                .inner
        })
}

/// What a click on the paper did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct CanvasEvent {
    pub view: Option<EntityId>,
    pub render: Option<super::renders::RenderEvent>,
    pub annotation: Option<EntityId>,
    pub title_field: Option<drawings::TitleField>,
    pub title_cells: [Option<TitleCellTarget>; 6],
    pub clear_view: bool,
    /// While picking a section line: the clicked paper point, in mm.
    pub pick_mm: Option<[f64; 2]>,
    /// The paper's screen rectangle and points per paper millimeter.
    pub paper: Option<(egui::Rect, f32)>,
    /// A view being dragged: its id, the paper mm moved since the press (NaN
    /// when unknown on release), and whether the button was released.
    pub drag: Option<(EntityId, egui::Vec2, bool)>,
}

pub(super) fn paper_point(paper: egui::Rect, scale: f32, position: egui::Pos2) -> [f64; 2] {
    let mm = (position - paper.min) / scale;
    [mm.x as f64, mm.y as f64]
}

/// `picking` is `Some(first point)` while a section line is being picked.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    camera: &mut SheetView,
    page: &Page,
    index: usize,
    total: usize,
    evaluation: Option<&DrawingEvaluation>,
    selected: Option<EntityId>,
    picking: Option<Option<[f64; 2]>>,
    selected_annotation: Option<EntityId>,
    edit_title_fields: bool,
    hint: Option<egui::Rect>,
    placement: Option<&ViewPlacement>,
    state: PreviewState<'_>,
) -> CanvasEvent {
    let layout = match drawings::layout_page(page, index, total) {
        Ok(layout) => layout,
        Err(error) => {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                crate::localization::feedback(error.to_string()),
            );
            return CanvasEvent::default();
        }
    };
    // The placement hint and inspector already show progress. Keep the paper
    // under the pointer when the fitted view schedules another preview.
    if placement.is_none() && state != PreviewState::Idle {
        let (status, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 50.), egui::Sense::hover());
        loading::status(
            ui,
            &ui.painter().with_clip_rect(status),
            status,
            page,
            state,
        );
    }
    let available = ui.available_rect_before_wrap().intersect(ui.clip_rect());
    if !available.is_positive() {
        return CanvasEvent::default();
    }
    let toolbar = fit_toolbar(ui, available, &mut camera.blueprint);
    let palette = camera.palette();
    if toolbar.inner {
        camera.fit();
    }
    let (paper, scale) = camera.paper(
        ui,
        page.id,
        available,
        toolbar.response.rect,
        hint,
        layout.paper_mm,
    );
    let following = placement.and_then(|placement| {
        if !ui.rect_contains_pointer(paper.intersect(available)) {
            return None;
        }
        let pointer = ui.input(|input| input.pointer.hover_pos())?;
        placement.following(page, paper_point(paper, scale, pointer))
    });
    let page = following.as_ref().unwrap_or(page);
    let painter = ui.painter().with_clip_rect(available);
    painter.rect_filled(paper, 0, palette.paper);
    camera.paint_images(&painter, paper, scale, page);
    let render = camera.renders.show(
        ui,
        page,
        paper,
        scale,
        edit_title_fields && camera.middle.is_none(),
        palette,
    );
    // Reserve the material layers below the sheet furniture and all views.
    // Collect their geometry during the normal pass through the vectors.
    let view_painter = painter.with_clip_rect(paper);
    let fill_slot = view_painter.add(egui::Shape::Noop);
    let pattern_slot = view_painter.add(egui::Shape::Noop);
    let mut fills = egui::Mesh::default();
    let mut patterns = Vec::new();
    painter.text(
        egui::pos2(paper.center().x, paper.top() - 12.),
        egui::Align2::CENTER_CENTER,
        loading::paper_label(page),
        egui::FontId::proportional(12.),
        ui.visuals().text_color(),
    );
    let rect = |a: [f64; 4]| {
        egui::Rect::from_min_max(
            paper.min + egui::vec2(a[0] as f32, a[1] as f32) * scale,
            paper.min + egui::vec2(a[2] as f32, a[3] as f32) * scale,
        )
    };
    painter.rect_stroke(
        rect(layout.printable_mm),
        0,
        egui::Stroke::new(0.8, palette.border),
        egui::StrokeKind::Inside,
    );
    for cell in &layout.title_cells {
        let r = rect(cell.rect_mm);
        painter.rect_stroke(
            r,
            0,
            egui::Stroke::new((drawings::CELL_MM as f32 * scale).max(0.6), palette.ink),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(frame) = drawings::title_block_rect(&layout) {
        painter.rect_stroke(
            rect(frame),
            0,
            egui::Stroke::new((drawings::FRAME_MM as f32 * scale).max(1.), palette.ink),
            egui::StrokeKind::Inside,
        );
    }
    if let Some(logo) = layout.logo_mm
        && let Some(texture) = logo_texture(ui.ctx())
    {
        painter.image(
            texture.id(),
            rect(logo),
            egui::Rect::from_min_max(egui::pos2(0., 0.), egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
    }
    for text in render::layout_texts(&layout) {
        paint_paper_text(&painter, paper.min, scale, text, palette.ink);
    }
    let mut clicked = None;
    let mut dragged = None;
    let mut view_area = rect(layout.printable_mm);
    if let Some(block) = drawings::title_block_rect(&layout) {
        view_area.set_bottom(rect(block).top() - 8.);
    }
    for view in &page.views {
        let to_screen = |point| {
            let p = view.paper_point(point);
            paper.min + egui::vec2(p[0] as f32, p[1] as f32) * scale
        };
        let anchor =
            paper.min + egui::vec2(view.position_mm[0] as f32, view.position_mm[1] as f32) * scale;
        match evaluation.and_then(|e| e.views.get(&view.id)) {
            Some(ViewEvaluation::Ready {
                vectors, labels, ..
            }) => {
                for label in labels {
                    for text in Text::lines(
                        Layer::Note,
                        view.paper_point(label.at_mm),
                        drawings::SOURCE_LABEL_MM,
                        0.,
                        &label.text,
                    ) {
                        paint_paper_text(&view_painter, paper.min, scale, text, palette.ink);
                    }
                }
                let mut bounds = if view.detail_size().is_some() {
                    drawings::view_paper_bounds(view, evaluation).map_or(egui::Rect::NOTHING, rect)
                } else {
                    egui::Rect::NOTHING
                };
                for vector in vectors {
                    let color = palette.vector_color(vector.role, vector.color_rgb);
                    if let VectorCurve::HatchTriangle { points } = vector.curve {
                        let triangle = points.map(to_screen);
                        for point in triangle {
                            bounds.extend_with(point);
                        }
                        add_fill(&mut fills, triangle, color);
                        continue;
                    }
                    let points: Vec<_> = vector.preview_mm.iter().map(|p| to_screen(*p)).collect();
                    for point in &points {
                        bounds.extend_with(*point);
                    }
                    let stroke =
                        egui::Stroke::new((vector.line_width_mm as f32 * scale).max(0.6), color);
                    if vector.role == VectorRole::Hatch {
                        patterns.push(egui::Shape::line(points, stroke));
                    } else if vector.role == VectorRole::Hidden {
                        view_painter.extend(egui::Shape::dashed_line(
                            &points,
                            stroke,
                            3. * scale,
                            2. * scale,
                        ));
                    } else {
                        view_painter.add(egui::Shape::line(points, stroke));
                    }
                }
                if bounds.is_finite() && bounds.intersects(paper) {
                    let response = ui
                        .interact(
                            bounds.expand(5.).intersect(paper),
                            ui.id().with(view.id),
                            egui::Sense::click_and_drag(),
                        )
                        .on_hover_text(crate::localization::localized_format!(
                            "{} · {}:{} · click to edit, drag to move",
                            "{} · {}:{} · Zum Bearbeiten anklicken, zum Verschieben ziehen",
                            view.name,
                            view.scale.numerator,
                            view.scale.denominator
                        ));
                    if response.clicked() {
                        clicked = Some(view.id);
                    }
                    if response.hovered() && !response.dragged() && camera.middle.is_none() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
                    }
                    // The drawing camera owns middle-button drags. Only the
                    // primary-button gesture moves an authored drawing view.
                    let primary = egui::PointerButton::Primary;
                    // The whole move since the press, so the drag threshold
                    // is not lost.
                    let moved =
                        ui.input(|i| Some(i.pointer.latest_pos()? - i.pointer.press_origin()?));
                    if response.dragged_by(primary)
                        && let Some(moved) = moved
                    {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        dragged = Some((view.id, moved / scale, false));
                    }
                    if response.drag_stopped_by(primary) {
                        // The press origin is gone on release; the editor
                        // keeps the last move unless this frame has one.
                        let moved = moved.map_or(egui::Vec2::NAN, |m| m / scale);
                        dragged = Some((view.id, moved, true));
                    }
                    if selected == Some(view.id) {
                        view_painter.rect_stroke(
                            bounds.expand(4.),
                            0,
                            egui::Stroke::new(1., palette.accent),
                            egui::StrokeKind::Outside,
                        );
                    }
                }
            }
            Some(ViewEvaluation::Unresolved { message }) => {
                view_painter.text(
                    anchor,
                    egui::Align2::CENTER_CENTER,
                    format!("{}\nUnresolved: {}", view.name, message),
                    egui::FontId::proportional((drawings::SOURCE_LABEL_MM as f32 * scale).max(1.)),
                    palette.warning,
                );
            }
            None => {
                if loading::placeholder(ui, &view_painter, view_area, anchor, view, state, palette)
                {
                    clicked = Some(view.id);
                }
            }
        }
    }
    if !fills.indices.is_empty() {
        view_painter.set(fill_slot, egui::Shape::mesh(fills));
    }
    if !patterns.is_empty() {
        view_painter.set(pattern_slot, egui::Shape::Vec(patterns));
    }
    for caption in drawings::view_captions(page, &layout, evaluation) {
        // Pending views already show their name and scale inside the slot.
        if evaluation
            .and_then(|e| e.views.get(&caption.view))
            .is_none()
        {
            continue;
        }
        for text in Text::lines(
            Layer::ViewLabel,
            caption.at,
            caption.height_mm,
            0.,
            &caption.text,
        ) {
            paint_paper_text(&view_painter, paper.min, scale, text, palette.ink);
        }
    }
    for guide in drawings::detail_guides(page) {
        let points = guide
            .points
            .into_iter()
            .map(|[x, y]| paper.min + egui::vec2(x as f32, y as f32) * scale)
            .collect();
        let stroke = egui::Stroke::new((guide.width_mm as f32 * scale).max(0.8), palette.ink);
        view_painter.add(if guide.closed {
            egui::Shape::closed_line(points, stroke)
        } else {
            egui::Shape::line(points, stroke)
        });
    }
    section_guides(
        &view_painter,
        page,
        evaluation,
        paper.min,
        scale,
        palette.ink,
    );
    if let Some(evaluation) = evaluation {
        for view in &page.views {
            for annotation in evaluation.placed_weld_symbols(page, view) {
                let graphic = drawings::sheet_graphic(&annotation);
                paint_annotation_graphic(
                    &view_painter,
                    paper.min,
                    scale,
                    &annotation.kind,
                    &graphic,
                    0.18,
                    palette.ink,
                );
            }
        }
    }
    let annotation = annotations(
        ui,
        &view_painter,
        page,
        evaluation,
        paper,
        scale,
        selected_annotation,
        palette,
    );
    let over_title_block = drawings::title_block_rect(&layout)
        .is_some_and(|block| ui.rect_contains_pointer(rect(block).intersect(available)));
    let mut title_field = None;
    let mut title_cells = [None; 6];
    for (target, (field, cell)) in title_cells.iter_mut().zip(
        layout
            .title_cells
            .iter()
            .filter_map(|cell| Some((cell.title_field?, cell))),
    ) {
        let [left, top, right, bottom] = cell.rect_mm;
        let hit = rect(cell.rect_mm).intersect(available);
        // Keep the printed caption above the editable value, using the same
        // label height and insets as the sheet's text renderer.
        let value = rect([
            left + drawings::TITLE_PAD_MM,
            top + drawings::TITLE_PAD_MM + drawings::LABEL_MM + drawings::TITLE_LABEL_GAP_MM,
            right - drawings::TITLE_PAD_MM,
            bottom - drawings::TITLE_PAD_MM,
        ]);
        *target = Some(TitleCellTarget {
            field,
            hit,
            value,
            viewport: available,
            font_size: cell.height_mm as f32 * scale,
        });
        if edit_title_fields && hit.is_positive() {
            let response = ui.interact(hit, ui.id().with((page.id, field)), egui::Sense::click());
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::WidgetType::Button,
                    ui.is_enabled(),
                    crate::localization::text(super::title_edit::label(field)),
                )
            });
            let response = response
                .on_hover_cursor(egui::CursorIcon::Text)
                .on_hover_text(crate::localization::text("Double-click to edit this field"));
            if response.double_clicked()
                || response.triple_clicked()
                || (response.clicked() && !response.clicked_by(egui::PointerButton::Primary))
            {
                title_field = Some(field);
            }
        }
    }
    let mut event = CanvasEvent {
        view: clicked.filter(|_| annotation.is_none()),
        render: render.filter(|_| {
            clicked.is_none() && annotation.is_none() && dragged.is_none() && title_field.is_none()
        }),
        annotation,
        title_field,
        title_cells,
        // Check for a miss only after all of the foreground interactions
        // have had their usual hit tolerance, including near a view edge.
        clear_view: (selected.is_some() || camera.renders.selected.is_some())
            && render.is_none()
            && clicked.is_none()
            && annotation.is_none()
            && dragged.is_none()
            && !over_title_block
            && ui.rect_contains_pointer(paper.intersect(available))
            && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Primary)),
        pick_mm: None,
        paper: Some((paper, scale)),
        drag: dragged,
    };
    if let Some(first) = picking {
        let detail = page
            .views
            .iter()
            .find(|v| Some(v.id) == selected)
            .and_then(|v| match v.kind {
                drawings::ViewKind::Detail {
                    window: Some(w), ..
                } => Some(w.half_height_mm.is_some()),
                _ => None,
            });
        let response = ui
            .interact(paper, ui.id().with("section-pick"), egui::Sense::click())
            .on_hover_text(crate::localization::text(match detail {
                Some(true) => "Click opposite corners in the source view.",
                Some(false) => "Click the center and then the rim in the source view.",
                None => "Click the start, then the end of the section line",
            }));
        let to_paper = |p: egui::Pos2| {
            let mm = (p - paper.min) / scale;
            [mm.x as f64, mm.y as f64]
        };
        let color = palette.accent;
        if let (Some(first), Some(pointer)) = (first, response.hover_pos()) {
            let start = paper.min + egui::vec2(first[0] as f32, first[1] as f32) * scale;
            let stroke = egui::Stroke::new(1.4, color);
            if let Some(rect) = detail {
                if rect {
                    view_painter.rect_stroke(
                        egui::Rect::from_two_pos(start, pointer),
                        0,
                        stroke,
                        egui::StrokeKind::Inside,
                    );
                } else {
                    view_painter.circle_stroke(start, start.distance(pointer), stroke);
                }
            }
            view_painter.extend(egui::Shape::dashed_line(
                &[start, pointer],
                egui::Stroke::new(1.4, color),
                5.,
                3.,
            ));
        }
        if response.clicked()
            && let Some(position) = response.interact_pointer_pos()
        {
            event = CanvasEvent {
                pick_mm: Some(to_paper(position)),
                paper: Some((paper, scale)),
                ..Default::default()
            };
        }
    } else {
        ui.allocate_rect(available, egui::Sense::hover());
    }
    event
}

/// Draw each section's cut line, and its far limit dashed, in the other views
/// of the page that see the cut plane edge-on.
fn section_guides(
    painter: &egui::Painter,
    page: &Page,
    evaluation: Option<&DrawingEvaluation>,
    origin: egui::Pos2,
    scale: f32,
    color: egui::Color32,
) {
    for parent in &page.views {
        let Some(ViewEvaluation::Ready { vectors, .. }) =
            evaluation.and_then(|e| e.views.get(&parent.id))
        else {
            continue;
        };
        let mut min = [f64::INFINITY; 2];
        let mut max = [f64::NEG_INFINITY; 2];
        for p in vectors.iter().flat_map(|v| &v.preview_mm) {
            for i in 0..2 {
                min[i] = min[i].min(p[i]);
                max[i] = max[i].max(p[i]);
            }
        }
        if !min[0].is_finite() {
            continue;
        }
        let screen = |p: [f64; 2]| {
            let p = parent.paper_point(p);
            origin + egui::vec2(p[0] as f32, p[1] as f32) * scale
        };
        for section in page.views.iter().filter(|v| v.id != parent.id) {
            let Some(guide) = drawings::section_guide(parent, section, (min, max)) else {
                continue;
            };
            let cut = guide.cut.map(screen);
            painter.line_segment(cut, egui::Stroke::new(1.4, color));
            for text in Text::lines(
                Layer::ViewLabel,
                parent.paper_point(guide.cut[1]),
                drawings::SOURCE_LABEL_MM,
                0.,
                &section.name,
            ) {
                paint_paper_text(painter, origin, scale, text, color);
            }
            if let Some(far) = guide.far {
                painter.extend(egui::Shape::dashed_line(
                    &far.map(screen),
                    egui::Stroke::new(1., color),
                    4.,
                    3.,
                ));
            }
        }
    }
}

/// Draw page annotations. Model dimensions use the current evaluation; a
/// detached or pending dimension shows a marker instead of an old value.
/// Returns the annotation clicked, if any.
#[allow(clippy::too_many_arguments)]
fn annotations(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    page: &Page,
    evaluation: Option<&DrawingEvaluation>,
    paper: egui::Rect,
    scale: f32,
    selected: Option<EntityId>,
    palette: Palette,
) -> Option<EntityId> {
    use drawings::{AnnotationEvaluation, AnnotationKind};
    let to = |p: [f64; 2]| paper.min + egui::vec2(p[0] as f32, p[1] as f32) * scale;
    let mut clicked = None;
    for annotation in &page.annotations {
        let (graphic, width, color) = match &annotation.kind {
            AnnotationKind::Dimension { view, .. } => {
                match evaluation.and_then(|e| e.annotations.get(&annotation.id)) {
                    Some(AnnotationEvaluation::Ready { graphic }) => {
                        (graphic.clone(), 0.18, palette.ink)
                    }
                    other => {
                        let anchor = page
                            .views
                            .iter()
                            .find(|v| v.id == *view)
                            .map_or([20., 20.], |v| v.position_mm);
                        let text = match other {
                            Some(AnnotationEvaluation::Detached { message }) => {
                                format!("Detached dimension: {message}")
                            }
                            None if evaluation.is_none() => continue,
                            _ => "Dimension result unavailable".into(),
                        };
                        painter.text(
                            to([anchor[0], anchor[1] + 12.]),
                            egui::Align2::CENTER_TOP,
                            text,
                            egui::FontId::proportional(
                                (drawings::ANNOTATION_TEXT_MM as f32 * scale).max(1.),
                            ),
                            palette.warning,
                        );
                        continue;
                    }
                }
            }
            AnnotationKind::DraftDimension {
                a,
                b,
                offset_mm,
                precision,
                paper_space,
            } => (
                drawings::sheet_dimension(page, *a, *b, *offset_mm, *precision, *paper_space),
                0.18,
                palette.ink,
            ),
            AnnotationKind::Draft { line_width_mm, .. } => (
                drawings::sheet_graphic(annotation),
                *line_width_mm,
                palette.ink,
            ),
            _ => (drawings::sheet_graphic(annotation), 0.18, palette.ink),
        };
        let color = if selected == Some(annotation.id) {
            palette.accent
        } else {
            color
        };
        paint_annotation_graphic(
            painter,
            paper.min,
            scale,
            &annotation.kind,
            &graphic,
            width,
            color,
        );
        let bounds =
            drawings::table_bounds(annotation).or_else(|| drawings::graphic_bounds(&graphic));
        if let Some([x0, y0, x1, y1]) = bounds {
            let rect = egui::Rect::from_two_pos(to([x0, y0]), to([x1, y1])).expand(3.);
            let response = ui
                .interact(
                    rect.intersect(paper),
                    ui.id().with(("annotation", annotation.id)),
                    egui::Sense::click(),
                )
                .on_hover_text(crate::localization::text("Click to edit this annotation"));
            if response.clicked() {
                clicked = Some(annotation.id);
            }
        }
    }
    clicked
}

pub(super) fn paint_annotation_graphic(
    painter: &egui::Painter,
    origin: egui::Pos2,
    scale: f32,
    kind: &drawings::AnnotationKind,
    graphic: &drawings::AnnotationGraphic,
    width: f64,
    color: egui::Color32,
) {
    let to = |p: [f64; 2]| origin + egui::vec2(p[0] as f32, p[1] as f32) * scale;
    let stroke = egui::Stroke::new((width as f32 * scale).max(0.6), color);
    for [a, b] in &graphic.lines {
        painter.line_segment([to(*a), to(*b)], stroke);
    }
    for (center, r, start, end) in &graphic.arcs {
        let steps = 48;
        let points: Vec<_> = (0..=steps)
            .map(|i| {
                let t = start + (end - start) * i as f64 / steps as f64;
                to([
                    center[0] + r * t.portable_cos(),
                    center[1] + r * t.portable_sin(),
                ])
            })
            .collect();
        painter.add(egui::Shape::line(points, stroke));
    }
    for (tip, dir) in &graphic.arrows {
        let length = drawings::ARROW_MM;
        let back = [tip[0] - dir[0] * length, tip[1] - dir[1] * length];
        let n = [-dir[1] * 0.45, dir[0] * 0.45];
        painter.add(egui::Shape::convex_polygon(
            vec![
                to(*tip),
                to([back[0] + n[0], back[1] + n[1]]),
                to([back[0] - n[0], back[1] - n[1]]),
            ],
            color,
            egui::Stroke::NONE,
        ));
    }
    for text in render::annotation_texts(kind, graphic) {
        paint_paper_text(painter, origin, scale, text, color);
    }
}

fn paint_paper_text(
    painter: &egui::Painter,
    origin: egui::Pos2,
    scale: f32,
    text: Text,
    color: egui::Color32,
) {
    let galley = painter.layout_no_wrap(
        text.text,
        egui::FontId::monospace((text.height_mm as f32 * scale).max(1.)),
        color,
    );
    let Some((row, glyph)) = galley
        .rows
        .first()
        .and_then(|row| row.glyphs.first().map(|glyph| (row, glyph)))
    else {
        return;
    };
    let angle = (text.angle_deg as f32).to_radians();
    let from_top = egui::vec2(row.pos.x, row.pos.y + glyph.pos.y);
    let anchor = origin + egui::vec2(text.at[0] as f32, text.at[1] as f32) * scale;
    let corner = anchor - egui::emath::Rot2::from_angle(angle) * from_top;
    painter.add(egui::epaint::TextShape::new(corner, galley, color).with_angle(angle));
}

/// The bundled title-block logo as a texture, decoded once per context.
pub(super) fn logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::new("drawing-title-logo");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(texture);
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(drawings::LOGO_PNG));
    decoder.set_transformations(png::Transformations::EXPAND);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    let rgb = &pixels[..info.buffer_size()];
    if info.color_type != png::ColorType::Rgb || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let image = egui::ColorImage::from_rgb([info.width as usize, info.height as usize], rgb);
    let texture = ctx.load_texture("drawing-title-logo", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, texture.clone()));
    Some(texture)
}

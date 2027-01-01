//! Studio snapshots are authored paper content. Their image is independent
//! of the model projection, so a sheet can also contain just a render.
use super::{DrawingEditor, canvas::Palette, inspector};
use crate::{
    egui,
    localization::{localized_format, text},
    numeric_field::NumericField,
};
use multicad_core::{
    commands::Session,
    document::EntityId,
    drawings::{Page, PageSettings, SheetRender},
    project_file::ContentHash,
};
use std::collections::BTreeMap;

pub(super) const PLACE_HINT: &str = "Use Render → Place on sheet to add or replace a render.";

#[derive(Default)]
pub(super) struct RenderCanvas {
    pub selected: Option<EntityId>,
    textures: BTreeMap<ContentHash, Option<egui::TextureHandle>>,
    press: Option<(EntityId, egui::Pos2)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct RenderEvent {
    id: EntityId,
    moved_to: Option<[f64; 2]>,
}

fn max_position(settings: &PageSettings, render: &SheetRender) -> [f64; 2] {
    let [w, h] = settings.dimensions();
    let m = settings.margin_mm;
    [
        (w - m - render.width_mm).max(m),
        (h - m - render.height_mm()).max(m),
    ]
}

fn constrain(settings: &PageSettings, render: &SheetRender, position: [f64; 2]) -> [f64; 2] {
    let max = max_position(settings, render);
    std::array::from_fn(|i| position[i].clamp(settings.margin_mm, max[i]))
}

impl RenderCanvas {
    pub fn dragging(&self) -> bool {
        self.press.is_some()
    }

    pub fn sync_selection(&mut self, page: Option<&Page>) {
        self.press = None;
        self.selected = self
            .selected
            .filter(|id| page.is_some_and(|p| p.renders.iter().any(|r| r.id == *id)));
    }

    /// Register image hits first, letting model views, annotations and title
    /// fields claim overlapping areas. Only a released drag edits the draft.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        page: &Page,
        paper: egui::Rect,
        scale: f32,
        editable: bool,
        palette: Palette,
    ) -> Option<RenderEvent> {
        self.textures
            .retain(|hash, _| page.renders.iter().any(|r| r.image.hash == *hash));
        let clip = paper.intersect(ui.clip_rect());
        let painter = ui.painter().with_clip_rect(clip);
        let mut event = None;
        let primary = egui::PointerButton::Primary;
        let previous = self.press.take();
        for render in &page.renders {
            let at = |[x, y]: [f64; 2]| {
                egui::Rect::from_min_size(
                    paper.min + egui::vec2(x as f32, y as f32) * scale,
                    egui::vec2(render.width_mm as f32, render.height_mm() as f32) * scale,
                )
            };
            let mut bounds = at(render.position_mm);
            let mut active = self.selected == Some(render.id);
            if editable {
                let response = ui
                    .interact(
                        bounds.intersect(clip),
                        ui.id().with(("sheet-render", render.id)),
                        egui::Sense::click_and_drag(),
                    )
                    .on_hover_cursor(egui::CursorIcon::Grab)
                    .on_hover_text(localized_format!(
                        "{} · click to edit, drag to move",
                        "{} · Zum Bearbeiten anklicken, zum Verschieben ziehen",
                        render.name
                    ));
                if response.clicked_by(primary) {
                    event = Some(RenderEvent {
                        id: render.id,
                        moved_to: None,
                    });
                }
                let released = response.drag_stopped_by(primary);
                if (response.dragged_by(primary) || released)
                    && let Some(origin) = previous
                        .filter(|(id, _)| *id == render.id)
                        .map(|(_, pos)| pos)
                        .or_else(|| ui.input(|i| i.pointer.press_origin()))
                    && let Some(pointer) = response.interact_pointer_pos()
                {
                    let delta = (pointer - origin) / scale;
                    let [x, y] = render.position_mm;
                    let pos = constrain(
                        &page.settings,
                        render,
                        [x + f64::from(delta.x), y + f64::from(delta.y)],
                    );
                    bounds = at(pos);
                    active = true;
                    if released {
                        event = Some(RenderEvent {
                            id: render.id,
                            moved_to: Some(pos),
                        });
                    } else {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                        self.press = Some((render.id, origin));
                    }
                }
            }
            if !bounds.intersects(clip) {
                continue;
            }
            let image = &render.image;
            let texture = self.textures.entry(image.hash).or_insert_with(|| {
                let pixels = image.rgba().ok()?;
                let data = egui::ColorImage::from_rgba_unmultiplied(
                    image.size.map(|v| v as usize),
                    &pixels,
                );
                Some(ui.ctx().load_texture(
                    format!("sheet-render-{}", image.hash),
                    data,
                    egui::TextureOptions::LINEAR,
                ))
            });
            if let Some(texture) = texture {
                painter.image(
                    texture.id(),
                    bounds,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
            } else {
                painter.text(
                    bounds.center(),
                    egui::Align2::CENTER_CENTER,
                    text("Render unavailable"),
                    egui::FontId::proportional(13.),
                    palette.warning,
                );
            }
            if active {
                painter.rect_stroke(
                    bounds,
                    0,
                    egui::Stroke::new(1.5, palette.accent),
                    egui::StrokeKind::Outside,
                );
            }
        }
        event
    }
}

impl DrawingEditor {
    pub(crate) fn open_render(
        &mut self,
        session: &Session,
        book: EntityId,
        page: EntityId,
        render: EntityId,
    ) -> Result<(), String> {
        if !self.navigation_ready() {
            return Err("Apply or discard sheet edits and finish the active tool first.".into());
        }
        self.select_sheet(session, book, Some(page))?;
        // A replacement may have just changed the already selected sheet.
        self.sync(session)?;
        if !self
            .draft
            .as_ref()
            .is_some_and(|p| p.renders.iter().any(|r| r.id == render))
        {
            return Err("The selected render is missing from this sheet.".into());
        }
        self.sheet_view.fit();
        self.select_render(render);
        Ok(())
    }

    pub(super) fn select_render(&mut self, id: EntityId) {
        self.selected_view = None;
        self.selected_annotation = None;
        self.sheet_view.renders.selected = Some(id);
    }

    pub(super) fn handle_render_event(
        &mut self,
        session: &mut Session,
        event: RenderEvent,
    ) -> Result<(), String> {
        self.select_render(event.id);
        if let Some(position) = event.moved_to {
            self.edit_page_now(
                session,
                "Render moved. Undo restores its position.".into(),
                |_, page| {
                    let render = page
                        .renders
                        .iter_mut()
                        .find(|r| r.id == event.id)
                        .ok_or("The selected render is missing from this sheet.")?;
                    render.position_mm = position;
                    Ok(())
                },
            )?;
        }
        Ok(())
    }

    pub(super) fn render_inspector(&mut self, ui: &mut egui::Ui) -> bool {
        let (Some(page), Some(id)) = (&mut self.draft, self.sheet_view.renders.selected) else {
            return false;
        };
        let Some(render) = page.renders.iter_mut().find(|r| r.id == id) else {
            return false;
        };
        let remove = ui
            .push_id(id, |ui| {
                inspector::page_text(ui, "Render name", &mut render.name, false);
                let settings = &page.settings;
                let m = settings.margin_mm;
                let [w, h] = settings.dimensions();
                let [px, py] = render.image.size;
                ui.small(localized_format!(
                    "{} × {} px · fixed aspect ratio",
                    "{} × {} px · festes Seitenverhältnis",
                    px,
                    py
                ));
                let max_width = (w - 2. * m)
                    .min((h - 2. * m) * f64::from(px) / f64::from(py))
                    .max(1.);
                if NumericField::new(text("Render width"), "mm")
                    .value(ui, &mut render.width_mm, 1. ..=max_width)
                    .input
                    .changed()
                {
                    render.position_mm = constrain(settings, render, render.position_mm);
                }
                ui.label(localized_format!(
                    "Height · {:.2} mm",
                    "Höhe · {:.2} mm",
                    render.height_mm()
                ));
                ui.small(text("Position from the top left of the sheet"));
                let limits = max_position(settings, render);
                ui.columns(2, |columns| {
                    for (i, column) in columns.iter_mut().enumerate() {
                        NumericField::new(["X", "Y"][i], "mm").value(
                            column,
                            &mut render.position_mm[i],
                            m..=limits[i],
                        );
                    }
                });
                ui.separator();
                ui.small(text(PLACE_HINT));
                inspector::action(ui, "Remove render", true).clicked()
            })
            .inner;
        if remove {
            page.renders.retain(|r| r.id != id);
            self.sheet_view.renders.selected = None;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawings::{
        DrawingTool,
        move_tests::{click_at, context, controls, drag, frame, run, texts},
        tests::view_editor,
    };
    use multicad_core::commands::{Actor, Channel};

    fn sheet() -> (DrawingEditor, Session, EntityId) {
        let (mut editor, mut session, _) = view_editor(false);
        let mut bytes = Vec::new();
        {
            let mut png = png::Encoder::new(&mut bytes, 2, 1);
            png.set_color(png::ColorType::Rgb);
            png.write_header()
                .unwrap()
                .write_image_data(&[200, 30, 30, 0, 180, 120])
                .unwrap();
        }
        let render = SheetRender::new("Studio front".into(), [30., 40.], 80., &bytes).unwrap();
        let id = render.id;
        let page = editor.draft.as_mut().unwrap();
        page.renders.push(render);
        editor
            .invoke(&mut session, DrawingTool::Apply, Channel::Ui)
            .unwrap();
        (editor, session, id)
    }

    #[test]
    fn embedded_render_paints_at_paper_scale_and_drag_commits_once() {
        let (mut e, mut s, id) = sheet();
        let ctx = context();
        frame(&ctx, &mut e, &mut s, vec![]);
        let output = run(&ctx, &mut e, &mut s, vec![]);
        let (paper, scale) = e.last_paper.unwrap();
        let bounds = egui::Rect::from_min_size(
            paper.min + egui::vec2(30., 40.) * scale,
            egui::vec2(80., 40.) * scale,
        );
        let texture = e
            .sheet_view
            .renders
            .textures
            .values()
            .next()
            .unwrap()
            .as_ref()
            .unwrap()
            .id();
        assert!(output.shapes.iter().any(|s|matches!(&s.shape,egui::Shape::Mesh(mesh) if mesh.texture_id==texture && mesh.calc_bounds()==bounds)));
        output.drop_without_applying_deltas();
        let before = s.revision();
        drag(
            &ctx,
            &mut e,
            &mut s,
            bounds.center(),
            egui::vec2(20., 10.) * scale,
        );
        assert_eq!(s.revision(), before + 1);
        assert!(!e.dirty());
        assert_eq!(e.sheet_view.renders.selected, Some(id));
        let [x, y] = e.draft.as_ref().unwrap().renders[0].position_mm;
        assert!((x - 50.).abs() < 0.01 && (y - 50.).abs() < 0.01, "{x} {y}");
        s.undo(s.revision(), Actor::local(Channel::Ui)).unwrap();
        e.sync(&s).unwrap();
        assert_eq!(e.draft.as_ref().unwrap().renders[0].position_mm, [30., 40.]);
    }

    #[test]
    fn selected_render_inspector_tracks_replacements_edits_and_removal() {
        let (mut e, mut s, id) = sheet();
        let page = e.selected_page().unwrap();
        // Replacement comes from Studio while this same page is already open.
        let mut replacement = e.draft.clone().unwrap();
        replacement.renders[0].name = "Updated studio front".into();
        let change = multicad_core::drawings::prepare(
            &s,
            s.revision(),
            Actor::local(Channel::Ui),
            page.book,
            multicad_core::drawings::PageAction::Replace(replacement),
        )
        .unwrap();
        s.commit(change).unwrap();
        e.open_render(&s, page.book, page.page, id).unwrap();
        assert_eq!(
            e.draft.as_ref().unwrap().renders[0].name,
            "Updated studio front"
        );
        e.invoke(&mut s, DrawingTool::AddPage, Channel::Ui).unwrap();
        e.open_render(&s, page.book, page.page, id).unwrap();
        let ctx = context();
        frame(&ctx, &mut e, &mut s, vec![]);
        let output = run(&ctx, &mut e, &mut s, vec![]);
        let visible = texts(&output);
        assert!(visible.iter().any(|s| s == "Render name"));
        assert!(visible.iter().any(|s| s == "Height · 40.00 mm"));
        let width = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "80" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("render width field");
        output.drop_without_applying_deltas();
        click_at(&ctx, &mut e, &mut s, width);
        frame(&ctx, &mut e, &mut s, vec![egui::Event::Text("100".into())]);
        assert_eq!(e.draft.as_ref().unwrap().renders[0].height_mm(), 50.);
        assert!(!e.navigation_ready());
        assert!(e.open_render(&s, page.book, page.page, id).is_err());
        let revision = s.revision();
        let (paper, scale) = e.last_paper.unwrap();
        drag(
            &ctx,
            &mut e,
            &mut s,
            paper.min + egui::vec2(60., 60.) * scale,
            egui::vec2(-40., -40.) * scale,
        );
        assert_eq!(
            s.revision(),
            revision,
            "Pending sheet edits stay in the draft"
        );
        assert_eq!(e.draft.as_ref().unwrap().renders[0].position_mm, [10., 10.]);
        let output = run(&ctx, &mut e, &mut s, vec![]);
        let remove = controls(&output, "Remove render")[0].1;
        output.drop_without_applying_deltas();
        click_at(&ctx, &mut e, &mut s, remove);
        assert!(e.draft.as_ref().unwrap().renders.is_empty());
        e.invoke(&mut s, DrawingTool::Discard, Channel::Ui).unwrap();
        assert_eq!(e.draft.as_ref().unwrap().renders[0].height_mm(), 40.);
    }
}

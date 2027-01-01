//! Send a full-quality Studio still to a drawing. A step in a walkthrough is
//! frozen even if the user later removes a cover or changes a camera.
use super::*;
use multicad_core::{
    commands::Request,
    document::Mutation,
    drawings::{self, DrawingBook, Page, SheetRender},
    model::RenderSection,
};

#[derive(Default, Clone, Copy)]
struct Destination {
    book: Option<EntityId>,
    page: Option<EntityId>,
    replace: Option<EntityId>,
}
pub(super) struct Pending {
    target: Destination,
    revision: u64,
    name: String,
}
struct Choice {
    id: EntityId,
    name: String,
    children: Vec<Choice>,
}

#[derive(Default)]
pub(super) struct Placement {
    pub(super) open: bool,
    pub(super) pending: Option<Pending>,
    target: Destination,
    revision: Option<u64>,
    books: Vec<Choice>,
    pub(super) compact: bool,
}

fn choose(
    ui: &mut egui::Ui,
    label: &'static str,
    empty: &'static str,
    list: &[Choice],
    id: &mut Option<EntityId>,
) -> bool {
    let before = *id;
    let name = list
        .iter()
        .find(|c| Some(c.id) == *id)
        .map_or(text(empty), |c| c.name.as_str());
    ui.label(text(label));
    egui::ComboBox::from_id_salt(label)
        .width(ui.available_width())
        .selected_text(name)
        .show_ui(ui, |ui| {
            ui.selectable_value(id, None, text(empty));
            for c in list {
                ui.push_id(c.id, |ui| ui.selectable_value(id, Some(c.id), &c.name));
            }
        });
    *id != before
}

impl Placement {
    // Don't decode entire drawing documents, including their images, every frame.
    fn destinations(&mut self, session: &Session) -> Result<(), String> {
        if self.revision == Some(session.revision()) {
            return Ok(());
        }
        let doc = session.document();
        self.books.clear();
        for id in drawings::books(doc) {
            let book = drawings::read(doc, id).map_err(|e| e.to_string())?;
            self.books.push(Choice {
                id,
                name: doc.get(id).unwrap().name.clone(),
                children: book
                    .pages
                    .into_iter()
                    .map(|p| Choice {
                        id: p.id,
                        name: format!("{}  {}", p.number, p.info.title),
                        children: p
                            .renders
                            .into_iter()
                            .map(|r| Choice {
                                id: r.id,
                                name: r.name,
                                children: vec![],
                            })
                            .collect(),
                    })
                    .collect(),
            });
        }
        if !self.books.iter().any(|b| Some(b.id) == self.target.book) {
            self.target = Destination {
                book: self.books.first().map(|b| b.id),
                ..Default::default()
            };
        }
        self.revision = Some(session.revision());
        Ok(())
    }

    fn destination_controls(&mut self, ui: &mut egui::Ui) {
        let t = &mut self.target;
        if !self.books.is_empty() && choose(ui, "Drawing", "New drawing", &self.books, &mut t.book)
        {
            t.page = None;
            t.replace = None;
        }
        let Some(book) = self.books.iter().find(|b| Some(b.id) == t.book) else {
            ui.small(text("Create a drawing with a new sheet."));
            return;
        };
        if !book.children.iter().any(|p| Some(p.id) == t.page) {
            t.page = None;
        }
        if choose(ui, "Sheet", "New sheet", &book.children, &mut t.page) {
            t.replace = None;
        }
        let Some(page) = book.children.iter().find(|p| Some(p.id) == t.page) else {
            t.replace = None;
            return;
        };
        if !page.children.iter().any(|r| Some(r.id) == t.replace) {
            t.replace = None;
        }
        if !page.children.is_empty() {
            choose(
                ui,
                "Placement",
                "Add another render",
                &page.children,
                &mut t.replace,
            );
        }
    }
}

impl Studio {
    pub(super) fn sheet_controls(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        scene: Option<&Scene>,
    ) -> Result<(), String> {
        let session = &project.session;
        self.sheet.destinations(session)?;
        self.sheet.destination_controls(ui);
        self.section_controls(ui, scene);
        self.part_controls(ui, session.document(), scene);
        ui.checkbox(&mut self.sheet.compact, text("Compact image · 960 × 540"))
            .on_hover_text(text(
                "Use smaller snapshots for longer walkthroughs. Full size is 1920 × 1080.",
            ));
        let copy = self.dirty() || self.selected.is_none();
        let label = match (copy, self.sheet.target.replace.is_some()) {
            (true, false) => "Save new scene and place",
            (true, true) => "Save new scene and replace",
            (false, false) => "Insert render",
            (false, true) => "Replace render",
        };
        let ready = scene.is_some_and(|s| !s.instances().is_empty())
            && self.draft.is_none()
            && project.drawings.navigation_ready();
        if controls::inspector_action(ui, text(label), ready).clicked() {
            self.sheet.pending = Some(Pending {
                target: self.sheet.target,
                revision: session.revision(),
                name: self.name.clone(),
            });
            self.request_png = true;
        }
        ui.small(text("The PDF keeps this snapshot until you replace it."));
        Ok(())
    }

    fn section_controls(&mut self, ui: &mut egui::Ui, scene: Option<&Scene>) {
        let Some([a, b]) = scene.and_then(Scene::world_bounds) else {
            return;
        };
        let section = &mut self.config.studio.section;
        let mut active = section.is_some();
        if ui.checkbox(&mut active, text("Cutaway")).changed() {
            *section = active.then_some(RenderSection {
                axis: 2,
                position_mm: a[2].midpoint(b[2]),
                keep_positive: false,
            });
        }
        let Some(cut) = section else { return };
        ui.horizontal_wrapped(|ui| {
            for (axis, name) in [(0, "X"), (1, "Y"), (2, "Z")] {
                if ui.selectable_value(&mut cut.axis, axis, name).changed() {
                    let i = usize::from(axis);
                    cut.position_mm = a[i].midpoint(b[i]);
                }
            }
            if ui.button(text("Reverse side")).clicked() {
                cut.keep_positive = !cut.keep_positive;
            }
        });
        let i = usize::from(cut.axis);
        ui.add(
            egui::Slider::new(&mut cut.position_mm, a[i]..=b[i])
                .suffix(" mm")
                .clamping(egui::SliderClamping::Edits),
        );
    }

    pub(super) fn place_snapshot(
        &mut self,
        p: &mut Project,
        pending: Pending,
        image: &egui::ColorImage,
    ) -> Result<(), String> {
        let session = &mut p.session;
        if session.revision() != pending.revision
            || pending.name != self.name
            || !p.drawings.navigation_ready()
            || self.draft.is_some()
        {
            return Err("The drawing or scene changed. Place the render again.".into());
        }
        let png = crate::preview_capture::encode_png(image)?;
        let target = pending.target;
        let doc = session.document();
        let mut book = target
            .book
            .map(|id| drawings::read(doc, id))
            .transpose()
            .map_err(|e| e.to_string())?
            .unwrap_or_default();
        let mut edits = Vec::new();
        // Keep the original camera when producing a second walkthrough step.
        // Commit both the camera copy and the page as one undoable edit.
        let saved = if self.dirty() || self.selected.is_none() {
            let mut name = self.name.trim().to_owned();
            if name.is_empty() || model::render_scenes(doc).any(|s| s.name == name) {
                name = tools::camera_name(doc);
            }
            let (id, scene) = model::prepare_render_scene(
                session,
                pending.revision,
                Actor::local(Channel::Ui),
                None,
                &name,
                &self.config,
            )
            .map_err(|e| e.to_string())?;
            edits.push(Mutation::Insert(
                scene
                    .document()
                    .get(id)
                    .ok_or("Missing render scene")?
                    .clone(),
            ));
            (id, name)
        } else {
            (self.selected.ok_or("Missing camera")?, self.name.clone())
        };
        let (page, render) = insert(&mut book, target, &saved.1, &png)?;
        let id = if let Some(id) = target.book {
            edits.extend(drawings::replace_edits(doc, id, &book).map_err(|e| e.to_string())?);
            id
        } else {
            let entity = book.entity(&saved.1).map_err(|e| e.to_string())?;
            let id = entity.id;
            edits.push(Mutation::Insert(entity));
            id
        };
        let edit = session
            .prepare(Request {
                expected_revision: pending.revision,
                actor: Actor::local(Channel::Ui),
                label: "Place render on sheet".into(),
                edits,
            })
            .map_err(|e| e.to_string())?;
        session.commit(edit).map_err(|e| e.to_string())?;
        p.editor.reload(session);
        self.select(session.document(), saved.0)?;
        self.sheet.target = Destination {
            book: Some(id),
            ..Default::default()
        };
        self.sheet.open = false;
        p.drawings.open_render(session, id, page, render)
    }
}

fn insert(
    book: &mut DrawingBook,
    target: Destination,
    name: &str,
    png: &[u8],
) -> Result<(EntityId, EntityId), String> {
    let index = if let Some(id) = target.page {
        book.pages
            .iter()
            .position(|p| p.id == id)
            .ok_or("Sheet no longer exists")?
    } else {
        let mut page = Page::new(drawings::next_number(book));
        if let Some(last) = book.pages.last() {
            page.settings = last.settings.clone();
        }
        page.info.title = name.into();
        book.pages.push(page);
        book.pages.len() - 1
    };
    let total = book.pages.len();
    let page = &mut book.pages[index];
    let mut image = SheetRender::new(name.into(), [0.; 2], 1., png).map_err(|e| e.to_string())?;
    if let Some(id) = target.replace {
        let old = page
            .renders
            .iter_mut()
            .find(|r| r.id == id)
            .ok_or("Render no longer exists")?;
        let available =
            page.settings.dimensions()[1] - page.settings.margin_mm - old.position_mm[1];
        old.width_mm = old.width_mm.min(available / image.height_mm());
        old.image = image.image;
        return Ok((page.id, id));
    }
    let layout = drawings::layout_page(page, index, total).map_err(|e| e.to_string())?;
    let [x, y, right, bottom] = layout.printable_mm;
    let bottom = drawings::title_block_rect(&layout).map_or(bottom, |rect| rect[1]);
    let ratio = image.height_mm();
    let mut width = (right - x - 4.).min((bottom - y - 4.) / ratio);
    if width < 1. {
        return Err("Use a larger sheet for the render.".into());
    }
    if !page.views.is_empty() || !page.renders.is_empty() {
        width *= 0.45;
    }
    image.width_mm = width;
    image.position_mm = if page.views.is_empty() && page.renders.is_empty() {
        [
            (x + right - width) * 0.5,
            (y + bottom - image.height_mm()) * 0.5,
        ]
    } else {
        [
            if page.renders.len() % 2 == 1 {
                right - 2. - width
            } else {
                x + 2.
            },
            if page.renders.len() % 4 >= 2 {
                bottom - 2. - image.height_mm()
            } else {
                y + 2.
            },
        ]
    };
    let id = image.id;
    page.renders.push(image);
    Ok((page.id, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn replacing_an_illustration_preserves_placement_and_other_steps() {
        let png = |color| {
            crate::preview_capture::encode_png(&egui::ColorImage::filled([64, 36], color)).unwrap()
        };
        let mut book = DrawingBook::default();
        let (page, render) = insert(
            &mut book,
            Destination::default(),
            "Housing",
            &png(egui::Color32::BLUE),
        )
        .unwrap();
        let mut dest = Destination {
            page: Some(page),
            ..Default::default()
        };
        insert(&mut book, dest, "Inner parts", &png(egui::Color32::RED)).unwrap();
        insert(
            &mut book,
            Destination::default(),
            "Next step",
            &png(egui::Color32::YELLOW),
        )
        .unwrap();
        let before = book.clone();
        dest.replace = Some(render);
        assert_eq!(
            insert(&mut book, dest, "Another angle", &png(egui::Color32::GREEN)).unwrap(),
            (page, render)
        );
        let next = &book.pages[0].renders[0];
        let first = &before.pages[0].renders[0];
        assert_eq!(first.rect_mm(), next.rect_mm());
        assert_eq!(next.name, "Housing");
        assert_ne!(first.image.hash, next.image.hash);
        assert_eq!(book.pages[0].renders[1..], before.pages[0].renders[1..]);
        assert_eq!(book.pages[1], before.pages[1]);
        book.validate().unwrap();
        dest.replace = Some(EntityId::new());
        assert!(insert(&mut book, dest, "Gone", &png(egui::Color32::GREEN)).is_err());
    }
}

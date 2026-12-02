//! CAD-436: the first correct front view takes New drawing, Add view and one
//! click on the sheet, through the full application and its ribbon.
use super::ui_harness::Harness;
use super::*;
use crate::drawings::guided_tests::{box_factory, boxed_document};

#[test]
fn first_front_view_takes_new_drawing_add_view_and_one_sheet_click() {
    // A 120 × 40 × 60 mm block: its front view is 120 wide and 60 high.
    let (document, parts, boxes) = boxed_document(&[[120., 40., 60.]]);
    let mut h = Harness::new(document);
    h.app.set_drawing_backends(box_factory(boxes));
    h.app
        .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
        .unwrap();
    h.frame(vec![]);
    let start = h.revision();
    // 1. New drawing, the one action on the empty sheet area.
    h.click_label("New drawing");
    assert_eq!(h.revision(), start + 1);
    // 2. Add view in the ribbon.
    h.click_label("Add view");
    h.until("the fitted front view", |app| {
        app.current()
            .drawings
            .next_step_hint()
            .is_some_and(|hint| hint.starts_with("Click the sheet to place the front view"))
    });
    assert_eq!(h.revision(), start + 1, "Nothing applied before the click");
    // 3. One click on the sheet.
    let at = h.app.current().drawings.sheet_point([110., 85.]).unwrap();
    h.click_at(at);
    h.until("the applied front view", |app| {
        !app.current().drawings.view_placement_active()
    });
    assert_eq!(
        h.revision(),
        start + 2,
        "One edit for the page, one for the view"
    );
    let document = h.app.current().session.document();
    let book = multicad_core::drawings::books(document).next().unwrap();
    let page = &multicad_core::drawings::read(document, book).unwrap().pages[0];
    assert_eq!(page.views.len(), 1);
    let view = &page.views[0];
    assert_eq!((view.frame.u, view.frame.v), ([1., 0., 0.], [0., 0., 1.]));
    assert_eq!(
        view.source,
        multicad_core::drawings::ViewSource::Model { entities: parts }
    );
    // Centered on the block: x 60, z 30 are the front view's center.
    assert_eq!(view.frame.origin_mm, [60., 0., 30.]);
    // The largest standard scale that fits A4 beside the title block.
    assert_eq!(multicad_core::drawings::scale_text(view.scale), "2:1");
    // Placed where clicked, nudged so the 240 × 120 mm view stays printable.
    let layout = multicad_core::drawings::layout_page(page, 1, 1).unwrap();
    let [x0, y0, x1, y1] = layout.printable_mm;
    let [x, y] = view.position_mm;
    assert!(x - 120. >= x0 - 1e-6 && x + 120. <= x1 + 1e-6, "{x}");
    assert!(y - 60. >= y0 - 1e-6 && y + 60. <= y1 + 1e-6, "{y}");
    assert!(
        (y - 85.).abs() < 0.5,
        "Kept the clicked height where it fits"
    );
    assert!(!h.app.current().drawings.dirty());
}

#[test]
fn sheet_settings_edit_new_and_saved_pages_with_a_reachable_apply() {
    use multicad_core::drawings::{self, Orientation, PaperSize, Projection, Scale};
    use multicad_core::project_file;

    let bytes = include_bytes!("../../../../examples/front-panel.tcd");
    let fixture = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
        for saved in [false, true] {
            let source = if saved {
                fixture.document.clone()
            } else {
                Document::new("Drawing settings").unwrap()
            };
            let mut h = Harness::with_size(source, size);
            h.app.current_mut().resources = if saved {
                fixture.resources.clone()
            } else {
                Default::default()
            };
            h.app
                .invoke(Command::Mode(Mode::Drawings), &[], Channel::Ui)
                .unwrap();
            let narrow = size.x == 1024.;
            if narrow {
                h.ctx.data_mut(|data| {
                    data.insert_persisted(
                        egui::Id::new("drawing-inspector"),
                        egui::PanelState {
                            outer_rect: egui::Rect::from_min_max(
                                egui::pos2(size.x - 180., 0.),
                                size.to_pos2(),
                            ),
                        },
                    )
                });
            }
            h.frame(vec![]);
            if !saved {
                h.click_label("New drawing");
            } else {
                h.click_label("FP-101 · Front panel: assembled views");
            }
            h.frame(vec![]);
            let page_ref = h.app.current().drawings.selected_page().unwrap();
            let before = drawings::read(h.app.current().session.document(), page_ref.book)
                .unwrap()
                .pages
                .into_iter()
                .find(|p| p.id == page_ref.page)
                .unwrap();
            assert_eq!(
                before.settings.paper,
                if saved { PaperSize::A3 } else { PaperSize::A4 }
            );
            if saved {
                assert_eq!(before.number, "FP-101");
            }
            let revision = h.revision();

            for label in ["Paper size", "Orientation", "Projection"] {
                assert!(sheet_widget(&mut h, label, false).2);
            }
            for (label, value) in [
                ("Paper size", "A2"),
                ("Orientation", "Portrait"),
                ("Projection", "Third angle"),
            ] {
                let control = sheet_widget(&mut h, label, false).1;
                h.click_at(control.center());
                h.click_label(value);
            }
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text == "A2 · 420 × 594 mm · Portrait")
            );
            let paper = sheet_widget(&mut h, "Paper size", false).1;
            h.click_at(paper.center());
            h.click_label("Custom");
            let custom_width = if saved { "440" } else { "240" };
            let custom_height = if saved { "625" } else { "340" };
            for (label, value) in [
                ("Custom width", custom_width),
                ("Custom height", custom_height),
                ("Paper length", "2"),
                ("Model length", "3"),
            ] {
                let (_, rect, _) = sheet_widget(&mut h, label, false);
                let out = h.render(vec![]);
                assert!(out.shapes.iter().any(|paint| matches!(&paint.shape, egui::Shape::Text(text) if text.galley.text() == "mm" && rect.contains_rect(text.visual_bounding_rect()) && paint.clip_rect.expand(1.).contains_rect(text.visual_bounding_rect()))), "{label} unit at {size:?}");
                out.drop_without_applying_deltas();
                h.type_into_field(label, value);
            }
            let paper = sheet_widget(&mut h, "Paper size", false).1;
            h.click_at(paper.center());
            h.click_label("Custom");
            assert!(
                h.texts().iter().any(|text| text
                    == &format!("Custom · {custom_width} × {custom_height} mm · Portrait"))
            );

            sheet_widget(&mut h, "Printable margin", false);
            h.type_into_field("Printable margin", "230");
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.contains("or less for this paper"))
            );
            let apply = if narrow { "Apply" } else { "Apply page" };
            let discard = if narrow { "Discard" } else { "Discard edits" };
            let (_, apply_rect, enabled) = sheet_widget(&mut h, apply, true);
            assert!(!enabled);
            let (_, discard_rect, enabled) = sheet_widget(&mut h, discard, true);
            assert!(enabled);
            h.click_at(apply_rect.center());
            assert_eq!(h.revision(), revision);
            h.type_into_field("Printable margin", "12");

            let (_, page_number, _) = sheet_widget(&mut h, "Page number", false);
            h.click_at(page_number.center());
            for pressed in [true, false] {
                h.frame(vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::SHIFT,
                }]);
            }
            let (help_id, help_rect, _) = sheet_widget(&mut h, "Drawing information help", true);
            let out = h.render(vec![]);
            assert_eq!(
                out.platform_output.accesskit_update.as_ref().unwrap().focus,
                help_id
            );
            out.drop_without_applying_deltas();
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.starts_with("Saved text wraps in the title block"))
            );
            h.key(egui::Key::Escape);
            h.click_at(help_rect.center());
            h.frame(vec![]);
            assert!(
                h.texts()
                    .iter()
                    .any(|text| text.starts_with("Saved text wraps in the title block"))
            );
            h.key(egui::Key::Escape);
            sheet_widget(&mut h, "Title", false);
            h.type_into_field("Title", "Updated panel drawing");
            assert_eq!(h.revision(), revision);
            assert_eq!(sheet_widget(&mut h, apply, true).1, apply_rect);
            assert_eq!(sheet_widget(&mut h, discard, true).1, discard_rect);
            assert!(sheet_widget(&mut h, apply, true).2);
            let out = h.render(vec![]);
            assert!(out.shapes.iter().any(|paint| matches!(&paint.shape, egui::Shape::Text(text) if text.galley.text().contains("one undoable edit") && paint.clip_rect.expand(1.).contains_rect(text.visual_bounding_rect()))), "the Apply consequence is legible at {size:?}");
            out.drop_without_applying_deltas();
            h.click_at(apply_rect.center());
            assert_eq!(h.revision(), revision + 1);

            let project = &h.app.current();
            let document = project.session.document();
            let saved_page = drawings::read(document, page_ref.book)
                .unwrap()
                .pages
                .into_iter()
                .find(|p| p.id == page_ref.page)
                .unwrap();
            assert_eq!(
                saved_page.settings.paper,
                PaperSize::Custom {
                    width_mm: custom_width.parse().unwrap(),
                    height_mm: custom_height.parse().unwrap()
                }
            );
            assert_eq!(saved_page.settings.orientation, Orientation::Portrait);
            assert_eq!(saved_page.settings.projection, Projection::ThirdAngle);
            assert_eq!(
                saved_page.settings.scale,
                Scale {
                    numerator: 2,
                    denominator: 3
                }
            );
            assert_eq!(saved_page.settings.margin_mm, 12.);
            assert_eq!(saved_page.info.title, "Updated panel drawing");
            assert_eq!(saved_page.views, before.views);
            assert_eq!(saved_page.info.author, before.info.author);
            let mut buffer = Vec::new();
            project_file::write(
                &project_file::ProjectFile {
                    document: document.clone(),
                    resources: project.resources.clone(),
                    recovery: None,
                },
                &mut buffer,
                Default::default(),
            )
            .unwrap();
            let reopened = project_file::read(
                &mut buffer.as_slice(),
                Default::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap();
            assert!(
                drawings::read(&reopened.project.document, page_ref.book)
                    .unwrap()
                    .pages
                    .contains(&saved_page)
            );
        }
    }
}

fn sheet_widget(
    h: &mut Harness,
    name: &str,
    action: bool,
) -> (egui::accesskit::NodeId, egui::Rect, bool) {
    let role = egui::accesskit::Role::Label;
    for _ in 0..16 {
        let out = h.render(vec![]);
        let inspector = egui::PanelState::load(&h.ctx, egui::Id::new("drawing-inspector"))
            .unwrap()
            .outer_rect;
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let caption = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == role && n.value() == Some(name))
            .map(|(id, _)| id);
        let widget = update.nodes.iter().find_map(|(id, n)| {
            let b = n.bounds()?;
            let rect = egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            );
            (rect.center().x > inspector.left()
                && if action {
                    n.label() == Some(name)
                } else {
                    caption.is_some_and(|id| n.labelled_by().contains(id))
                })
            .then_some((*id, rect, !n.is_disabled()))
        });
        out.drop_without_applying_deltas();
        let mut body = inspector.shrink(2.);
        if h.app.current().drawings.dirty() && !action {
            body.max.y -= 90.;
        }
        if let Some(widget) = widget
            && body.contains_rect(widget.1)
        {
            return widget;
        }
        let amount = if widget.is_some_and(|(_, rect, _)| rect.top() < body.top()) {
            90.
        } else {
            -90.
        };
        h.frame(vec![
            egui::Event::PointerMoved(body.center()),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., amount),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..5 {
            h.frame(vec![]);
        }
    }
    panic!("{name} never became reachable in the sheet inspector")
}

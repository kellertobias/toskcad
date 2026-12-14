//! CAD-154: the ribbon panel must contain every tool tile label, group
//! caption and pinned session action, at the reviewed 1360 × 860 window and
//! on resize, so no content panel paints over them.
use super::*;

#[test]
fn mirror_moves_to_transform_and_previews_from_the_ribbon() {
    use super::ui_harness::Harness;
    use multicad_core::model::{self, PrimitiveParameters, PrimitiveRequest};

    let mut session = Session::new(Document::new("Mirror ribbon").unwrap()).unwrap();
    let stock = PrimitiveRequest::new(
        "Mirror test block",
        PrimitiveParameters::Box {
            size: [30., 20., 10.].map(model::length),
            frame: Default::default(),
        },
    );
    let prepared = model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &stock)
        .unwrap()
        .prepared;
    session.commit(prepared).unwrap();
    let document = session.document().clone();
    let mut h = Harness::new(document.clone());
    h.click_label("Mirror test block");
    h.click_label("Pattern options");
    let patterns = h.texts();
    assert!(patterns.iter().any(|text| text == "Linear pattern"));
    assert!(patterns.iter().any(|text| text == "Circular pattern"));
    assert!(!patterns.iter().any(|text| text == "Mirror"));
    h.key(egui::Key::Escape);

    h.click_label("Move / Copy options");
    h.click_label("Mirror");
    assert!(h.texts().iter().any(|text| text == "Mirror plane"));
    h.until("the checked native Mirror preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
            || project.sketch.model_for_tests().error().is_some()
    });
    let project = h.app.current();
    let controller = project.sketch.model_for_tests();
    assert!(
        project
            .sketch
            .model_can_apply(&project.session, &project.resources),
        "native Mirror preview failed: {:?}",
        controller.error()
    );
    let preview = controller
        .display_scene(&project.session, &project.resources)
        .unwrap();
    assert_eq!(
        preview.native_instance_bounds(stock.body),
        Some([[0., 0., -10.], [30., 20., 0.]])
    );
    assert_eq!(project.session.document(), &document);
    assert_eq!(project.session.revision(), 0);
}

struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Ok(())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
struct Painted {
    text: String,
    rect: egui::Rect,
    clip: egui::Rect,
    lines: usize,
}
struct Frame {
    ribbon: egui::Rect,
    texts: Vec<Painted>,
}
fn frame(app: &mut Application, ctx: &egui::Context, size: egui::Vec2) -> Frame {
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        },
        |ui| app.show(ui),
    );
    output.textures_delta.clear();
    let panel = match (app.mode, app.tab) {
        // The studio has only the global header. Reading "ribbon" here
        // would return the panel left by the preceding workspace.
        (Mode::Render, _) => "header",
        (Mode::Export, _) => "project-export-ribbon",
        (Mode::Parameters, project::PARAMETERS_TAB) => "project-parameter-ribbon",
        (Mode::Parameters, project::MATERIALS_TAB) => "project-material-ribbon",
        _ => "ribbon",
    };
    let ribbon = egui::PanelState::load(ctx, egui::Id::new(panel))
        .expect("ribbon panel")
        .outer_rect;
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if !text.galley.text().trim().is_empty() => Some(Painted {
                text: text.galley.text().replace('\n', " "),
                rect: egui::Rect::from_min_size(text.pos, text.galley.size()),
                clip: shape.clip_rect,
                lines: text.galley.rows.len(),
            }),
            _ => None,
        })
        .collect();
    output.drop_without_applying_deltas();
    Frame { ribbon, texts }
}
/// Every (mode, tab, sketch editing) combination the user can reach.
fn surfaces(app: &Application) -> Vec<(Mode, usize, bool)> {
    let mut all = vec![];
    for workspace in &app.registry.workspaces {
        if workspace.mode == Mode::Parameters {
            continue;
        }
        for (index, tab) in workspace.tabs.iter().enumerate() {
            for editing in [false, true] {
                if workspace.mode != Mode::Sketch && editing {
                    continue;
                }
                if tab.requires_active_sketch && !editing {
                    continue;
                }
                all.push((workspace.mode, index, editing));
            }
        }
    }
    all
}
fn check(size: egui::Vec2, pixels_per_point: f32) {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(pixels_per_point);
    let catalog: std::collections::BTreeSet<String> = app
        .registry
        .workspaces
        .iter()
        .flat_map(|w| w.tabs.iter().flat_map(|t| t.tools.iter()))
        .filter_map(|id| app.registry.tool(id).map(|tool| tool.label.to_string()))
        .chain(["Add Primitive", "Boolean", "Pattern", "Rectangle", "Circle"].map(String::from))
        .collect();
    for (mode, tab, editing) in surfaces(&app) {
        app.mode = mode;
        app.tab = tab;
        app.current_mut().sketch.editing = editing;
        frame(&mut app, &ctx, size);
        let painted = frame(&mut app, &ctx, size);
        let ribbon = painted.ribbon;
        let tab_spec = &app.registry.workspace(mode).tabs[tab];
        let place = format!(
            "{} / {} (editing {editing}) at {size:?} × {pixels_per_point}",
            mode.title(),
            app.registry.workspace(mode).tabs[tab].title
        );
        if mode == Mode::Render {
            assert!(!tab_spec.uses_tool_strip(mode));
            let guidance = painted
                .texts
                .iter()
                .find(|t| t.text == "Open or create a model with visible parts to start rendering.")
                .unwrap_or_else(|| panic!("{place}: missing empty studio guidance"));
            assert!(
                (guidance.clip.min.y - ribbon.max.y).abs() <= 0.5,
                "{place}: studio content must start directly below the header"
            );
            assert!(
                guidance.clip.contains_rect(guidance.rect),
                "{place}: clipped guidance"
            );
            assert!(
                !painted.texts.iter().any(|t| t.text == tab_spec.title),
                "{place}: unexpected Scene ribbon"
            );
            continue;
        }
        // Tool tile labels: painted inside the ribbon's clip, below the tab strip.
        let tiles: Vec<&Painted> = painted
            .texts
            .iter()
            .filter(|t| {
                t.clip.max.y <= ribbon.max.y + 0.5
                    && t.clip.min.y >= ribbon.min.y - 0.5
                    && t.rect.min.y > ribbon.min.y + if mode == Mode::Export { 0. } else { 40. }
                    && catalog.contains(&t.text)
            })
            .collect();
        for tile in &tiles {
            assert!(
                tile.lines <= 2,
                "{place}: {} wraps to {} lines",
                tile.text,
                tile.lines
            );
            let visible = tile.rect.intersect(tile.clip);
            // Horizontally a tile may scroll out of view; vertically it must
            // always be complete with bottom padding inside the ribbon.
            if visible.width() > 0. {
                assert!(
                    tile.rect.max.y + 4. <= ribbon.max.y && tile.rect.max.y <= tile.clip.max.y,
                    "{place}: {} label {:?} crosses ribbon bottom {}",
                    tile.text,
                    tile.rect,
                    ribbon.max.y
                );
            }
        }
        // All tile labels, including pinned Finish sketch / Abort, share one top.
        if let Some(first) = tiles.first() {
            for tile in &tiles {
                assert!(
                    (tile.rect.min.y - first.rect.min.y).abs() < 0.5,
                    "{place}: {} at {} vs {} at {}",
                    tile.text,
                    tile.rect.min.y,
                    first.text,
                    first.rect.min.y
                );
            }
        }
        // No content panel draws into the ribbon band.
        for text in &painted.texts {
            if text.clip.min.y >= ribbon.max.y - 0.5 || text.clip.max.y <= ribbon.min.y + 0.5 {
                continue;
            }
            if text.clip.min.y < 0.5 && text.clip.max.y >= size.y - 0.5 {
                continue; // full-screen overlays such as the view cube
            }
            assert!(
                text.clip.max.y <= ribbon.max.y + 0.5,
                "{place}: {:?} clip {:?} overlaps ribbon {:?}",
                text.text,
                text.clip,
                ribbon
            );
        }
        if mode == Mode::Model && tab == 0 {
            for caption in ["Create", "Modify", "Transform"] {
                let shown = painted
                    .texts
                    .iter()
                    .find(|t| t.text == caption && t.clip.max.y <= ribbon.max.y + 0.5)
                    .unwrap_or_else(|| panic!("{place}: {caption} caption missing"));
                if shown.rect.intersect(shown.clip).width() > 0. {
                    assert!(shown.rect.max.y <= ribbon.max.y, "{place}: {caption}");
                }
            }
        }
        if tab_spec.uses_tool_strip(mode) {
            assert!(
                !tiles.is_empty() || mode == Mode::Sketch,
                "{place}: no tiles"
            );
        } else {
            assert!(tiles.is_empty(), "{place}: unexpected tools");
            assert!(
                ribbon.height() <= RIBBON_TAB_STRIP + RIBBON_BOTTOM_PAD + 0.5,
                "{place}: unused tool strip"
            );
            assert!(
                painted
                    .texts
                    .iter()
                    .any(|label| label.text == tab_spec.title && ribbon.contains_rect(label.rect)),
                "{place}: tab title missing from the ribbon"
            );
        }
    }
}
#[test]
fn ribbon_labels_fit_inside_the_ribbon_at_the_reviewed_window() {
    check(egui::vec2(1360., 860.), 1.);
}
#[test]
fn ribbon_labels_fit_inside_the_ribbon_on_resize_and_retina_scaling() {
    for size in [
        egui::vec2(900., 640.),
        egui::vec2(1024., 600.),
        egui::vec2(1920., 1080.),
    ] {
        check(size, 1.);
    }
    check(egui::vec2(1360., 860.), 2.);
}
#[test]
fn reviewed_model_ribbon_ends_below_two_line_labels_and_captions() {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    app.mode = Mode::Model;
    let ctx = egui::Context::default();
    let size = egui::vec2(1360., 860.);
    frame(&mut app, &ctx, size);
    let painted = frame(&mut app, &ctx, size);
    let find = |label: &str| {
        painted
            .texts
            .iter()
            .find(|t| t.text == label && t.clip.max.y <= painted.ribbon.max.y + 0.5)
            .unwrap_or_else(|| panic!("{label} missing"))
    };
    let treatment = find("Fillet / Chamfer");
    assert_eq!(treatment.lines, 2, "representative two-line label");
    let caption = find("Modify");
    assert!(treatment.rect.max.y < caption.rect.min.y);
    assert!(caption.rect.max.y < painted.ribbon.max.y);
    let content = painted
        .texts
        .iter()
        .find(|t| t.text == "Choose Sketch, or open a sketch from the document.")
        .expect("content guidance");
    assert!(content.clip.min.y >= painted.ribbon.max.y);
}

#[test]
fn compact_ribbon_uses_only_its_tool_and_caption_rows() {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    let ctx = egui::Context::default();
    let size = egui::vec2(1024., 600.);
    app.mode = Mode::Model;
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Mechanical")
        .unwrap();
    frame(&mut app, &ctx, size);
    let mechanical = frame(&mut app, &ctx, size);
    assert!(
        mechanical.ribbon.height() <= 132.,
        "{:?}",
        mechanical.ribbon
    );
    app.tab = 0;
    frame(&mut app, &ctx, size);
    let common = frame(&mut app, &ctx, size);
    assert!(common.ribbon.height() <= 132., "{:?}", common.ribbon);
    assert!((common.ribbon.height() - mechanical.ribbon.height()).abs() < 0.5);
    assert!(
        !common
            .texts
            .iter()
            .any(|text| text.text == "Transfer features")
    );
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Relations")
        .unwrap();
    let relations = frame(&mut app, &ctx, size);
    assert!(relations.texts.iter().any(|text| {
        text.text == "Transfer features" && text.clip.expand(0.5).contains_rect(text.rect)
    }));
    app.mode = Mode::Sketch;
    app.tab = 0;
    frame(&mut app, &ctx, size);
    let inactive_sketch = frame(&mut app, &ctx, size);
    assert!(
        inactive_sketch.ribbon.height() <= 70.,
        "{:?}",
        inactive_sketch.ribbon
    );
}

#[test]
fn german_common_ribbon_keeps_primitives_whole_and_opens_sweep() {
    use super::ui_harness::Harness;
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let document = Document::new("German Model tools").unwrap();
        let mut h = Harness::with_size(document.clone(), size);
        h.app
            .set_system_language(crate::localization::Language::German);
        let output = h.render(vec![]);
        for (caption, maximum_rows) in [("Grundkörper", 1), ("Profil am Pfad", 2)] {
            let (text, clip) = output
                .shapes
                .iter()
                .find_map(|clipped| match &clipped.shape {
                    egui::Shape::Text(text) if text.galley.text() == caption => {
                        Some((text, clipped.clip_rect))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing {caption} at {size:?}"));
            assert!(!text.galley.elided, "{caption} at {size:?}");
            assert!(
                text.galley.rows.len() <= maximum_rows,
                "{caption} at {size:?}"
            );
            assert!(clip.contains_rect(text.visual_bounding_rect()));
        }
        output.drop_without_applying_deltas();
        h.click_label("Optionen für Grundkörper");
        assert!(h.texts().iter().any(|label| label == "Quader"));
        h.key(egui::Key::Escape);
        h.click_label("Profil am Pfad");
        assert_eq!(h.app.current().sketch.model_label(), "Sweep");
        h.key(egui::Key::Escape);
        assert!(!h.app.current().sketch.model_active());
        assert_eq!(h.app.current().session.document(), &document);
    }
}

#[test]
fn project_tool_ribbons_keep_the_same_height_when_switching_tabs() {
    let mut app = Application::new(Box::new(Storage)).unwrap();
    app.pending_files.clear();
    let ctx = egui::Context::default();
    for size in [egui::vec2(1360., 860.), egui::vec2(900., 640.)] {
        let mut bounds = None;
        for tab in [
            project::PARAMETERS_TAB,
            project::MATERIALS_TAB,
            project::PROJECT_EXPORT_TAB,
        ] {
            app.select_project_tab(tab);
            frame(&mut app, &ctx, size);
            let ribbon = frame(&mut app, &ctx, size).ribbon;
            let actual = (ribbon.min.y, ribbon.max.y);
            assert_eq!(*bounds.get_or_insert(actual), actual, "{tab} at {size:?}");
        }
    }
}

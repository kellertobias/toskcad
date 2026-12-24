use super::*;
use multicad_core::{document::Document, project_file::ProjectResources};
use std::time::{Duration, Instant};
#[allow(dead_code)]
#[path = "../../../../multicad-app/examples/shared_materials_review.rs"]
pub(super) mod shared_fixture;

#[test]
fn hex_color_editor_keeps_the_last_valid_rgb_while_typing_a_partial_value() {
    let mut picker = ColorPickerHarness::new(egui::vec2(320., 430.));
    let output = picker.frame(vec![]);
    let (_, swatch) = color_control(&output, egui::accesskit::Role::ColorWell, "Choose color");
    let (hex, input) = color_control(&output, egui::accesskit::Role::TextInput, "Hex color");
    assert_eq!(hex.value(), Some("#0C2238"));
    assert!(
        (swatch.height() - input.height()).abs() <= 1.,
        "swatch and text edit should share a height: {swatch:?}, {input:?}"
    );
    assert!((swatch.center().y - input.center().y).abs() <= 1.);
    assert!(swatch.right() <= input.left());
    assert!(picker.screen.contains_rect(input));
    assert!(!output.shapes.iter().any(|entry| matches!(
        &entry.shape,
        egui::Shape::Text(text) if ["RGB", "Hex", "Hex color"].contains(&text.galley.text())
    )));
    output.drop_without_applying_deltas();

    picker.click(input.center());
    assert!(picker.ctx.text_edit_focused());
    for (draft, expected) in [
        ("#336699", [51, 102, 153]),
        ("#33", [51, 102, 153]),
        ("#xyzxyz", [51, 102, 153]),
        ("+23456", [51, 102, 153]),
    ] {
        picker.replace_text(draft);
        assert_eq!(picker.rgb, expected, "draft {draft}");
        let output = picker.frame(vec![]);
        let (hex, _) = color_control(&output, egui::accesskit::Role::TextInput, "Hex color");
        assert_eq!(hex.value(), Some(draft));
        output.drop_without_applying_deltas();
    }
    picker.click(picker.screen.right_bottom() - egui::vec2(4., 4.));
    let output = picker.frame(vec![]);
    let (hex, _) = color_control(&output, egui::accesskit::Role::TextInput, "Hex color");
    assert_eq!(hex.value(), Some("#336699"));
    output.drop_without_applying_deltas();
    assert_eq!(picker.rgb, [51, 102, 153]);
}

#[test]
fn color_picker_popup_aligns_its_columns_and_updates_rgb_from_the_gradients() {
    use egui::accesskit::Role;

    for width in [320., 560.] {
        let mut picker = ColorPickerHarness::new(egui::vec2(width, 430.));
        let output = picker.frame(vec![]);
        let (_, swatch) = color_control(&output, Role::ColorWell, "Choose color");
        output.drop_without_applying_deltas();
        picker.click(swatch.center());
        // A newly opened popup gets a sizing pass before its final paint.
        picker.frame(vec![]).drop_without_applying_deltas();
        let output = picker.frame(vec![]);
        assert_eq!(picker.rgb, [12, 34, 56]);

        let gradients: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|entry| {
                let egui::Shape::Mesh(mesh) = &entry.shape else {
                    return None;
                };
                Some((mesh.calc_bounds(), entry.clip_rect))
            })
            .collect();
        let (plane, plane_clip) = gradients
            .iter()
            .copied()
            .find(|(rect, _)| rect.width() >= 80. && (rect.width() - rect.height()).abs() <= 1.)
            .expect("a painted square saturation/value gradient");
        let (hue, hue_clip) = gradients
            .iter()
            .copied()
            .find(|(rect, _)| rect.height() >= 80. && rect.width() <= rect.height() * 0.3)
            .expect("a painted vertical hue gradient");
        for (rect, clip) in [(plane, plane_clip), (hue, hue_clip)] {
            assert!(
                clip.expand(1.).contains_rect(rect),
                "clipped gradient {rect:?}"
            );
            assert!(picker.screen.contains_rect(rect), "gradient outside window");
        }
        assert!(plane.right() <= hue.left());
        assert!((plane.top() - hue.top()).abs() <= 1.);
        assert!((plane.bottom() - hue.bottom()).abs() <= 1.);
        let (_, hue_control) = color_control(&output, Role::Slider, "Hue");
        assert!(hue_control.expand(0.5).contains_rect(hue));
        assert!(hue.expand(0.5).contains_rect(hue_control));

        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        let mut channels: Vec<_> = nodes
            .iter()
            .filter(|(_, node)| node.role() == Role::SpinButton)
            .map(|(_, node)| (color_control_rect(node), node.numeric_value().unwrap()))
            .collect();
        channels.sort_by(|(a, _), (b, _)| a.top().total_cmp(&b.top()));
        assert_eq!(channels.len(), 3, "the right column has three RGB inputs");
        for ((control, value), (label, expected)) in
            channels.iter().zip([("R", 12.), ("G", 34.), ("B", 56.)])
        {
            assert_eq!(*value, expected);
            assert!(hue.right() <= control.left());
            assert!(picker.screen.contains_rect(*control));
            assert!((control.left() - channels[0].0.left()).abs() <= 1.);
            assert!((control.right() - channels[0].0.right()).abs() <= 1.);
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|entry| matches!(&entry.shape, egui::Shape::Text(text)
                    if text.galley.text().split_whitespace().next() == Some(label)
                                && entry.clip_rect.contains_rect(text.visual_bounding_rect())
                                && control.contains(text.visual_bounding_rect().center())
                        )),
                "visibly labelled RGB input: {label}"
            );
        }
        assert!(
            channels
                .windows(2)
                .all(|rows| rows[0].0.bottom() <= rows[1].0.top())
        );
        let (_, copy) = color_control(&output, Role::Button, "Copy color");
        assert!((copy.left() - channels[0].0.left()).abs() <= 1.);
        assert!(copy.top() >= channels[2].0.bottom());
        assert!(picker.screen.contains_rect(copy));
        output.drop_without_applying_deltas();

        picker.click(egui::pos2(hue.center().x, hue.top() + hue.height() * 0.2));
        let changed_hue = picker.rgb;
        assert!(changed_hue[1] > changed_hue[0] && changed_hue[0] > changed_hue[2]);
        assert!((54..=58).contains(&changed_hue[1]), "hue preserves value");
        picker.click(plane.left_top() + plane.size() * 0.25);
        let [r, g, b] = picker.rgb;
        assert!(
            g > r && r > b,
            "the saturation/value plane keeps the chosen hue"
        );
        assert!(
            (185..=197).contains(&g),
            "the plane's upper area increases value"
        );
        picker.click(picker.screen.right_bottom() - egui::vec2(4., 4.));
        let output = picker.frame(vec![]);
        let (hex, _) = color_control(&output, Role::TextInput, "Hex color");
        assert_eq!(
            hex.value(),
            Some(format!("#{r:02X}{g:02X}{b:02X}").as_str())
        );
        assert!(
            !output
                .shapes
                .iter()
                .any(|entry| matches!(entry.shape, egui::Shape::Mesh(_)))
        );
        output.drop_without_applying_deltas();
        assert_eq!(picker.rgb, [r, g, b], "closing preserves the chosen color");
    }
}

struct ColorPickerHarness {
    ctx: egui::Context,
    screen: egui::Rect,
    rgb: [u8; 3],
}
impl ColorPickerHarness {
    fn new(size: egui::Vec2) -> Self {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        Self {
            ctx,
            screen: egui::Rect::from_min_size(egui::Pos2::ZERO, size),
            rgb: [12, 34, 56],
        }
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut output = self.ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(self.screen),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                color::edit(ui, &mut self.rgb);
            },
        );
        output.textures_delta.clear();
        output
    }

    fn click(&mut self, pos: egui::Pos2) {
        for pressed in [true, false] {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ])
            .drop_without_applying_deltas();
        }
    }

    fn replace_text(&mut self, text: &str) {
        for pressed in [true, false] {
            self.frame(vec![egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            }])
            .drop_without_applying_deltas();
        }
        self.frame(vec![egui::Event::Text(text.into())])
            .drop_without_applying_deltas();
    }
}

fn color_control<'a>(
    output: &'a egui::FullOutput,
    role: egui::accesskit::Role,
    label: &str,
) -> (&'a egui::accesskit::Node, egui::Rect) {
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    let (_, control) = nodes
        .iter()
        .find(|(_, node)| node.role() == role && node.label() == Some(label))
        .unwrap_or_else(|| panic!("missing {role:?} labelled {label}"));
    (control, color_control_rect(control))
}

fn color_control_rect(node: &egui::accesskit::Node) -> egui::Rect {
    let bounds = node.bounds().unwrap();
    egui::Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

fn editor(s: &Session) -> LibraryEditor {
    let mut editor = LibraryEditor::default();
    editor.set_backend(Box::new(
        crate::modeling::native_fixture::NativeBackend::new(),
    ));
    editor.open(s);
    editor
}
fn preview(editor: &mut LibraryEditor, s: &Session) -> Result<(), String> {
    let resources = ProjectResources::default();
    editor.refresh_preview(s, &resources, Channel::Ui)?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while editor.pending() {
        assert!(
            Instant::now() < deadline,
            "native definition preview timed out"
        );
        editor.poll(s, &resources);
        std::thread::sleep(Duration::from_millis(1));
    }
    if let Some(error) = &editor.error {
        return Err(error.clone());
    }
    assert!(editor.can_apply(s, &resources));
    Ok(())
}
fn apply(editor: &mut LibraryEditor, s: &mut Session) -> Result<(), String> {
    preview(editor, s)?;
    editor.apply(s, &Default::default(), Channel::Ui)
}
fn set_stock(editor: &mut LibraryEditor, f: impl FnOnce(&mut Stock)) {
    let d = editor.draft.as_mut().unwrap();
    let EntityData::Extension {
        definition: wire,
        inputs,
    } = &mut d.entity.data
    else {
        panic!("stock draft");
    };
    let LibraryDefinition::Stock(mut stock) = serde_json::from_value(wire.data.clone()).unwrap()
    else {
        panic!("stock draft");
    };
    f(&mut stock);
    let definition = LibraryDefinition::Stock(stock);
    wire.data = serde_json::to_value(&definition).unwrap();
    *inputs = definition.links();
}
#[test]
fn inline_stock_rejects_invalid_dimensions_and_keeps_the_draft_editable() {
    let session = Session::new(Document::new("Stock corrections").unwrap()).unwrap();
    let mut editor = LibraryEditor::for_model_stock(&session, ToolStock::Sheet);
    set_stock(&mut editor, |stock| {
        if let StockKind::Sheet { thickness_mm, .. } = &mut stock.specification {
            *thickness_mm = 0.;
        }
    });
    assert!(matches!(
        editor.prepare_model_stock(&session),
        Err(error) if error.contains("positive sheet dimensions")
    ));
    assert_eq!(session.document().entities().count(), 0);
    // Keep the same draft and correct the field.
    set_stock(&mut editor, |stock| {
        if let StockKind::Sheet { thickness_mm, .. } = &mut stock.specification {
            *thickness_mm = 1.5;
        }
    });
    let (_, prepared) = editor.prepare_model_stock(&session).unwrap();
    assert_eq!(prepared.document().entities().count(), 2);
}

#[test]
fn inline_paneling_stock_reopens_with_each_factory_edge_and_installed_cover() {
    let session = Session::new(Document::new("Paneling stock").unwrap()).unwrap();
    let mut editor = LibraryEditor::for_model_stock(&session, ToolStock::Panel);
    assert!(draft_stock(&editor).paneling.is_none());
    use PanelEdgeProfile::{Groove, Tongue};
    let layout = PanelStockLayout {
        cover_length_mm: 2190.,
        cover_width_mm: 740.,
        edges: [Groove, Tongue, Groove, Tongue],
    };
    set_stock(&mut editor, |stock| {
        stock.specification = StockKind::Panel {
            thickness_mm: 18.,
            length_mm: 2200.,
            width_mm: 750.,
            grain: Grain::AlongLength,
        };
        stock.paneling = Some(layout.clone());
    });
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(180., 1100.),
            )),
            focused: true,
            ..Default::default()
        },
        |ui| editor.show_model_stock(ui, &session, ToolStock::Panel),
    );
    let update = output.platform_output.accesskit_update.take();
    output.drop_without_applying_deltas();
    let nodes = update.unwrap().nodes;
    use egui::accesskit::Role;
    for (label, role, value) in [
        ("Left factory edge", Role::ComboBox, "Groove"),
        ("Right factory edge", Role::ComboBox, "Tongue"),
        ("Bottom factory edge", Role::ComboBox, "Groove"),
        ("Top factory edge", Role::ComboBox, "Tongue"),
        ("Installed cover length", Role::TextInput, "2190"),
        ("Installed cover width", Role::TextInput, "740"),
    ] {
        let (caption, _) = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::Label && node.value() == Some(label))
            .unwrap_or_else(|| panic!("missing paneling stock caption {label}"));
        let (_, control) = nodes
            .iter()
            .find(|(_, node)| node.role() == role && node.labelled_by().contains(caption))
            .unwrap_or_else(|| panic!("missing paneling stock control labelled {label}"));
        assert_eq!(control.value(), Some(value), "{label}");
        let bounds = control.bounds().unwrap();
        assert!(
            bounds.x0 >= 0. && bounds.x1 <= 180.,
            "{label} extends beyond the compact inspector: {bounds:?}"
        );
    }

    let (id, prepared) = editor.prepare_model_stock(&session).unwrap();
    let Some(LibraryDefinition::Stock(saved)) = read(prepared.document().get(id).unwrap()).unwrap()
    else {
        panic!("expected a canonical panel stock");
    };
    assert_eq!(saved.paneling, Some(layout));
}

#[test]
fn native_material_preview_is_neutral_and_apply_and_history_keep_one_identity() {
    let mut s = Session::new(Document::new("Project materials").unwrap()).unwrap();
    let before = s.document().clone();
    let mut editor = editor(&s);
    editor.create(&s, 0);
    let id = editor.draft.as_ref().unwrap().entity.id;
    editor.draft.as_mut().unwrap().entity.name = "Reusable oak".into();
    assert!(
        editor
            .apply(&mut s, &Default::default(), Channel::Ui)
            .is_err()
    );
    preview(&mut editor, &s).unwrap();
    assert_eq!(s.document(), &before);
    assert_eq!(s.revision(), 0);
    editor
        .apply(&mut s, &Default::default(), Channel::Ui)
        .unwrap();
    assert_eq!(s.revision(), 1);
    assert_eq!(s.document().get(id).unwrap().name, "Reusable oak");
    assert!(!editor.dirty());
    assert_eq!(s.activity().last().unwrap().actor.channel, Channel::Ui);
    s.undo(1, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &before);
    editor.open(&s);
    assert!(
        editor.draft.is_none(),
        "Undo must not retain an authorable stale definition"
    );
    s.redo(s.revision(), Actor::local(Channel::Ui)).unwrap();
    assert!(s.document().get(id).is_some());
}
#[test]
fn new_stock_in_empty_project_creates_companion_material_in_one_native_checked_edit() {
    let mut s = Session::new(Document::new("Empty stock").unwrap()).unwrap();
    let before = s.document().clone();
    let mut editor = editor(&s);
    editor.create_stock(&s, 1);
    let d = editor.draft.as_ref().unwrap();
    let stock = d.entity.id;
    let material = d.companion.as_ref().unwrap().id;
    assert_ne!(stock, material);
    assert_eq!(stock_material(&d.entity), Some(material));
    apply(&mut editor, &mut s).unwrap();
    assert_eq!(s.revision(), 1);
    assert_eq!(s.document().entities().count(), 2);
    assert!(diagnostics(s.document()).unwrap().is_empty());
    s.undo(1, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &before);
}
#[test]
fn material_first_sequence_creates_panel_sheet_and_profile_in_the_same_catalog() {
    let mut s = Session::new(Document::new("Shared catalog").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create(&s, 0);
    let material = editor.draft.as_ref().unwrap().entity.id;
    apply(&mut editor, &mut s).unwrap();
    for kind in 0..3 {
        editor.create_stock(&s, kind);
        set_stock(&mut editor, |stock| stock.material = material);
        let id = editor.draft.as_ref().unwrap().entity.id;
        apply(&mut editor, &mut s).unwrap();
        let Some(LibraryDefinition::Stock(stock)) = read(s.document().get(id).unwrap()).unwrap()
        else {
            panic!("committed stock")
        };
        assert_eq!(stock.material, material);
        assert_eq!(stock_index(&stock.specification), kind);
    }
    assert_eq!(s.revision(), 4);
    assert_eq!(s.document().entities().count(), 4);
    assert!(diagnostics(s.document()).unwrap().is_empty());
}
#[test]
fn invalid_missing_and_stale_definitions_refuse_without_source_edits() {
    let mut s = Session::new(Document::new("Invalid definitions").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create(&s, 0);
    if let EntityData::Material { density_kg_m3, .. } =
        &mut editor.draft.as_mut().unwrap().entity.data
    {
        *density_kg_m3 = Some(-10.);
    }
    let before = s.document().clone();
    assert!(preview(&mut editor, &s).is_err());
    assert_eq!(s.document(), &before);
    editor.create_stock(&s, 0);
    let stock = editor.draft.as_ref().unwrap().entity.id;
    editor.draft.as_mut().unwrap().entity.name = "Birch ply".into();
    editor.draft.as_mut().unwrap().companion = None;
    set_stock(&mut editor, |s| s.material = stock);
    let problem = preview(&mut editor, &s).unwrap_err();
    assert!(
        problem.contains("Birch ply") && problem.contains("manufacturing material"),
        "{problem}"
    );
    assert_eq!(s.document(), &before);
    editor.create(&s, 0);
    s.apply(multicad_core::commands::Request {
        expected_revision: 0,
        actor: Actor::local(Channel::Ui),
        label: "Rename".into(),
        edits: vec![multicad_core::document::Mutation::RenameDocument(
            "New source".into(),
        )],
    })
    .unwrap();
    assert!(
        preview(&mut editor, &s)
            .unwrap_err()
            .to_lowercase()
            .contains("stale")
    );
    assert!(s.document().entities().next().is_none());
    editor.discard(&s);
    assert!(!editor.dirty());
}
#[test]
fn checked_preview_cannot_authorize_changed_draft_resources_session_or_channel() {
    let mut s = Session::new(Document::new("Preview guards").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create(&s, 0);
    preview(&mut editor, &s).unwrap();
    let original = s.document().clone();
    editor.draft.as_mut().unwrap().entity.name = "Changed since preview".into();
    assert!(!editor.can_apply(&s, &Default::default()));
    assert!(editor.preview_scene(&s, &Default::default()).is_none());
    editor.poll(&s, &Default::default());
    assert!(!editor.pending());
    preview(&mut editor, &s).unwrap();
    let mut resources = ProjectResources::default();
    resources
        .metadata
        .insert("review".into(), serde_json::json!("changed"));
    assert!(!editor.can_apply(&s, &resources));
    let foreign = Session::new(s.document().clone()).unwrap();
    assert!(!editor.can_apply(&foreign, &Default::default()));
    assert!(
        editor
            .apply(&mut s, &Default::default(), Channel::Mcp)
            .is_err()
    );
    assert_eq!(s.document(), &original);
    editor.discard(&s);
    assert_eq!(s.document(), &original);
}
#[test]
fn applying_used_panel_stock_validates_geometry_and_commits_without_a_second_click() {
    let (mut s, part) = crate::modeling::panel_fixture::flat_panel();
    let stock = s
        .document()
        .entities()
        .find(|e| matches!(read(e), Ok(Some(LibraryDefinition::Stock(_)))))
        .unwrap()
        .clone();
    let stock_id = stock.id;
    let before = s.document().clone();
    let revision = s.revision();
    let mut editor = editor(&s);
    editor.select(&s, stock);
    set_stock(&mut editor, |s| {
        if let StockKind::Panel { thickness_mm, .. } = &mut s.specification {
            *thickness_mm = 24.;
        }
    });
    let resources = ProjectResources::default();
    editor.confirm(&mut s, &resources, Channel::Ui).unwrap();
    assert_eq!(editor.confirm_on_ready, Some(Channel::Ui));
    assert!(editor.pending());
    let deadline = Instant::now() + Duration::from_secs(15);
    while editor.pending() {
        assert!(
            Instant::now() < deadline,
            "native definition check timed out"
        );
        editor.poll(&s, &resources);
        std::thread::sleep(Duration::from_millis(1));
    }
    let bounds = editor
        .preview_scene(&s, &Default::default())
        .unwrap()
        .native_instance_bounds(part)
        .unwrap();
    assert!((bounds[1][2] - bounds[0][2] - 24.).abs() < 1e-6);
    assert_eq!(s.document(), &before);
    egui::Context::default()
        .run_ui(Default::default(), |ui| {
            editor.show_inline(ui, &mut s, &resources, true);
        })
        .drop_without_applying_deltas();
    assert_eq!(
        s.revision(),
        revision + 1,
        "one source edit after confirmation"
    );
    assert!(!editor.dirty());
    assert!(s.document().get(part).is_some());
    assert!(s.document().get(stock_id).is_some());
    s.undo(s.revision(), Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &before);
    editor.open(&s);
    assert_eq!(
        &editor.draft.as_ref().unwrap().entity,
        s.document().get(stock_id).unwrap()
    );
    assert!(!editor.dirty());
}
#[test]
fn a_shared_stock_edit_that_breaks_dependent_geometry_cannot_apply() {
    let (s, _, _) = crate::modeling::panel_fixture::carcass();
    let stock = s
        .document()
        .entities()
        .find(|e| matches!(read(e), Ok(Some(LibraryDefinition::Stock(_)))))
        .unwrap()
        .clone();
    let before = s.document().clone();
    let mut editor = editor(&s);
    editor.select(&s, stock);
    set_stock(&mut editor, |s| {
        if let StockKind::Panel { thickness_mm, .. } = &mut s.specification {
            *thickness_mm = 400.;
        }
    });
    let error = preview(&mut editor, &s).unwrap_err();
    assert!(!error.is_empty());
    assert!(!editor.can_apply(&s, &Default::default()));
    assert_eq!(s.document(), &before);
}
#[test]
fn a_display_scene_without_native_source_metadata_cannot_authorize_apply() {
    use crate::viewport::{Scene, SceneBackend, SceneReply, SceneStamp};
    struct NoReceipt(Option<SceneReply>);
    impl SceneBackend for NoReceipt {
        fn request(&mut self, _: &Document, stamp: SceneStamp) -> Result<(), String> {
            self.0 = Some(SceneReply {
                stamp,
                result: Ok(std::sync::Arc::new(Scene::new(stamp, vec![], vec![])?)),
            });
            Ok(())
        }
        fn poll(&mut self) -> Option<SceneReply> {
            self.0.take()
        }
    }
    let s = Session::new(Document::new("No receipt").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.set_backend(Box::new(NoReceipt(None)));
    editor.create(&s, 0);
    let error = preview(&mut editor, &s).unwrap_err();
    assert!(error.contains("source-bound"), "{error}");
    assert!(!editor.can_apply(&s, &Default::default()));
    assert_eq!(s.revision(), 0);
}

#[test]
fn project_definition_edits_drive_wood_sheet_and_profile_geometry_and_shared_drawing_hatches() {
    let mut fixture = shared_fixture::fixture().unwrap();
    let original = fixture.session.document().clone();
    let count = original.entities().count();
    shared_fixture::check(&fixture.session, &fixture, false).unwrap();
    let mut editor = editor(&fixture.session);
    for id in fixture.stocks.into_iter().chain([fixture.hatch]) {
        let entity = fixture.session.document().get(id).unwrap().clone();
        editor.select(&fixture.session, entity);
        editor.draft.as_mut().unwrap().entity =
            shared_fixture::changed_definition(&fixture.session, id).unwrap();
        let source = fixture.session.document().clone();
        preview(&mut editor, &fixture.session).unwrap();
        assert_eq!(fixture.session.document(), &source);
        editor
            .apply(&mut fixture.session, &Default::default(), Channel::Ui)
            .unwrap();
        assert_eq!(fixture.session.document().entities().count(), count);
    }
    shared_fixture::check(&fixture.session, &fixture, true).unwrap();
    for _ in 0..4 {
        fixture
            .session
            .undo(fixture.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
    }
    assert_eq!(fixture.session.document(), &original);
    shared_fixture::check(&fixture.session, &fixture, false).unwrap();
    for _ in 0..4 {
        fixture
            .session
            .redo(fixture.session.revision(), Actor::local(Channel::Ui))
            .unwrap();
    }
    shared_fixture::check(&fixture.session, &fixture, true).unwrap();
}

#[test]
fn changing_a_used_stocks_material_reports_the_dependent_assignment_instead_of_breaking_it() {
    let fixture = shared_fixture::fixture().unwrap();
    let original = fixture.session.document().clone();
    let mut editor = editor(&fixture.session);
    let stock = fixture
        .session
        .document()
        .get(fixture.stocks[0])
        .unwrap()
        .clone();
    editor.select(&fixture.session, stock);
    let Some(LibraryDefinition::Stock(other)) =
        read(fixture.session.document().get(fixture.stocks[1]).unwrap()).unwrap()
    else {
        panic!("sheet stock")
    };
    set_stock(&mut editor, |stock| stock.material = other.material);
    let error = preview(&mut editor, &fixture.session).unwrap_err();
    assert!(error.contains("material"), "{error}");
    assert!(!editor.can_apply(&fixture.session, &Default::default()));
    assert_eq!(fixture.session.document(), &original);
}

#[test]
fn hollow_section_widget_can_author_a_real_solid_bar_without_replacing_stock_or_part() {
    let mut fixture = shared_fixture::fixture().unwrap();
    let mut editor = editor(&fixture.session);
    editor.select(
        &fixture.session,
        fixture
            .session
            .document()
            .get(fixture.stocks[2])
            .unwrap()
            .clone(),
    );
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let mut frame = |editor: &mut LibraryEditor, events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000., 800.),
                )),
                events,
                focused: true,
                ..Default::default()
            },
            |ui| editor.show_inline(ui, &mut fixture.session, &Default::default(), true),
        )
    };
    for _ in 0..3 {
        frame(&mut editor, vec![]).drop_without_applying_deltas();
    }
    let output = frame(&mut editor, vec![]);
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some("Hollow section"))
                .then(|| node.bounds())
                .flatten()
        })
        .max_by(|a, b| (a.y1 - a.y0).total_cmp(&(b.y1 - b.y0)))
        .expect("hollow checkbox");
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.) as f32,
        ((bounds.y0 + bounds.y1) / 2.) as f32,
    );
    output.drop_without_applying_deltas();
    for pressed in [true, false] {
        frame(
            &mut editor,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        )
        .drop_without_applying_deltas();
    }
    let Some(LibraryDefinition::Stock(stock)) =
        read(&editor.draft.as_ref().unwrap().entity).unwrap()
    else {
        panic!("profile")
    };
    assert!(matches!(
        stock.specification,
        StockKind::Profile { wall_mm: None, .. }
    ));
    apply(&mut editor, &mut fixture.session).unwrap();
    let native = multicad_model::Compiler::default()
        .compile(fixture.session.document(), fixture.session.revision())
        .unwrap();
    let volume = native
        .solid(fixture.parts[2])
        .unwrap()
        .volume_mm3()
        .unwrap();
    assert!((volume - 120000.).abs() < 1e-5);
    assert!(fixture.session.document().get(fixture.stocks[2]).is_some());
}

/// Render the inline editor once and return (accessible labels, unclipped
/// painted texts with their rects, focused accessible label).
fn render(
    ctx: &egui::Context,
    editor: &mut LibraryEditor,
    s: &mut Session,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> (Vec<String>, Vec<(String, egui::Rect)>, Option<String>) {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| editor.show_inline(ui, s, &Default::default(), true),
    );
    let update = output.platform_output.accesskit_update.as_ref().unwrap();
    let labels = update
        .nodes
        .iter()
        .filter_map(|(_, node)| node.label().map(str::to_owned))
        .collect();
    let focused = update
        .nodes
        .iter()
        .find(|(id, _)| *id == update.focus)
        .and_then(|(_, node)| node.label().map(str::to_owned));
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => {
                let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                (shape.clip_rect.contains_rect(rect)
                    && egui::Rect::from_min_size(egui::Pos2::ZERO, size).contains_rect(rect))
                .then(|| (text.galley.text().to_owned(), rect))
            }
            _ => None,
        })
        .collect();
    output.drop_without_applying_deltas();
    (labels, texts, focused)
}

#[test]
fn materials_tree_groups_stock_with_its_material_and_says_metal_sheet_stock() {
    let mut fixture = shared_fixture::fixture().unwrap();
    let before = fixture.session.document().clone();
    let mut editor = editor(&fixture.session);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let sheet = fixture
        .session
        .document()
        .get(fixture.stocks[1])
        .unwrap()
        .clone();
    editor.select(&fixture.session, sheet);
    for size in [egui::vec2(640., 560.), egui::vec2(1360., 860.)] {
        let mut out = Default::default();
        for _ in 0..3 {
            out = render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
        }
        let (labels, texts, _) = out;
        for heading in [
            "Materials",
            "Panel stock",
            "Metal sheet stock",
            "Profile stock",
            "Print stock",
            "Appearances",
            "Hatches",
        ] {
            assert!(labels.iter().any(|l| l == heading), "missing {heading}");
        }
        assert!(!labels.iter().any(|l| l == "Sheet stock"));
        let painted = |needle: &str| {
            texts
                .iter()
                .find(|(t, _)| t == needle)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("{needle} not painted unclipped at {size:?}"))
        };
        let tree = crate::controls::sidebar_width(&ctx);
        for (heading, first_category) in [
            ("Stock definitions", "Panel stock"),
            ("Appearance", "Appearances"),
            ("Drawing", "Hatches"),
        ] {
            let rect = painted(heading);
            let category = painted(first_category);
            assert!(rect.left() < tree && rect.bottom() <= category.top());
            assert!(rect.height() >= 14., "{heading} at {size:?}: {rect:?}");
        }
        for text in [
            "Metal sheet stock",
            "Steel sheet 2",
            "Material: Shared steel",
            "Used by 2 stock definitions",
            "Used by 1 stock definition",
        ] {
            assert!(painted(text).left() < tree, "{text} belongs in the tree");
        }
        assert!(painted("Metal sheet").left() > tree);
    }
    assert_eq!(fixture.session.document(), &before, "navigation only");
}

#[test]
fn keyboard_tab_and_enter_select_a_tree_definition() {
    let mut fixture = shared_fixture::fixture().unwrap();
    let mut editor = editor(&fixture.session);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(900., 640.);
    for _ in 0..3 {
        render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    }
    let key = |key| egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    };
    let mut reached = false;
    for _ in 0..12 {
        let (_, _, focused) = render(
            &ctx,
            &mut editor,
            &mut fixture.session,
            size,
            vec![key(egui::Key::Tab)],
        );
        if focused.as_deref() == Some("Birch") {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab reaches the Birch material row");
    render(
        &ctx,
        &mut editor,
        &mut fixture.session,
        size,
        vec![key(egui::Key::Enter)],
    );
    assert_eq!(
        editor.draft.as_ref().map(|d| d.entity.name.as_str()),
        Some("Birch")
    );
}

#[test]
fn draft_stock_rows_name_a_new_companion_and_broken_links_as_missing() {
    let s = Session::new(Document::new("Rows").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create_stock(&s, 1);
    let draft = &editor.draft.as_ref().unwrap().entity;
    assert_eq!(draft.name, "New metal sheet stock");
    assert_eq!(
        row_detail(s.document(), &BTreeMap::new(), draft).as_deref(),
        Some("Material: new (applied with this stock)")
    );
    let committed = BTreeMap::from([(draft.id, stock_material(draft).unwrap())]);
    assert_eq!(
        row_detail(s.document(), &committed, draft).as_deref(),
        Some("Material: missing")
    );
    assert_eq!(ToolStock::Sheet.label(), "Create metal sheet stock…");
}

fn click_label(
    ctx: &egui::Context,
    editor: &mut LibraryEditor,
    s: &mut Session,
    size: egui::Vec2,
    label: &str,
) {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            ..Default::default()
        },
        |ui| editor.show_inline(ui, s, &Default::default(), true),
    );
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("no control {label}"));
    output.drop_without_applying_deltas();
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.) as f32,
        ((bounds.y0 + bounds.y1) / 2.) as f32,
    );
    for pressed in [true, false] {
        render(
            ctx,
            editor,
            s,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
}

#[test]
fn shared_stock_pattern_persists_without_changing_stock_or_native_cut_list() {
    use multicad_core::project_file::{self, ProjectFile};
    let mut fixture = shared_fixture::fixture().unwrap();
    let s = &mut fixture.session;
    let panel_stock = fixture.stocks[0];
    let panel = fixture.parts[0];
    let original_stock = s.document().get(panel_stock).unwrap().clone();
    let before = s.document().clone();
    let before_model = multicad_model::Compiler::default()
        .compile(&before, 0)
        .unwrap();
    let initial_cut_list = before_model.cut_list(&before).unwrap();

    let mut editor = editor(s);
    let material = stock_material(&original_stock).unwrap();
    editor.select(s, s.document().get(material).unwrap().clone());
    let (_, style) = editor
        .draft
        .as_mut()
        .unwrap()
        .style
        .get_or_insert_with(|| (EntityId::new(), MaterialStyle::new(material)));
    style.stock_pattern = Some(StockPattern::Esb);
    preview(&mut editor, s).unwrap();
    assert_eq!(s.document(), &before);
    editor.apply(s, &Default::default(), Channel::Ui).unwrap();
    assert_eq!(s.document().get(panel_stock), Some(&original_stock));
    let properties = resolve(s.document(), panel).unwrap();
    assert_eq!(
        Resolver::new(s.document())
            .unwrap()
            .stock_pattern(panel_stock),
        StockPattern::Esb
    );
    assert_eq!(properties.diagnostics, []);
    let after_model = multicad_model::Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    assert_eq!(
        after_model.cut_list(s.document()).unwrap(),
        initial_cut_list
    );
    let before_shape = &before_model.snapshot().shapes[&before_model.snapshot().bodies[&panel]];
    let after_shape = &after_model.snapshot().shapes[&after_model.snapshot().bodies[&panel]];
    assert_eq!(after_shape.bounds, before_shape.bounds);
    assert_eq!(after_shape.volume_mm3, before_shape.volume_mm3);

    let file = ProjectFile::new(s.document().clone()).unwrap();
    assert!(
        file.capabilities()
            .contains(MATERIAL_STOCK_PATTERN_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let opened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(
        Resolver::new(&opened.document)
            .unwrap()
            .stock_pattern(panel_stock),
        StockPattern::Esb
    );
    s.undo(s.revision(), Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &before);
}

#[test]
fn stock_routes_to_its_material_color_which_drives_preview_swatch_and_model_and_round_trips() {
    use multicad_core::project_file::{self, ProjectFile};
    let mut fixture = shared_fixture::fixture().unwrap();
    let s = &mut fixture.session;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1100., 800.);
    let mut editor = editor(s);
    let panel = s.document().get(fixture.stocks[0]).unwrap().clone();
    let birch = stock_material(&panel).unwrap();
    editor.select(s, panel);
    for _ in 0..3 {
        render(&ctx, &mut editor, s, size, vec![]);
    }
    let (labels, texts, _) = render(&ctx, &mut editor, s, size, vec![]);
    assert!(texts.iter().any(|(t, _)| t == "Color (from material)"));
    assert!(
        texts.iter().any(|(t, _)| t == "#D2AD78"),
        "Birch color shown on stock"
    );
    assert!(labels.iter().any(|l| l == "Edit material: Birch"));
    // A dirty stock draft cannot jump away and lose its edits.
    editor.draft.as_mut().unwrap().entity.name = "Renamed panel".into();
    click_label(&ctx, &mut editor, s, size, "Edit material: Birch");
    assert_eq!(editor.draft.as_ref().unwrap().entity.name, "Renamed panel");
    editor.discard(s);
    click_label(&ctx, &mut editor, s, size, "Edit material: Birch");
    assert_eq!(editor.draft.as_ref().unwrap().entity.id, birch);
    let (labels, texts, _) = render(&ctx, &mut editor, s, size, vec![]);
    assert!(texts.iter().any(|(t, _)| t == "Appearance color"));
    assert!(labels.iter().any(|l| l == "Choose color"));
    assert!(labels.iter().any(|l| l == "Hex color"));
    assert!(!labels.iter().any(|l| l == "RGB" || l == "Hex"));
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.starts_with("Shared: changing this color updates 1 stock definition")),
        "shared effect is explained"
    );
    // Edit the color and preview it natively before Apply.
    let new_color = [40, 120, 60, 255];
    if let EntityData::Material { color_rgba, .. } = &mut editor.draft.as_mut().unwrap().entity.data
    {
        *color_rgba = new_color;
    }
    let before = s.document().clone();
    preview(&mut editor, s).unwrap();
    assert!(editor.preview_scene(s, &Default::default()).is_some());
    assert_eq!(s.document(), &before);
    editor.apply(s, &Default::default(), Channel::Ui).unwrap();
    // The model scene colors each Part with `Resolver::resolve(part)`
    // (multicad-app scene publication); the Birch panel part follows.
    assert_eq!(
        resolve(s.document(), fixture.parts[0])
            .unwrap()
            .appearance
            .color_rgba,
        new_color
    );
    // Swatch and stock preview resolve the same color; stock has no own color.
    editor.open(s);
    render(&ctx, &mut editor, s, size, vec![]);
    assert_eq!(editor.swatches.get(&birch), Some(&new_color));
    let Some(LibraryDefinition::Stock(stock)) =
        read(s.document().get(fixture.stocks[0]).unwrap()).unwrap()
    else {
        panic!("stock")
    };
    assert_eq!(stock.material, birch);
    let applied = s.document().clone();
    s.undo(s.revision(), Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &before);
    s.redo(s.revision(), Actor::local(Channel::Ui)).unwrap();
    assert_eq!(s.document(), &applied);
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(applied.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut std::io::Cursor::new(bytes),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    assert!(matches!(
        opened.project.document.get(birch).unwrap().data,
        EntityData::Material { color_rgba, .. } if color_rgba == new_color
    ));
}

#[test]
fn linked_appearance_overrides_are_named_and_shown_in_stock_color() {
    let mut s = Session::new(Document::new("Linked appearance").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create(&s, 2);
    if let EntityData::Extension { definition, .. } =
        &mut editor.draft.as_mut().unwrap().entity.data
    {
        definition.data = serde_json::to_value(LibraryDefinition::Appearance(Appearance {
            color_rgba: [10, 20, 30, 255],
            ..Appearance::default()
        }))
        .unwrap();
    }
    editor.draft.as_mut().unwrap().entity.name = "Lacquer".into();
    let appearance = editor.draft.as_ref().unwrap().entity.id;
    apply(&mut editor, &mut s).unwrap();
    editor.create(&s, 0);
    let material = editor.draft.as_ref().unwrap().entity.id;
    editor.draft.as_mut().unwrap().style = Some((
        EntityId::new(),
        MaterialStyle {
            appearance: Some(LibraryRef::capture(s.document(), appearance).unwrap()),
            ..MaterialStyle::new(material)
        },
    ));
    apply(&mut editor, &mut s).unwrap();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1100., 800.);
    editor.select(&s, s.document().get(material).unwrap().clone());
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut s, size, vec![]);
    }
    let (_, texts, _) = render(&ctx, &mut editor, &mut s, size, vec![]);
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.contains("linked appearance 'Lacquer'")),
        "the override is not silent"
    );
    assert_eq!(editor.swatches.get(&material), Some(&[10, 20, 30, 255]));
    editor.create_stock(&s, 0);
    set_stock(&mut editor, |stock| stock.material = material);
    apply(&mut editor, &mut s).unwrap();
    let (_, texts, _) = render(&ctx, &mut editor, &mut s, size, vec![]);
    assert!(
        texts.iter().any(|(t, _)| t == "#0A141E"),
        "stock shows the canonical color"
    );
}

fn part_of(document: &Document) -> EntityId {
    document
        .entities()
        .find(|e| matches!(e.data, EntityData::Part { .. }))
        .unwrap()
        .id
}

#[test]
fn new_panel_stock_drafts_a_wood_material_that_panels_preview_and_reopen_share() {
    use multicad_core::{
        model::{
            self, BodyOutput, GrainAxis, PanelDefinition, PanelEdges, PanelPlane, PanelRequest,
            PanelSource, length,
        },
        project_file::{self, ProjectFile},
    };
    // Both entry points: Project "New panel stock" and Model "Create panel stock…".
    let empty = Session::new(Document::new("Wood").unwrap()).unwrap();
    let model_form = LibraryEditor::for_model_stock(&empty, ToolStock::Panel);
    let companion = model_form
        .draft
        .as_ref()
        .unwrap()
        .companion
        .as_ref()
        .unwrap();
    assert_eq!(companion.name, "Wood");
    assert!(
        matches!(companion.data, EntityData::Material { color_rgba, .. } if color_rgba == WOOD_COLOR)
    );
    // Other stock kinds keep the neutral companion.
    let sheet = LibraryEditor::for_model_stock(&empty, ToolStock::Sheet);
    let neutral = sheet.draft.as_ref().unwrap().companion.as_ref().unwrap();
    assert!(
        matches!(neutral.data, EntityData::Material { color_rgba, .. } if color_rgba != WOOD_COLOR)
    );

    let mut s = empty;
    let mut editor = editor(&s);
    editor.create_stock(&s, 0);
    let stock = editor.draft.as_ref().unwrap().entity.id;
    let material = editor
        .draft
        .as_ref()
        .unwrap()
        .companion
        .as_ref()
        .unwrap()
        .id;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1100., 800.);
    // The draft preview already shows the wood tone before Apply.
    let (_, texts, _) = render(&ctx, &mut editor, &mut s, size, vec![]);
    assert!(
        texts
            .iter()
            .any(|(t, _)| t == "Material: new (applied with this stock)")
    );
    apply(&mut editor, &mut s).unwrap();
    editor.select(&s, s.document().get(stock).unwrap().clone());
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut s, size, vec![]);
    }
    let (_, texts, _) = render(&ctx, &mut editor, &mut s, size, vec![]);
    assert!(
        texts.iter().any(|(t, _)| t == "#C49A6C"),
        "stock shows wood"
    );
    assert!(texts.iter().any(|(t, _)| t == "Material: Wood"));
    assert_eq!(editor.swatches.get(&material), Some(&WOOD_COLOR));

    let request = PanelRequest::new(
        "Shelf",
        PanelDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            source: PanelSource::Rectangle {
                stock,
                plane: PanelPlane::Xy,
                origin: [length(0.), length(0.), length(0.)],
                length: length(600.),
                width: length(300.),
            },
            grain: GrainAxis::Free,
            edges: PanelEdges::default(),
            oversize: None,
        },
    );
    let p = model::prepare_panel(&s, s.revision(), Actor::local(Channel::Ui), &request).unwrap();
    s.commit(p.prepared).unwrap();
    let part = part_of(s.document());
    assert_eq!(
        resolve(s.document(), part).unwrap().appearance.color_rgba,
        WOOD_COLOR
    );

    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let opened = project_file::read(
        &mut std::io::Cursor::new(bytes),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    assert_eq!(
        resolve(&opened.project.document, part)
            .unwrap()
            .appearance
            .color_rgba,
        WOOD_COLOR
    );

    // Editing the shared material recolors the panel and the stock together.
    let mut s = Session::new(opened.project.document).unwrap();
    let mut editor = self::editor(&s);
    editor.select(&s, s.document().get(material).unwrap().clone());
    let walnut = [92, 64, 45, 255];
    if let EntityData::Material { color_rgba, .. } = &mut editor.draft.as_mut().unwrap().entity.data
    {
        *color_rgba = walnut;
    }
    apply(&mut editor, &mut s).unwrap();
    assert_eq!(
        resolve(s.document(), part).unwrap().appearance.color_rgba,
        walnut
    );
    editor.select(&s, s.document().get(stock).unwrap().clone());
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut s, size, vec![]);
    }
    let (_, texts, _) = render(&ctx, &mut editor, &mut s, size, vec![]);
    assert!(texts.iter().any(|(t, _)| t == "#5C402D"));
}

#[test]
fn panel_stock_on_an_explicit_material_and_old_projects_keep_their_colors() {
    let (s, part) = crate::modeling::panel_fixture::flat_panel();
    let before = s.document().clone();
    let original = resolve(s.document(), part_of(s.document()))
        .unwrap()
        .appearance
        .color_rgba;
    let mut editor = editor(&s);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut s = s;
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut s, egui::vec2(900., 640.), vec![]);
    }
    assert_eq!(s.document(), &before, "opening never recolors");
    assert!(s.document().get(part).is_some());
    let painted = Entity::new(
        "Painted MDF",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [30, 60, 200, 255],
            section_hatch: None,
        },
    );
    let mut fresh = Session::new(Document::new("Painted").unwrap()).unwrap();
    fresh
        .commit(
            prepare_library(
                &fresh,
                0,
                Actor::local(Channel::Ui),
                std::slice::from_ref(&painted),
            )
            .unwrap(),
        )
        .unwrap();
    let mut editor = self::editor(&fresh);
    editor.create_stock(&fresh, 0);
    set_stock(&mut editor, |stock| stock.material = painted.id);
    let draft = editor.draft.as_ref().unwrap();
    assert_eq!(stock_material(&draft.entity), Some(painted.id));
    apply(&mut editor, &mut fresh).unwrap();
    assert_eq!(
        fresh
            .document()
            .entities()
            .filter(|e| matches!(e.data, EntityData::Material { .. }))
            .count(),
        1
    );
    assert!(matches!(
        fresh.document().get(painted.id).unwrap().data,
        EntityData::Material {
            color_rgba: [30, 60, 200, 255],
            ..
        }
    ));
    assert_ne!(
        original, WOOD_COLOR,
        "the fixture's explicit Birch color stays"
    );
}

// ---- CAD-385: "Based on sketch" profile stock through the section modal ----

/// Click the control whose accessible value is `value` (a combo box shows
/// its selection as its value).
fn click_value(
    ctx: &egui::Context,
    editor: &mut LibraryEditor,
    s: &mut Session,
    size: egui::Vec2,
    value: &str,
) {
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            focused: true,
            ..Default::default()
        },
        |ui| editor.show_inline(ui, s, &Default::default(), true),
    );
    let bounds = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.value() == Some(value))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("no control showing {value}"));
    output.drop_without_applying_deltas();
    let pos = egui::pos2(
        ((bounds.x0 + bounds.x1) / 2.) as f32,
        ((bounds.y0 + bounds.y1) / 2.) as f32,
    );
    for pressed in [true, false] {
        render(
            ctx,
            editor,
            s,
            size,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
}

fn draft_stock(editor: &LibraryEditor) -> Stock {
    let Some(LibraryDefinition::Stock(stock)) =
        read(&editor.draft.as_ref().unwrap().entity).unwrap()
    else {
        panic!("stock draft")
    };
    stock
}
fn part_volume(s: &Session, part: EntityId) -> f64 {
    multicad_model::Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap()
        .solid(part)
        .unwrap()
        .volume_mm3()
        .unwrap()
}
fn escape() -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]
}

#[test]
fn based_on_sketch_opens_the_section_modal_and_cancel_or_finish_returns_to_the_same_stock() {
    let mut fixture = shared_fixture::fixture().unwrap();
    let stock_id = fixture.stocks[2];
    let mut editor = editor(&fixture.session);
    editor.select(
        &fixture.session,
        fixture.session.document().get(stock_id).unwrap().clone(),
    );
    let before = fixture.session.document().clone();
    let original = draft_stock(&editor);
    let volume = part_volume(&fixture.session, fixture.parts[2]);
    let size = egui::vec2(1100., 900.);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    for _ in 0..3 {
        render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    }
    let choose_sketch = |ctx: &egui::Context, editor: &mut LibraryEditor, s: &mut Session| {
        click_value(ctx, editor, s, size, "Rectangular");
        click_label(ctx, editor, s, size, "Based on sketch");
        render(ctx, editor, s, size, vec![]);
    };
    choose_sketch(&ctx, &mut editor, &mut fixture.session);
    assert!(
        editor.section_editor().is_some(),
        "the section modal opened"
    );
    assert_eq!(draft_stock(&editor), original, "the draft waits for Finish");
    let (labels, texts, _) = render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    assert!(labels.iter().any(|l| l == "Finish") && labels.iter().any(|l| l == "Line"));
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.starts_with("Valid section · 30 × 20 mm")),
        "the preset seeds the sketch: {texts:?}"
    );
    // Cancel on an untouched new section leaves nothing behind.
    render(&ctx, &mut editor, &mut fixture.session, size, escape());
    assert!(editor.section_editor().is_none());
    assert_eq!(draft_stock(&editor), original);
    assert!(!editor.dirty());
    assert_eq!(fixture.session.document(), &before);
    // Finish returns the solved sketch to the same stock draft.
    choose_sketch(&ctx, &mut editor, &mut fixture.session);
    click_label(&ctx, &mut editor, &mut fixture.session, size, "Finish");
    assert!(editor.section_editor().is_none());
    let stock = draft_stock(&editor);
    let StockKind::Profile {
        shape: ProfileShape::Sketch,
        section: Some(section),
        width_mm,
        height_mm,
        wall_mm: None,
        ..
    } = &stock.specification
    else {
        panic!("sketch stock draft: {:?}", stock.specification)
    };
    assert_eq!([*width_mm, *height_mm], [30., 20.]);
    assert!(!section.sketch.curves.is_empty());
    let (_, texts, _) = render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.starts_with("Custom section · 30 × 20 mm")),
        "the stock form shows the returned section"
    );
    assert_eq!(
        fixture.session.document(),
        &before,
        "nothing commits before Apply"
    );
    let revision = fixture.session.revision();
    apply(&mut editor, &mut fixture.session).unwrap();
    assert_eq!(fixture.session.revision(), revision + 1, "one transaction");
    // The seeded tube equals the preset: same member geometry, now owned by
    // the sketch.
    assert!((part_volume(&fixture.session, fixture.parts[2]) - volume).abs() < 1e-6);
    let committed = fixture.session.document().clone();
    fixture
        .session
        .undo(fixture.session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(fixture.session.document(), &before);
    fixture
        .session
        .redo(fixture.session.revision(), Actor::local(Channel::Ui))
        .unwrap();
    assert_eq!(fixture.session.document(), &committed);
}

#[test]
fn reopened_section_dimensions_rebuild_the_member_and_invalid_sections_cannot_finish() {
    use multicad_core::project_file::{self, ProjectFile};
    let mut fixture = shared_fixture::fixture().unwrap();
    let stock_id = fixture.stocks[2];
    let mut editor = editor(&fixture.session);
    let select = |editor: &mut LibraryEditor, s: &Session| {
        editor.select(s, s.document().get(stock_id).unwrap().clone());
    };
    select(&mut editor, &fixture.session);
    let size = egui::vec2(1100., 900.);
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    for _ in 0..3 {
        render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    }
    click_value(&ctx, &mut editor, &mut fixture.session, size, "Rectangular");
    click_label(
        &ctx,
        &mut editor,
        &mut fixture.session,
        size,
        "Based on sketch",
    );
    render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    click_label(&ctx, &mut editor, &mut fixture.session, size, "Finish");
    apply(&mut editor, &mut fixture.session).unwrap();
    // Reopen the owned sketch and change the 30 mm width dimension.
    select(&mut editor, &fixture.session);
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    }
    click_label(
        &ctx,
        &mut editor,
        &mut fixture.session,
        size,
        "Edit section sketch…",
    );
    render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    let modal = editor.section_editor().expect("reopened section");
    assert!(!modal.touched());
    let (width, _) = modal
        .dimension_fields()
        .iter()
        .find(|(_, f)| f.text == "30")
        .cloned()
        .expect("the width dimension is retained");
    modal.set_dimension(width, "40");
    assert!((modal.status().unwrap().size_mm[0] - 40.).abs() < 1e-6);
    click_label(&ctx, &mut editor, &mut fixture.session, size, "Finish");
    let StockKind::Profile { width_mm, .. } = draft_stock(&editor).specification else {
        unreachable!()
    };
    assert!((width_mm - 40.).abs() < 1e-6);
    apply(&mut editor, &mut fixture.session).unwrap();
    // The dependent member follows its stock's edited section.
    let expected = (40. * 20. - 26. * 16.) * 200.;
    assert!((part_volume(&fixture.session, fixture.parts[2]) - expected).abs() < 1e-6);
    // Save and reopen keeps the owned sketch, its dimension and geometry.
    let saved = fixture.session.document().clone();
    let project = ProjectFile::new(saved.clone()).unwrap();
    assert!(
        project
            .capabilities()
            .contains(multicad_core::materials::SKETCH_PROFILE_CAPABILITY)
    );
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(reopened, saved);
    let reopened = Session::new(reopened).unwrap();
    assert!((part_volume(&reopened, fixture.parts[2]) - expected).abs() < 1e-6);
    // An opened outline cannot finish; the stock keeps its valid section.
    select(&mut editor, &fixture.session);
    render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    click_label(
        &ctx,
        &mut editor,
        &mut fixture.session,
        size,
        "Edit section sketch…",
    );
    render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    let modal = editor.section_editor().unwrap();
    let edge = modal
        .sketch()
        .curves
        .iter()
        .find(|c| {
            matches!(
                c.kind,
                multicad_core::constraint_sketch::CurveKind::Line { .. }
            )
        })
        .unwrap()
        .id;
    modal.select(Some(edge));
    modal.delete_selected();
    let error = modal.status().unwrap_err();
    assert!(error.contains("open"), "{error}");
    let (_, texts, _) = render(&ctx, &mut editor, &mut fixture.session, size, vec![]);
    assert!(
        texts
            .iter()
            .any(|(t, _)| t.contains("The section outline is open"))
    );
    click_label(&ctx, &mut editor, &mut fixture.session, size, "Finish");
    assert!(
        editor.section_editor().is_some(),
        "Finish is disabled for an open outline"
    );
    render(&ctx, &mut editor, &mut fixture.session, size, escape());
    assert!(editor.section_editor().is_none());
    assert!(
        !editor.dirty(),
        "cancelling an edit leaves the stored section"
    );
    assert_eq!(fixture.session.document(), &saved);
}

#[test]
fn material_editor_applies_independent_cut_and_surface_colors_and_restores_linked_hatch() {
    let mut s = Session::new(Document::new("Drawing colors").unwrap()).unwrap();
    let mut editor = editor(&s);
    editor.create(&s, 3);
    let linked = editor.draft.as_ref().unwrap().entity.id;
    apply(&mut editor, &mut s).unwrap();
    editor.create(&s, 0);
    let draft = editor.draft.as_mut().unwrap();
    let material = draft.entity.id;
    let EntityData::Material { color_rgba, .. } = draft.entity.data else {
        unreachable!()
    };
    let mut style = MaterialStyle::new(material);
    style.hatch = Some(LibraryRef::capture(s.document(), linked).unwrap());
    draft.style = Some((EntityId::new(), style));
    apply(&mut editor, &mut s).unwrap();
    editor.select(&s, s.document().get(material).unwrap().clone());

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1280., 1800.);
    for _ in 0..2 {
        render(&ctx, &mut editor, &mut s, size, vec![]);
    }
    assert!(!editor.dirty());
    click_label(&ctx, &mut editor, &mut s, size, "Customize cut faces");
    click_label(&ctx, &mut editor, &mut s, size, "Color visible surfaces");
    for (field, hex) in [
        ("Cut face hex color", "#176FA2"),
        ("Visible surface hex color", "#FAE399"),
    ] {
        click_label(&ctx, &mut editor, &mut s, size, field);
        for pressed in [true, false] {
            render(
                &ctx,
                &mut editor,
                &mut s,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::COMMAND,
                }],
            );
        }
        render(
            &ctx,
            &mut editor,
            &mut s,
            size,
            vec![egui::Event::Text(hex.into())],
        );
    }
    apply(&mut editor, &mut s).unwrap();
    let resolved = Resolver::new(s.document())
        .unwrap()
        .resolve_material(material)
        .unwrap();
    assert_eq!(resolved.appearance.color_rgba, color_rgba);
    let cut = resolved.hatch.unwrap();
    assert_eq!(cut.pattern, HatchPattern::Lines);
    assert_eq!(cut.color_rgb, Some([23, 111, 162]));
    let surface = resolved.drawing_surface.unwrap();
    assert_eq!(surface.pattern, HatchPattern::Solid);
    assert_eq!(surface.color_rgb, Some([250, 227, 153]));

    editor.select(&s, s.document().get(material).unwrap().clone());
    click_label(&ctx, &mut editor, &mut s, size, "Customize cut faces");
    apply(&mut editor, &mut s).unwrap();
    let resolved = Resolver::new(s.document())
        .unwrap()
        .resolve_material(material)
        .unwrap();
    assert_eq!(resolved.hatch, Some(HatchStyle::default()));
    assert_eq!(resolved.drawing_surface, Some(surface));
}

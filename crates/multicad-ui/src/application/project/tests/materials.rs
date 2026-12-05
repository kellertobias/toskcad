use super::*;
use multicad_core::materials::{LibraryDefinition, StockKind, read};
use std::{
    collections::BTreeSet,
    sync::Arc,
    time::{Duration, Instant},
};

fn native_app() -> (Application, egui::Context, egui::Vec2) {
    let (mut app, _) = app();
    app.set_model_backends(Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let size = egui::vec2(1360., 860.);
    for _ in 0..3 {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
    }
    (app, ctx, size)
}

#[test]
fn stock_drafts_keep_grouped_fields_help_and_fixed_actions_at_both_sizes() {
    const MATERIAL_HELP: &str =
        "Stock uses the color and appearance of its manufacturing material.";
    const CREATES_MATERIAL: &str = "Apply creates this material and the stock together.";
    let node = |out: &egui::FullOutput, label: &str| {
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let caption = update
            .nodes
            .iter()
            .find(|(_, n)| {
                if label.ends_with(" help") {
                    n.role() == egui::accesskit::Role::Button && n.label() == Some(label)
                } else {
                    n.role() == egui::accesskit::Role::Label && n.value() == Some(label)
                }
            })
            .unwrap_or_else(|| panic!("accessibility label {label}"));
        let (id, field) = if label.ends_with(" help") {
            caption
        } else {
            update
                .nodes
                .iter()
                .find(|(_, n)| n.labelled_by().contains(&caption.0))
                .unwrap_or_else(|| panic!("input labelled {label}"))
        };
        let b = field.bounds().unwrap();
        (
            *id,
            egui::Rect::from_min_max(
                egui::pos2(b.x0 as f32, b.y0 as f32),
                egui::pos2(b.x1 as f32, b.y1 as f32),
            ),
            field.is_disabled(),
        )
    };
    let text_clip = |out: &egui::FullOutput, message: &str| {
        out.shapes.iter().find_map(|clip| {
            let rect = clip.clip_rect.expand(1.);
            matches!(&clip.shape, egui::Shape::Text(text) if text.galley.text() == message && rect.contains_rect(text.visual_bounding_rect()))
                .then_some(rect)
        })
    };
    let contains = |out: &egui::FullOutput, message: &str| text_clip(out, message).is_some();
    let key_events = |key, modifiers| {
        [true, false]
            .map(|pressed| egui::Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            })
            .to_vec()
    };
    for size in [egui::vec2(1360., 860.), egui::vec2(1024., 600.)] {
        let mut app =
            Application::with_document(Box::new(Storage), Document::new("Stock form").unwrap())
                .unwrap();
        app.set_model_backends(Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let paint = |app: &mut Application| frame(&ctx, app, size, vec![]);
        let scroll = |app: &mut Application, amount| {
            frame(
                &ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(egui::pos2(size.x * 0.6, 380.)),
                    egui::Event::MouseWheel {
                        phase: egui::TouchPhase::Move,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0., amount),
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
            for _ in 0..18 {
                paint(app).drop_without_applying_deltas();
            }
        };
        let scroll_to = |app: &mut Application, heading: Option<&str>, last_field, bottom_room| {
            for _ in 0..24 {
                let out = paint(app);
                let visible = heading.is_none_or(|heading| contains(&out, heading))
                    && text_clip(&out, last_field).is_some_and(|clip| {
                        let (_, mut field, _) = node(&out, last_field);
                        field.max.y += bottom_room;
                        clip.contains_rect(field)
                    });
                out.drop_without_applying_deltas();
                if visible {
                    return;
                }
                scroll(app, -36.);
            }
            panic!("could not scroll to {last_field} with heading {heading:?} at {size:?}");
        };
        let replace = |app: &mut Application, label, value: &str| {
            let out = paint(app);
            let (_, rect, _) = node(&out, label);
            out.drop_without_applying_deltas();
            click_center(&ctx, app, size, rect.center());
            assert!(ctx.text_edit_focused(), "{label} focused at {size:?}");
            frame(
                &ctx,
                app,
                size,
                key_events(egui::Key::A, egui::Modifiers::COMMAND),
            )
            .drop_without_applying_deltas();
            frame(&ctx, app, size, vec![egui::Event::Text(value.into())])
                .drop_without_applying_deltas();
        };

        click(&ctx, &mut app, size, "Materials");
        click(&ctx, &mut app, size, "New panel stock");
        let out = paint(&mut app);
        let (_, definition_name, _) = node(&out, "Name");
        let (_, description, _) = node(&out, "Description");
        let (help_id, _, _) = node(&out, "Material help");
        assert!(contains(&out, "Definition"));
        assert!(contains(&out, CREATES_MATERIAL));
        assert!(!contains(&out, MATERIAL_HELP));
        assert_eq!(definition_name.x_range(), description.x_range());
        let (apply, enabled) = button(&out, "Apply");
        assert!(enabled);
        let discard = button(&out, "Discard").0;
        out.drop_without_applying_deltas();

        click_center(&ctx, &mut app, size, description.center());
        let out = frame(
            &ctx,
            &mut app,
            size,
            key_events(egui::Key::Tab, egui::Modifiers::NONE),
        );
        assert_eq!(
            out.platform_output.accesskit_update.as_ref().unwrap().focus,
            help_id
        );
        out.drop_without_applying_deltas();
        paint(&mut app).drop_without_applying_deltas();
        let out = paint(&mut app);
        assert!(contains(&out, MATERIAL_HELP));
        out.drop_without_applying_deltas();
        frame(
            &ctx,
            &mut app,
            size,
            key_events(egui::Key::Escape, egui::Modifiers::NONE),
        )
        .drop_without_applying_deltas();
        assert_eq!(app.tab, MATERIALS_TAB);

        // A validation message under Thickness pushes the Width input down.
        scroll_to(&mut app, Some("Stock dimensions"), "Width", 24.);
        let out = paint(&mut app);
        assert!(contains(&out, "Stock dimensions"));
        let update = out.platform_output.accesskit_update.as_ref().unwrap();
        let (stock_type_id, _) = update
            .nodes
            .iter()
            .find(|(_, n)| {
                n.role() == egui::accesskit::Role::Label && n.value() == Some("Stock type")
            })
            .expect("Stock type caption");
        let combo = update
            .nodes
            .iter()
            .find_map(|(_, n)| {
                (n.role() == egui::accesskit::Role::ComboBox && n.value() == Some("Panel"))
                    .then_some(n)
            })
            .expect("stock type chooser");
        assert!(combo.labelled_by().contains(stock_type_id));
        let bounds = combo.bounds().unwrap();
        let stock_type = egui::Rangef::new(bounds.x0 as f32, bounds.x1 as f32);
        for label in ["Thickness", "Length", "Width"] {
            let (_, field, _) = node(&out, label);
            assert_eq!(stock_type, field.x_range(), "{label} at {size:?}");
            assert!(out.shapes.iter().any(|clip| matches!(&clip.shape, egui::Shape::Text(text) if text.galley.text() == "mm" && field.contains_rect(text.visual_bounding_rect()) && clip.clip_rect.expand(1.).contains_rect(text.visual_bounding_rect()))), "visible {label} unit at {size:?}");
        }
        assert_eq!(button(&out, "Apply").0, apply);
        assert_eq!(button(&out, "Discard").0, discard);
        out.drop_without_applying_deltas();

        replace(&mut app, "Thickness", "abc");
        let out = paint(&mut app);
        let (_, width, _) = node(&out, "Width");
        assert!(contains(&out, "Enter a number"));
        assert!(contains(&out, "Enter valid values to see the sample."));
        assert_eq!(button(&out, "Apply"), (apply, false));
        out.drop_without_applying_deltas();
        click_center(&ctx, &mut app, size, width.center());
        let out = paint(&mut app);
        assert!(contains(&out, "abc"));
        out.drop_without_applying_deltas();
        click_center(&ctx, &mut app, size, apply.center());
        assert_eq!(app.current().session.revision(), 0);

        replace(&mut app, "Thickness", "25");
        let out = paint(&mut app);
        assert!(contains(&out, "2440 × 1220 × 25 mm"));
        assert_eq!(button(&out, "Apply"), (apply, true));
        out.drop_without_applying_deltas();
        click(&ctx, &mut app, size, "Apply");
        let doc = app.current().session.document();
        let panel = doc
            .entities()
            .find_map(|e| match read(e).ok().flatten() {
                Some(LibraryDefinition::Stock(s)) => Some(s),
                _ => None,
            })
            .unwrap();
        assert!(matches!(
            panel.specification,
            StockKind::Panel {
                thickness_mm: 25.,
                ..
            }
        ));
        assert!(matches!(
            doc.get(panel.material).unwrap().data,
            EntityData::Material { .. }
        ));
        assert_eq!(app.current().session.revision(), 1);

        click(&ctx, &mut app, size, "New metal sheet stock");
        scroll(&mut app, 900.);
        let out = paint(&mut app);
        assert!(contains(&out, CREATES_MATERIAL));
        assert!(contains(&out, "Steel"));
        assert!(contains(&out, "2000 × 1000 × 1 mm"));
        out.drop_without_applying_deltas();
        scroll_to(&mut app, None, "K factor", 0.);
        replace(&mut app, "K factor", "1.25");
        scroll(&mut app, -90.);
        let out = paint(&mut app);
        let error = contains(&out, "Enter a value from 0 to 1");
        let actions = (button(&out, "Apply"), button(&out, "Discard"));
        out.drop_without_applying_deltas();
        assert!(error, "K factor error at {size:?}");
        assert_eq!(actions, ((apply, false), (discard, true)));
        click(&ctx, &mut app, size, "Discard");
        assert_eq!(app.current().session.revision(), 1);
        assert!(!app.current().sketch.material_library().dirty());
    }
}
#[test]
fn project_buttons_create_shared_definitions_with_one_apply_each() {
    let (mut app, ctx, size) = native_app();
    let before_ids: BTreeSet<_> = app
        .current()
        .session
        .document()
        .entities()
        .map(|e| e.id)
        .collect();
    let revision = app.current().session.revision();
    click(&ctx, &mut app, size, "Materials");
    assert_eq!(app.mode, Mode::Parameters);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Materials"
    );
    assert!(egui::PanelState::load(&ctx, egui::Id::new("project-material-ribbon")).is_some());
    assert!(egui::PanelState::load(&ctx, egui::Id::new("parameters-metadata")).is_none());
    assert!(egui::PanelState::load(&ctx, egui::Id::new("project-material-tree")).is_some());
    assert!(egui::PanelState::load(&ctx, egui::Id::new("project-material-preview")).is_some());
    for (i, label) in ["New material", "New metal sheet stock", "New profile stock"]
        .into_iter()
        .enumerate()
    {
        click(&ctx, &mut app, size, label);
        assert!(app.current().pending_edits());
        assert!(!app.enabled(Command::Save));
        assert!(!app.enabled(Command::Undo));
        assert!(!app.enabled(Command::Mode(Mode::Model)));
        click(&ctx, &mut app, size, "Apply");
        assert_eq!(app.current().session.revision(), revision + i as u64 + 1);
        assert!(!app.current().sketch.material_library().dirty());
    }
    assert_eq!(app.current().session.revision(), revision + 3);
    let created: Vec<_> = app
        .current()
        .session
        .document()
        .entities()
        .filter(|e| !before_ids.contains(&e.id))
        .collect();
    assert_eq!(
        created.len(),
        4,
        "the authored material, a shared Steel material and two stocks"
    );
    let material = created
        .iter()
        .find(|e| e.name == "Steel" && matches!(e.data, EntityData::Material { .. }))
        .unwrap()
        .id;
    let mut kinds = BTreeSet::new();
    let mut profile = None;
    for e in created {
        if let Some(LibraryDefinition::Stock(stock)) = read(e).unwrap() {
            assert_eq!(stock.material, material);
            match stock.specification {
                StockKind::Sheet { thickness_mm, .. } => {
                    assert_eq!(thickness_mm, 1.);
                    kinds.insert("sheet");
                }
                StockKind::Profile {
                    width_mm,
                    height_mm,
                    wall_mm,
                    ..
                } => {
                    assert_eq!((width_mm, height_mm, wall_mm), (30., 30., Some(2.)));
                    kinds.insert("profile");
                    profile = Some(e.id);
                }
                _ => panic!("wrong Project stock kind"),
            }
        }
    }
    assert_eq!(kinds, BTreeSet::from(["sheet", "profile"]));
    let profile = profile.unwrap();
    app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert!(app.current().session.document().get(profile).is_none());
    app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert!(app.current().session.document().get(profile).is_some());
}

#[test]
fn companion_material_color_has_an_inline_swatch_and_hex_input_for_panel_and_profile_stock() {
    use egui::accesskit::{Action, Role};

    fn paints_swatch(shape: &egui::Shape, center: egui::Pos2, color: egui::Color32) -> bool {
        match shape {
            egui::Shape::Rect(rect) => rect.fill == color && rect.rect.contains(center),
            egui::Shape::Vec(children) => children
                .iter()
                .any(|shape| paints_swatch(shape, center, color)),
            _ => false,
        }
    }

    let bounds = |node: &egui::accesskit::Node| {
        let b = node.bounds().unwrap();
        egui::Rect::from_min_max(
            egui::pos2(b.x0 as f32, b.y0 as f32),
            egui::pos2(b.x1 as f32, b.y1 as f32),
        )
    };
    let swatch_has_color = |out: &egui::FullOutput, swatch: egui::Rect| {
        let center = swatch.center();
        out.shapes.iter().any(|clip| {
            clip.clip_rect.contains(center)
                && paints_swatch(
                    &clip.shape,
                    center,
                    egui::Color32::from_rgb(0x31, 0x6B, 0xA4),
                )
        })
    };

    for action in ["New panel stock", "New profile stock"] {
        let document = Document::new(action).unwrap();
        let mut app = Application::with_document(Box::new(Storage), document.clone()).unwrap();
        app.pending_files.clear();
        app.set_model_backends(Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let size = egui::vec2(1360., 860.);
        click(&ctx, &mut app, size, "Materials");
        click(&ctx, &mut app, size, action);

        let out = frame(&ctx, &mut app, size, vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let (_, hex) = nodes
            .iter()
            .find(|(_, node)| node.role() == Role::TextInput && node.label() == Some("Hex color"))
            .unwrap_or_else(|| panic!("{action} must expose an editable Hex color input"));
        let (_, swatch) = nodes
            .iter()
            .find(|(_, node)| {
                matches!(node.role(), Role::Button | Role::ColorWell)
                    && node.label() == Some("Choose color")
            })
            .unwrap_or_else(|| panic!("{action} must expose a Choose color swatch"));
        assert!(!hex.is_disabled() && !hex.is_read_only());
        assert!(!swatch.is_disabled() && swatch.supports_action(Action::Click));
        assert!(
            hex.labelled_by().is_empty(),
            "the accessible name belongs to the field without a separate caption"
        );
        assert!(
            !nodes.iter().any(|(_, node)| {
                (node.role() == Role::Label
                    && matches!(
                        node.value(),
                        Some("Material color" | "Hex color" | "Choose color")
                    ))
                    || matches!(node.label(), Some("RGB" | "Hex"))
            }),
            "{action} color row should have no caption or mode toggle"
        );
        let (hex, swatch) = (bounds(hex), bounds(swatch));
        let material_name = nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::Label && node.value() == Some("Manufacturing material (new)")
            })
            .map(|(_, node)| bounds(node))
            .expect("manufacturing material name caption");
        assert!(
            (hex.center().y - swatch.center().y).abs() <= 0.5
                && (swatch.right() <= hex.left() || hex.right() <= swatch.left()),
            "{action} color controls must sit side by side on one centered row: {hex:?}, {swatch:?}"
        );
        assert!(material_name.top() >= hex.bottom());
        assert!(!swatch_has_color(&out, swatch));
        out.drop_without_applying_deltas();

        click_center(&ctx, &mut app, size, hex.center());
        assert!(
            ctx.text_edit_focused(),
            "{action} Hex color should take focus"
        );
        let select_all = [true, false]
            .map(|pressed| egui::Event::Key {
                key: egui::Key::A,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::COMMAND,
            })
            .to_vec();
        frame(&ctx, &mut app, size, select_all).drop_without_applying_deltas();
        frame(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::Text("#316BA4".into())],
        )
        .drop_without_applying_deltas();

        let out = frame(&ctx, &mut app, size, vec![]);
        assert!(
            swatch_has_color(&out, swatch),
            "{action} swatch should paint the typed color before Apply"
        );
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.label() == Some("Hex color")
                    && node.value() == Some("#316BA4"))
        );
        out.drop_without_applying_deltas();
        assert_eq!(app.current().session.document(), &document);

        click(&ctx, &mut app, size, "Apply");
        let session = &app.current().session;
        assert_eq!(session.revision(), 1);
        let document = session.document();
        let stock = document
            .entities()
            .find_map(|entity| match read(entity).unwrap() {
                Some(LibraryDefinition::Stock(stock)) => Some(stock),
                _ => None,
            })
            .expect("applied stock");
        assert!(matches!(
            (action, stock.specification),
            ("New panel stock", StockKind::Panel { .. })
                | ("New profile stock", StockKind::Profile { .. })
        ));
        assert!(matches!(
            document.get(stock.material).unwrap().data,
            EntityData::Material {
                color_rgba: [0x31, 0x6B, 0xA4, 255],
                ..
            }
        ));
    }
}

#[test]
fn stock_appearance_is_shared_in_material_configuration_and_legacy_patterns_reopen() {
    use multicad_core::{
        materials::{Resolver, StockAppearance, StockPattern, stock_appearance},
        project_file::{self, FileLimits, ProjectFile},
    };

    const MATERIAL: &str = "Shared finish";
    const APPEARANCE: &str = "Stock appearance";
    const STOCK_EDITOR: &str = "Edit material: Shared finish";
    let size = egui::vec2(1360., 1800.);
    let open = |document| {
        let mut app = Application::with_document(Box::new(Storage), document).unwrap();
        app.pending_files.clear();
        app.set_model_backends(Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        click(&ctx, &mut app, size, "Materials");
        (app, ctx)
    };
    let text_y = |out: &egui::FullOutput, label: &str| {
        out.shapes.iter().find_map(|painted| match &painted.shape {
            egui::Shape::Text(text)
                if text.galley.text() == label
                    && painted
                        .clip_rect
                        .expand(1.)
                        .contains_rect(text.visual_bounding_rect()) =>
            {
                Some(text.pos.y)
            }
            _ => None,
        })
    };
    let access_bounds = |out: &egui::FullOutput, label: &str, left_only| {
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                let bounds = node.bounds()?;
                if node.label() != Some(label)
                    || node.is_disabled()
                    || (left_only && bounds.x1 >= f64::from(size.x * 0.3))
                {
                    return None;
                }
                Some(egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                ))
            })
    };
    let press = |ctx: &egui::Context, app: &mut Application, label: &str, left_only| {
        let out = frame(ctx, app, size, vec![]);
        let rect = access_bounds(&out, label, left_only);
        out.drop_without_applying_deltas();
        click_center(
            ctx,
            app,
            size,
            rect.unwrap_or_else(|| panic!("missing {label} control"))
                .center(),
        );
    };
    let appearance_field = |out: &egui::FullOutput, expected: &str| {
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let caption = nodes.iter().find_map(|(id, node)| {
            (node.value() == Some(APPEARANCE) && node.role() == egui::accesskit::Role::Label)
                .then_some(*id)
        })?;
        nodes.iter().find_map(|(_, node)| {
            let bounds = node.bounds()?;
            (node.role() == egui::accesskit::Role::ComboBox
                && node.value() == Some(expected)
                && node.labelled_by().contains(&caption))
            .then(|| {
                egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                )
            })
        })
    };
    let apply = |ctx: &egui::Context, app: &mut Application| {
        let previous = app.current().session.revision();
        click(ctx, app, size, "Apply");
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.current().session.revision() == previous {
            assert!(
                Instant::now() < deadline,
                "material Apply timed out: {}",
                app.message
            );
            frame(ctx, app, size, vec![]).drop_without_applying_deltas();
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(app.current().session.revision(), previous + 1);
    };

    let material = Entity::new(
        MATERIAL,
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [142, 110, 82, 255],
            section_hatch: None,
        },
    );
    let mut document = Document::new("Shared material stock appearance").unwrap();
    document.insert(material.clone()).unwrap();
    let (mut app, ctx) = open(document.clone());
    click(&ctx, &mut app, size, "New material");
    let out = frame(&ctx, &mut app, size, vec![]);
    assert!(appearance_field(&out, "Material color").is_some());
    out.drop_without_applying_deltas();
    click(&ctx, &mut app, size, "Discard");
    assert_eq!(app.current().session.document(), &document);

    for (action, dimension) in [
        ("New panel stock", "Thickness"),
        ("New profile stock", "Stock length"),
    ] {
        click(&ctx, &mut app, size, action);
        let out = frame(&ctx, &mut app, size, vec![]);
        let default_material = if action == "New panel stock" {
            "Wood"
        } else {
            "Steel"
        };
        let dropdown = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::ComboBox
                    && node.value() == Some(default_material))
                .then(|| node.bounds())
                .flatten()
            })
            .expect("stock manufacturing material picker");
        out.drop_without_applying_deltas();
        click_center(
            &ctx,
            &mut app,
            size,
            egui::pos2(
                ((dropdown.x0 + dropdown.x1) * 0.5) as f32,
                ((dropdown.y0 + dropdown.y1) * 0.5) as f32,
            ),
        );
        let out = frame(&ctx, &mut app, size, vec![]);
        let option = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter_map(|(_, node)| {
                (node.label() == Some(MATERIAL))
                    .then(|| node.bounds())
                    .flatten()
            })
            .max_by(|a, b| a.x0.total_cmp(&b.x0))
            .expect("authored material in the stock picker");
        out.drop_without_applying_deltas();
        click_center(
            &ctx,
            &mut app,
            size,
            egui::pos2(
                ((option.x0 + option.x1) * 0.5) as f32,
                ((option.y0 + option.y1) * 0.5) as f32,
            ),
        );
        let out = frame(&ctx, &mut app, size, vec![]);
        assert!(text_y(&out, "Stock dimensions").is_some());
        assert!(text_y(&out, dimension).is_some(), "{action}: {dimension}");
        assert!(
            text_y(&out, APPEARANCE).is_none(),
            "{action} must use its associated material's appearance"
        );
        assert!(
            out.platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .all(|(_, node)| node.label() != Some(APPEARANCE)
                    && node.value() != Some(APPEARANCE))
        );
        out.drop_without_applying_deltas();
        apply(&ctx, &mut app);
    }
    let created = app.current().session.document().clone();
    let stocks = ["Panel", "Profile"].map(|kind| {
        created
            .entities()
            .find_map(|entity| {
                let Some(LibraryDefinition::Stock(stock)) = read(entity).unwrap() else {
                    return None;
                };
                let expected = match stock.specification {
                    StockKind::Panel { .. } => "Panel",
                    StockKind::Profile { .. } => "Profile",
                    _ => return None,
                };
                (expected == kind).then(|| {
                    assert_eq!(stock.material, material.id);
                    (entity.id, entity.name.clone())
                })
            })
            .expect("created stock on the shared material")
    });
    assert_eq!(
        created
            .entities()
            .filter(|entity| matches!(entity.data, EntityData::Material { .. }))
            .count(),
        1
    );

    // Both old records are authored on stocks under the same material.
    // The .tcd opening path must preserve the differing patterns before any edit.
    let mut legacy = created;
    for ((id, _), pattern) in stocks.iter().zip([StockPattern::Osb, StockPattern::Esb]) {
        legacy
            .insert(
                LibraryDefinition::StockAppearance(StockAppearance {
                    stock: *id,
                    pattern,
                })
                .entity(EntityId::new(), "Legacy stock appearance")
                .unwrap(),
            )
            .unwrap();
    }
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(legacy.clone()).unwrap(),
        &mut bytes,
        FileLimits::default(),
    )
    .unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let (mut app, ctx) = open(reopened.document);
    assert_eq!(app.current().session.document(), &legacy);
    for category in ["Panel stock", "Profile stock"] {
        press(&ctx, &mut app, category, true);
    }
    let verify_samples = |app: &mut Application, expected: [StockPattern; 2]| {
        for ((id, label), pattern) in stocks.iter().zip(expected) {
            press(&ctx, app, label, true);
            let out = frame(&ctx, app, size, vec![]);
            if pattern == StockPattern::MaterialColor {
                assert!(!out.shapes.iter().any(|painted| matches!(
                    &painted.shape, egui::Shape::Text(text) if text.galley.text().starts_with("3D appearance:")
                )));
            } else {
                let expected_label = format!("3D appearance: {}", pattern.label());
                assert!(
                    text_y(&out, expected_label.as_str()).is_some(),
                    "{label} must show {expected_label}"
                );
            }
            assert_eq!(
                Resolver::new(app.current().session.document())
                    .unwrap()
                    .stock_pattern(*id),
                pattern
            );
            out.drop_without_applying_deltas();
        }
    };
    verify_samples(&mut app, [StockPattern::Osb, StockPattern::Esb]);

    press(&ctx, &mut app, STOCK_EDITOR, false);
    let out = frame(&ctx, &mut app, size, vec![]);
    let section = text_y(&out, "Appearance and hatch").unwrap();
    let color = text_y(&out, "Appearance color").unwrap();
    let selector = appearance_field(&out, "Use saved stock appearances").unwrap();
    assert!(color > section && selector.y > section);
    out.drop_without_applying_deltas();
    click_center(&ctx, &mut app, size, selector);
    press(&ctx, &mut app, "Plywood", false);
    assert_eq!(app.current().session.document(), &legacy);
    apply(&ctx, &mut app);
    verify_samples(&mut app, [StockPattern::Plywood; 2]);

    press(&ctx, &mut app, STOCK_EDITOR, false);
    let out = frame(&ctx, &mut app, size, vec![]);
    let selector = appearance_field(&out, "Plywood").unwrap();
    out.drop_without_applying_deltas();
    click_center(&ctx, &mut app, size, selector);
    press(&ctx, &mut app, "Material color", false);
    apply(&ctx, &mut app);
    verify_samples(&mut app, [StockPattern::MaterialColor; 2]);
    for ((id, _), pattern) in stocks.iter().zip([StockPattern::Osb, StockPattern::Esb]) {
        let (_, authored) = stock_appearance(app.current().session.document(), *id)
            .unwrap()
            .unwrap();
        assert_eq!(authored.pattern, pattern);
    }

    press(&ctx, &mut app, STOCK_EDITOR, false);
    let out = frame(&ctx, &mut app, size, vec![]);
    let selector = appearance_field(&out, "Material color").unwrap();
    out.drop_without_applying_deltas();
    click_center(&ctx, &mut app, size, selector);
    press(&ctx, &mut app, "Use saved stock appearances", false);
    apply(&ctx, &mut app);
    verify_samples(&mut app, [StockPattern::Osb, StockPattern::Esb]);
}

#[test]
fn project_material_draft_discard_is_neutral_and_cannot_be_hidden_by_mode_or_parameter_commands() {
    let (mut app, ctx, size) = native_app();
    let before = app.current().session.document().clone();
    click(&ctx, &mut app, size, "Materials");
    click(&ctx, &mut app, size, "New metal sheet stock");
    assert!(
        app.invoke(Command::Mode(Mode::Model), &[], Channel::Ui)
            .is_err()
    );
    assert!(
        app.invoke(Command::Parameter, &["test", "mm", "20"], Channel::Ui)
            .is_err()
    );
    assert_eq!(app.mode, Mode::Parameters);
    assert_eq!(app.tab, MATERIALS_TAB);
    assert_eq!(app.current().session.document(), &before);
    click(&ctx, &mut app, size, "Discard");
    assert_eq!(app.current().session.document(), &before);
    assert!(!app.current().pending_edits());
    click(&ctx, &mut app, size, "Parameters");
    assert_eq!(app.tab, PARAMETERS_TAB);
}
#[test]
fn legacy_model_materials_recall_routes_to_the_project_catalog_without_source_changes() {
    let (mut app, _, _) = native_app();
    let before = app.current().session.document().clone();
    app.current_mut().view = crate::recent_projects::RecentView {
        mode: Mode::Model,
        workspace: "Materials".into(),
        ..Default::default()
    };
    app.restore_current_view();
    assert_eq!(app.mode, Mode::Parameters);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Materials"
    );
    assert!(
        !app.registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .any(|t| t.title == "Materials")
    );
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(
        app.registry.parse_line("materials").unwrap().0,
        Command::Extension("materials")
    );
}

#[test]
fn compact_material_rows_keep_the_selected_definition_and_draft_through_resize() {
    let (mut app, ctx, _) = native_app();
    let material = Entity::new(
        "Birch ply definition",
        EntityData::Material {
            density_kg_m3: Some(700.),
            color_rgba: [160, 170, 180, 255],
            section_hatch: None,
        },
    );
    let revision = app.current().session.revision();
    app.current_mut()
        .session
        .apply(multicad_core::commands::Request {
            expected_revision: revision,
            actor: Actor::local(Channel::Ui),
            label: "Add material fixture".into(),
            edits: vec![multicad_core::document::Mutation::Insert(material.clone())],
        })
        .unwrap();
    let before = app.current().session.document().clone();
    let size = egui::vec2(1024., 600.);
    click(&ctx, &mut app, size, "Materials");

    let click_at = |app: &mut Application, point: egui::Pos2| {
        for pressed in [true, false] {
            frame(
                &ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
    };
    let painted = |app: &mut Application, label| {
        let out = frame(&ctx, app, size, vec![]);
        let rect = out
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    let rect = egui::Rect::from_min_size(text.pos, text.galley.size());
                    shape.clip_rect.contains_rect(rect).then_some(rect)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing unclipped compact Material control: {label}"));
        out.drop_without_applying_deltas();
        rect
    };
    let entry = painted(&mut app, material.name.as_str());
    assert!(
        entry.left() < size.x * 0.3,
        "definition belongs in the left tree"
    );
    click_at(&mut app, entry.center());

    let out = frame(&ctx, &mut app, size, vec![]);
    let name = out
        .shapes
        .iter()
        .filter_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            (text.galley.text() == material.name
                && text.pos.x > size.x * 0.3
                && text.pos.x < size.x * 0.7)
                .then(|| {
                    egui::pos2(
                        text.pos.x + text.galley.size().x + 6.,
                        text.pos.y + text.galley.size().y * 0.5,
                    )
                })
        })
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .expect("compact Material Name field");
    out.drop_without_applying_deltas();
    click_at(&mut app, name);
    assert!(ctx.text_edit_focused());
    for (frame_size, key, text) in [
        (size, egui::Key::Space, " "),
        (size, egui::Key::Q, "q"),
        (egui::vec2(1360., 860.), egui::Key::R, "r"),
        (size, egui::Key::E, "e"),
    ] {
        let out = frame(
            &ctx,
            &mut app,
            frame_size,
            vec![
                egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
                egui::Event::Text(text.into()),
            ],
        );
        out.drop_without_applying_deltas();
        assert!(
            ctx.text_edit_focused(),
            "the Name field lost focus while typing {text:?}"
        );
        assert!(!app.current().sketch.material_library().pending());
    }
    painted(&mut app, "Birch ply definition qre");
    let label = painted(&mut app, "Density (kg/m³)");
    click_at(&mut app, label.center());
    assert!(app.current().sketch.material_library().dirty());
    assert_eq!(app.current().session.document(), &before);

    for size in [egui::vec2(1360., 860.), size] {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
        assert!(app.current().sketch.material_library().dirty());
        assert_eq!(app.current().session.document(), &before);
    }
    click(&ctx, &mut app, size, "Discard");
    assert!(!app.current().sketch.material_library().dirty());
    assert_eq!(app.current().session.document(), &before);
}

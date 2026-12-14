//! Full application transition from target acquisition to a model Inspector.
use super::*;
use crate::{
    modeling::{ModelingTool, native_fixture::NativeBackend},
    viewport::BackendFactory,
};
use multicad_core::model::{self, PrimitiveParameters, PrimitiveRequest};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
struct Storage;
impl DocumentStorage for Storage {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("unused".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("unused".into())
    }
}
fn frame(
    ctx: &egui::Context,
    app: &mut Application,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            focused: true,
            ..Default::default()
        },
        |ui| app.show(ui),
    )
}
fn click(ctx: &egui::Context, app: &mut Application, size: egui::Vec2, label: &str) {
    let out = frame(ctx, app, size, vec![]);
    let position = out
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find_map(|(_, n)| {
            (n.label() == Some(label))
                .then(|| n.bounds())
                .flatten()
                .map(|b| egui::pos2(((b.x0 + b.x1) * 0.5) as f32, ((b.y0 + b.y1) * 0.5) as f32))
        })
        .or_else(|| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
        })
        .unwrap_or_else(|| panic!("Missing {label}"));
    out.drop_without_applying_deltas();
    for pressed in [true, false] {
        frame(
            ctx,
            app,
            size,
            vec![
                egui::Event::PointerMoved(position),
                egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        )
        .drop_without_applying_deltas();
    }
}

#[test]
fn active_model_inspector_heading_replaces_idle_heading_in_place() {
    for (size, width) in [
        (egui::vec2(1024., 600.), 180.),
        (egui::vec2(1360., 860.), 250.),
    ] {
        let mut app = Application::with_document(
            Box::new(Storage),
            Document::new("Inspector heading").unwrap(),
        )
        .unwrap();
        app.pending_files.clear();
        app.set_model_backends(Arc::new(|| Box::new(NativeBackend::new())));
        app.mode = Mode::Model;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("source-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size.x - width, 0.),
                        size.to_pos2(),
                    ),
                },
            );
        });

        for (tool, title) in [
            (ModelingTool::Gear, "Gear"),
            (ModelingTool::Sheet, "Create sheet part"),
        ] {
            let command = Command::Modeling(tool);
            app.tab = app.workbench_tab(Mode::Model, command);
            frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
            let heading = |app: &mut Application, expected: &str| {
                let out = frame(&ctx, app, size, vec![]);
                let viewport = app.current().sketch.viewport_rect.unwrap();
                let labels: Vec<_> = out
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(text)
                            if text.pos.x >= viewport.right()
                                && ["Inspector", title].contains(&text.galley.text())
                                && shape.clip_rect.intersects(text.visual_bounding_rect()) =>
                        {
                            Some(text)
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(
                    labels
                        .iter()
                        .map(|text| text.galley.text())
                        .collect::<Vec<_>>(),
                    [expected],
                    "right Inspector for {tool:?} at {size:?}"
                );
                let text = labels[0];
                let appearance = (
                    text.pos,
                    text.galley.job.sections[0].format.clone(),
                    text.fallback_color,
                );
                out.drop_without_applying_deltas();
                appearance
            };

            let idle = heading(&mut app, "Inspector");
            app.invoke(command, &[], Channel::Ui).unwrap();
            assert!(app.current().sketch.model_active());
            assert_eq!(heading(&mut app, title), idle, "{tool:?} at {size:?}");

            click(&ctx, &mut app, size, "Cancel");
            assert!(!app.current().sketch.model_active());
            assert_eq!(heading(&mut app, "Inspector"), idle);
            assert_eq!(app.current().session.revision(), 0);
        }
    }
}

#[test]
fn model_tree_heading_actions_and_sources_match_the_application_sidebar_layout() {
    use super::ui_harness::Harness;
    use multicad_core::document::Entity;

    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let mut footer_at = None;
        for rows in [2, 48] {
            let mut document = Document::new("Model tree layout fixture").unwrap();
            for index in 0..rows {
                document
                    .insert(Entity::new(
                        format!("Tree row {index:02}"),
                        EntityData::Group {},
                    ))
                    .unwrap();
            }
            document
                .insert(Entity::new(
                    "Datum witness",
                    EntityData::Plane {
                        origin_mm: [0.; 3],
                        normal: [0., 0., 1.],
                        anchor: None,
                    },
                ))
                .unwrap();
            let mut h = Harness::with_size(document.clone(), size);
            h.ctx.all_styles_mut(|style| {
                style.interaction.tooltip_delay = 0.;
                style.interaction.show_tooltips_only_when_still = false;
            });
            let read = |h: &mut Harness| {
                let viewport = h.app.current().sketch.viewport_rect.unwrap();
                let out = h.render(vec![]);
                let heading = |label, left| {
                    out.shapes
                        .iter()
                        .find_map(|painted| match &painted.shape {
                            egui::Shape::Text(text)
                                if text.galley.text() == label
                                    && if left {
                                        text.pos.x < viewport.left()
                                    } else {
                                        text.pos.x >= viewport.right()
                                    }
                                    && painted
                                        .clip_rect
                                        .intersects(text.visual_bounding_rect()) =>
                            {
                                Some(text)
                            }
                            _ => None,
                        })
                        .unwrap_or_else(|| panic!("missing {label} panel heading at {size:?}"))
                };
                let model = heading("Model", true);
                let inspector = heading("Inspector", false);
                assert_eq!(
                    model.galley.job.sections[0].format,
                    inspector.galley.job.sections[0].format
                );
                assert_eq!(model.fallback_color, inspector.fallback_color);
                let underline = |title: &egui::epaint::TextShape, left| {
                    out.shapes
                        .iter()
                        .filter_map(|painted| match painted.shape {
                            egui::Shape::LineSegment {
                                points: [a, b],
                                stroke,
                            } if (a.y - b.y).abs() < 0.1
                                && (b.x - a.x).abs() > 80.
                                && a.y > title.pos.y
                                && if left {
                                    b.x <= viewport.left()
                                } else {
                                    a.x >= viewport.right()
                                } =>
                            {
                                Some((a.y - title.pos.y, stroke))
                            }
                            _ => None,
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .expect("the divider just under the panel heading")
                };
                let (model_gap, model_stroke) = underline(model, true);
                let (inspector_gap, inspector_stroke) = underline(inspector, false);
                assert_eq!(model_stroke, inspector_stroke);
                assert!((model_gap - inspector_gap).abs() <= 1.);

                let control = |label, role| {
                    let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                    let (node, bounds) = tree
                        .nodes
                        .iter()
                        .find_map(|(_, node)| {
                            let bounds = node.bounds()?;
                            (node.label() == Some(label)
                                && node.role() == role
                                && bounds.x1 <= f64::from(viewport.left()))
                            .then_some((node, bounds))
                        })
                        .unwrap_or_else(|| panic!("missing accessible {label} in Model"));
                    assert!(!node.is_disabled(), "{label} should be available");
                    (
                        egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        ),
                        node.toggled(),
                    )
                };
                let assembly = control("Create Assembly", egui::accesskit::Role::Button).0;
                let group = control("Create group", egui::accesskit::Role::Button).0;
                for icon in [assembly, group] {
                    assert!((icon.width() - 24.).abs() <= 1. && (icon.height() - 24.).abs() <= 1.);
                }
                let sources = control("Show sources", egui::accesskit::Role::CheckBox);
                assert!(
                    (viewport.bottom() - sources.0.bottom()).abs() <= 32.,
                    "Show sources must sit near the bottom of the tree"
                );
                let visible_rows: Vec<_> = out
                    .shapes
                    .iter()
                    .filter_map(|painted| match &painted.shape {
                        egui::Shape::Text(text)
                            if text.galley.text().starts_with("Tree row ")
                                && painted.clip_rect.intersects(text.visual_bounding_rect()) =>
                        {
                            Some(text.galley.text().to_owned())
                        }
                        _ => None,
                    })
                    .collect();
                out.drop_without_applying_deltas();
                (sources, [assembly, group], visible_rows)
            };

            let (sources, icons, before) = read(&mut h);
            assert_eq!(sources.1, Some(egui::accesskit::Toggled::False));
            if rows > 2 {
                assert_eq!(footer_at, Some(sources.0));
                assert!(!before.is_empty());
                h.frame(vec![
                    egui::Event::PointerMoved(egui::pos2(sources.0.center().x, size.y * 0.60)),
                    egui::Event::MouseWheel {
                        phase: egui::TouchPhase::Move,
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0., -360.),
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
                for _ in 0..12 {
                    h.frame(vec![]);
                }
                let (scrolled, _, after) = read(&mut h);
                assert!(
                    !after.is_empty() && after != before,
                    "the long tree must actually scroll"
                );
                assert_eq!(
                    scrolled.0, sources.0,
                    "scrolling the rows must leave Show sources in place"
                );
            } else {
                footer_at = Some(sources.0);
                let idle = h.texts();
                assert!(!idle.iter().any(|text| {
                    ["Create Assembly", "Create group", "Datum witness"].contains(&text.as_str())
                }));
                for (icon, label, example) in [
                    (icons[0], "Create Assembly", "hinge"),
                    (icons[1], "Create group", "reference sketches"),
                ] {
                    h.frame(vec![egui::Event::PointerMoved(icon.center())]);
                    assert!(
                        h.texts().iter().any(|text| text == label),
                        "{label} tooltip missing"
                    );
                    assert!(
                        h.texts().iter().any(|text| text.contains(example)),
                        "{label} example missing"
                    );
                    h.frame(vec![egui::Event::PointerGone]);
                    h.frame(vec![]);
                }
                for (index, label, title) in [
                    (0, "Create Assembly", "Create Assembly"),
                    (1, "Create group", "New group"),
                ] {
                    // Settle hit testing after the preceding Inspector draft closes.
                    h.frame(vec![egui::Event::PointerGone]);
                    h.frame(vec![]);
                    let (_, current_icons, _) = read(&mut h);
                    h.click_at(current_icons[index].center());
                    let out = h.render(vec![]);
                    let right = h.app.current().sketch.viewport_rect.unwrap().right();
                    let painted_inspector: Vec<_> = out
                        .shapes
                        .iter()
                        .filter_map(|painted| match &painted.shape {
                            egui::Shape::Text(text)
                                if text.pos.x >= right
                                    && painted
                                        .clip_rect
                                        .intersects(text.visual_bounding_rect()) =>
                            {
                                Some(text.galley.text().to_owned())
                            }
                            _ => None,
                        })
                        .collect();
                    out.drop_without_applying_deltas();
                    assert!(painted_inspector.iter().any(|text| {
                        text.contains(["reusable component", "same component"][index])
                    }));
                    assert!(
                        painted_inspector.iter().any(|text| text == title),
                        "{label} should open {title}; painted Inspector text: {painted_inspector:?}"
                    );
                    assert_eq!(h.app.current().session.document(), &document);
                    h.click_label("Cancel");
                }
                h.click_at(sources.0.center());
                assert!(h.texts().iter().any(|text| text == "Datum witness"));
                let (checked, _, _) = read(&mut h);
                assert_eq!(checked, (sources.0, Some(egui::accesskit::Toggled::True)));
            }
            assert_eq!(h.revision(), 0);
            assert_eq!(h.app.current().session.document(), &document);
        }
    }
}

#[test]
fn compact_box_help_preserves_tab_order_and_owns_only_its_escape() {
    let size = egui::vec2(1024., 600.);
    let mut app =
        Application::with_document(Box::new(Storage), Document::new("Inspector help").unwrap())
            .unwrap();
    app.set_model_backends(Arc::new(|| Box::new(NativeBackend::new())));
    app.mode = Mode::Model;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    app.invoke(Command::Modeling(ModelingTool::Box), &[], Channel::Ui)
        .unwrap();
    let workbench = app.tab;
    let before = app.current().session.document().clone();
    let until = Instant::now() + Duration::from_secs(5);
    let ready = loop {
        let out = frame(&ctx, &mut app, size, vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        if nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Apply") && !n.is_disabled())
        {
            break out;
        }
        out.drop_without_applying_deltas();
        assert!(Instant::now() < until, "Box native preview");
        std::thread::sleep(Duration::from_millis(1));
    };
    let nodes = ready
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .clone();
    ready.drop_without_applying_deltas();
    let (help_id, help) = nodes
        .iter()
        .find(|(_, n)| n.label() == Some("Dimensions help"))
        .unwrap();
    let help_id = *help_id;
    let message = help.description().unwrap().to_owned();
    let bounds = help.bounds().unwrap();
    let point = egui::pos2(
        ((bounds.x0 + bounds.x1) * 0.5) as f32,
        ((bounds.y0 + bounds.y1) * 0.5) as f32,
    );
    let width = nodes
        .iter()
        .find(|(_, n)| {
            n.labelled_by().iter().any(|label| {
                nodes
                    .iter()
                    .any(|(id, n)| id == label && n.label().or(n.value()) == Some("Width along U"))
            })
        })
        .unwrap()
        .0;

    let key = |key, modifiers| {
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
    let step = |app: &mut Application, events| {
        let out = frame(&ctx, app, size, events);
        let focus = out.platform_output.accesskit_update.as_ref().unwrap().focus;
        let shown = out.shapes.iter().any(
            |shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.text() == message),
        );
        out.drop_without_applying_deltas();
        (focus, shown)
    };
    let settle = |app: &mut Application| {
        step(app, vec![]);
        step(app, vec![])
    };
    let no_modifiers = egui::Modifiers::NONE;
    let hover = || vec![egui::Event::PointerMoved(point)];
    let escape = || key(egui::Key::Escape, no_modifiers);
    let tab = |modifiers| key(egui::Key::Tab, modifiers);

    step(&mut app, hover());
    assert!(settle(&mut app).1);
    assert!(!step(&mut app, escape()).1);
    assert!(app.current().sketch.model_active());

    step(
        &mut app,
        vec![
            egui::Event::PointerGone,
            egui::Event::AccessKitActionRequest(egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_node: width,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            }),
        ],
    );
    step(&mut app, tab(egui::Modifiers::SHIFT));
    assert_eq!(settle(&mut app), (help_id, true));
    assert_eq!(app.tab, workbench);
    assert!(step(&mut app, key(egui::Key::Enter, no_modifiers)).1);
    assert_eq!(app.current().session.document(), &before);

    step(&mut app, tab(no_modifiers));
    assert_eq!(settle(&mut app), (width, false));
    assert_eq!(app.tab, workbench);
    step(&mut app, tab(egui::Modifiers::SHIFT));
    assert_eq!(settle(&mut app), (help_id, true));
    assert!(!step(&mut app, escape()).1);
    assert!(app.current().sketch.model_active());

    step(&mut app, hover());
    assert!(settle(&mut app).1);
    step(
        &mut app,
        [egui::Event::PointerMoved(egui::pos2(550., 360.))]
            .into_iter()
            .chain(escape())
            .collect(),
    );
    assert!(!app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &before);
}

#[test]
fn model_enter_and_escape_respect_text_and_open_dropdowns() {
    let size = egui::vec2(1360., 860.);
    let mut app = Application::with_document(
        Box::new(Storage),
        Document::new("Staged Model keys").unwrap(),
    )
    .unwrap();
    app.set_model_backends(Arc::new(|| Box::new(NativeBackend::new())));
    app.mode = Mode::Model;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    app.invoke(Command::Modeling(ModelingTool::Box), &[], Channel::Ui)
        .unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
        let p = app.current();
        if p.sketch.model_can_apply(&p.session, &p.resources) {
            break;
        }
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    let key = |app: &mut Application, key| {
        for pressed in [true, false] {
            frame(
                &ctx,
                app,
                size,
                vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            )
            .drop_without_applying_deltas();
        }
    };
    click(&ctx, &mut app, size, "XY");
    assert!(egui::Popup::is_any_open(&ctx));
    key(&mut app, egui::Key::Escape);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.revision(), 0);

    let output = frame(&ctx, &mut app, size, vec![]);
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    let bounds = nodes
        .iter()
        .find(|(_, node)| node.value() == Some("Box 1"))
        .and_then(|(_, node)| node.bounds())
        .expect("Body name text field");
    output.drop_without_applying_deltas();
    let pos = egui::pos2(
        (bounds.x0 + bounds.x1) as f32 * 0.5,
        (bounds.y0 + bounds.y1) as f32 * 0.5,
    );
    let focus_name = |app: &mut Application| {
        for pressed in [true, false] {
            frame(
                &ctx,
                app,
                size,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
    };
    focus_name(&mut app);
    assert!(ctx.text_edit_focused());
    key(&mut app, egui::Key::Enter);
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.revision(), 0);
    focus_name(&mut app);
    key(&mut app, egui::Key::Escape);
    assert!(app.current().sketch.model_active());

    key(&mut app, egui::Key::Enter);
    assert_eq!(app.current().session.revision(), 1);
    assert!(!app.current().sketch.model_active());
    key(&mut app, egui::Key::Enter);
    assert_eq!(app.current().session.revision(), 1);
    let applied = app.current().session.document().clone();
    app.invoke(Command::Modeling(ModelingTool::Box), &[], Channel::Ui)
        .unwrap();
    key(&mut app, egui::Key::Escape);
    assert!(!app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &applied);
}

#[test]
fn part_inspector_edits_only_on_request_and_keeps_transaction_boundaries() {
    let mut seed = Session::new(Document::new("Tag shortcuts").unwrap()).unwrap();
    let part = PrimitiveRequest::new(
        "Tagged stock",
        PrimitiveParameters::Box {
            size: [model::length(30.), model::length(20.), model::length(12.)],
            frame: Default::default(),
        },
    );
    seed.commit(
        model::prepare_primitive(&seed, 0, Actor::local(Channel::Ui), &part)
            .unwrap()
            .prepared,
    )
    .unwrap();
    let other = PrimitiveRequest::new("Other block", part.parameters.clone());
    seed.commit(
        model::prepare_primitive(&seed, 1, Actor::local(Channel::Ui), &other)
            .unwrap()
            .prepared,
    )
    .unwrap();
    let material = multicad_core::document::Entity::new(
        "Birch stock grade",
        EntityData::Material {
            density_kg_m3: Some(650.),
            color_rgba: [160, 140, 115, 255],
            section_hatch: None,
        },
    );
    let material_id = material.id;
    let document = seed
        .document()
        .edited(&[multicad_core::document::Mutation::Insert(material)])
        .unwrap();
    let assert_edit_pencil = |harness: &mut super::ui_harness::Harness| {
        let out = harness.render(vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        assert!(nodes.iter().any(|(_, node)| {
            node.role() == egui::accesskit::Role::Button
                && node.label() == Some("Edit")
                && !node.is_disabled()
        }));
        out.drop_without_applying_deltas();
    };
    let mut harness = super::ui_harness::Harness::new(document);
    harness.click_label("Tagged stock");
    let labels = harness.texts();
    assert!(!labels.iter().any(|label| label == "Edit"));
    assert_edit_pencil(&mut harness);
    assert!(
        labels
            .iter()
            .any(|label| label == "Manufacturing material: None")
    );
    assert!(
        !labels
            .iter()
            .any(|label| label == "Manufacturing material" || label.contains("Separate tags"))
    );
    assert_eq!(harness.revision(), 0);
    harness.click_label("Edit");
    let out = harness.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let material_choice = nodes
        .iter()
        .find_map(|(_, node)| {
            node.labelled_by()
                .iter()
                .any(|label_id| {
                    nodes.iter().any(|(id, label)| {
                        id == label_id
                            && label.label().or(label.value()) == Some("Manufacturing material")
                    })
                })
                .then(|| node.bounds())
                .flatten()
        })
        .expect("editable material selector");
    out.drop_without_applying_deltas();
    harness.click_at(egui::pos2(
        ((material_choice.x0 + material_choice.x1) * 0.5) as f32,
        ((material_choice.y0 + material_choice.y1) * 0.5) as f32,
    ));
    harness.click_label("Birch stock grade");
    assert_eq!(harness.revision(), 1);
    harness.click_label("Add a tag…");
    assert!(harness.ctx.text_edit_focused());
    harness.frame(vec![
        egui::Event::Text("Hallo, second".into()),
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    assert_eq!(harness.revision(), 2);
    assert_eq!(
        harness.app.current().sketch.selected_solid(),
        Some(part.body)
    );
    let session = &harness.app.current().session;
    let EntityData::Part { tags, .. } = &session.document().get(part.body).unwrap().data else {
        panic!("expected the selected Part");
    };
    assert_eq!(
        tags,
        &std::collections::BTreeSet::from(["Hallo".into(), "second".into()])
    );
    let assigned = |id| {
        multicad_core::materials::Assignment::from_part(session.document(), id)
            .unwrap()
            .material
    };
    assert_eq!(assigned(part.body), Some(material_id));
    assert_eq!(assigned(other.body), None);
    harness.key(egui::Key::Enter);
    assert_eq!(harness.revision(), 2);
    assert!(!harness.modeling());
    harness.click_label("Done");
    let labels = harness.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Manufacturing material: Birch stock grade")
    );
    assert!(
        labels
            .iter()
            .any(|label| label == "Part tags: Hallo, second")
    );
    assert!(
        !labels
            .iter()
            .any(|label| label == "Manufacturing material" || label.contains("Separate tags"))
    );
    harness.click_label("Edit");
    harness.click_label("Other block");
    assert!(
        harness
            .texts()
            .iter()
            .any(|label| label == "Manufacturing material: None")
    );
    harness.click_label("Edit");
    harness
        .app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([part.body, other.body].into());
    let labels = harness.texts();
    assert!(
        labels
            .iter()
            .any(|label| label == "Manufacturing material: Mixed")
    );
    assert_edit_pencil(&mut harness);
    assert!(!labels.iter().any(|label| label.contains("Separate tags")));
    assert_eq!(harness.revision(), 2);

    let committed = harness.app.current().session.document().clone();
    let mut harness = super::ui_harness::Harness::new(committed.clone());
    harness
        .app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([part.body].into());
    harness.click_label("Edit");
    harness.click_label("Add a tag…");
    harness.frame(vec![egui::Event::Text("uncommitted".into())]);
    assert!(harness.app.current().pending_edits());
    harness
        .app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(Default::default());
    harness.click_label("Discard tag edits");
    assert!(!harness.app.current().pending_edits());
    assert_eq!(harness.app.current().session.document(), &committed);
    assert_eq!(harness.revision(), 0);
}

#[test]
fn compact_model_navigation_and_project_switcher_preserve_context() {
    let size = egui::vec2(1024., 600.);
    let mut seed = Session::new(Document::new("Selection navigation").unwrap()).unwrap();
    let mut bodies = Vec::new();
    for (name, x) in [("Near block", 0.), ("Far block", 250.)] {
        let stock = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: [model::length(60.), model::length(40.), model::length(12.)],
                frame: model::PrimitiveFrame {
                    origin: [model::length(x), model::length(0.), model::length(0.)],
                    ..Default::default()
                },
            },
        );
        seed.commit(
            model::prepare_primitive(&seed, seed.revision(), Actor::local(Channel::Ui), &stock)
                .unwrap()
                .prepared,
        )
        .unwrap();
        bodies.push(stock.body);
    }
    let original = seed.document().clone();
    let mut app = Application::with_document(Box::new(Storage), original.clone()).unwrap();
    app.pending_files.clear();
    app.set_scene_backends(Arc::new(|| Box::new(NativeBackend::new())));
    app.mode = Mode::Model;
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);

    let until = Instant::now() + Duration::from_secs(5);
    while !app.current().scene.is_current(original.id(), 0) {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    let controls = |app: &mut Application, expected| {
        let output = frame(&ctx, app, size, vec![]);
        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        for name in ["Fit selection", "Clear selection"] {
            let mut buttons = nodes.iter().filter(|(_, node)| node.label() == Some(name));
            let (_, button) = buttons.next().unwrap_or_else(|| panic!("Missing {name}"));
            assert!(buttons.next().is_none(), "only one {name} control");
            assert_eq!(!button.is_disabled(), expected, "{name}");
            let bounds = button.bounds().unwrap();
            assert!(bounds.y0 > 500. && bounds.y1 < 600., "{bounds:?}");
        }
        output.drop_without_applying_deltas();
    };
    controls(&mut app, false);
    click(&ctx, &mut app, size, "Near block");
    controls(&mut app, true);
    assert_eq!(app.current().sketch.selected_solid(), Some(bodies[0]));
    click(&ctx, &mut app, size, "Fit selection");
    let target = app.current().sketch.camera.target;
    assert!(
        target
            .into_iter()
            .zip([30., 20., 6.])
            .all(|(x, y)| (x - y).abs() < 0.01)
    );
    click(&ctx, &mut app, size, "Clear selection");
    assert!(app.current().sketch.selected_solid().is_none());
    controls(&mut app, false);

    click(&ctx, &mut app, size, "Near block");
    app.current_mut().editor.rows[0].unit = "cm".into();
    app.invoke(Command::New, &[], Channel::Ui).unwrap();
    app.current_mut().editor.rows[0].unit = "in".into();
    click(
        &ctx,
        &mut app,
        size,
        "Switch project. Active project Untitled 2. 2 open",
    );
    click(&ctx, &mut app, size, "Selection navigation  •");
    assert_eq!(app.active, 0);
    assert_eq!(app.current().editor.rows[0].unit, "cm");
    assert_eq!(app.current().sketch.selected_solid(), Some(bodies[0]));
    assert_eq!(app.current().session.document(), &original);
    click(
        &ctx,
        &mut app,
        size,
        "Switch project. Active project Selection navigation. 2 open",
    );
    click(&ctx, &mut app, size, "Untitled 2  •");
    assert_eq!(app.active, 1);
    assert_eq!(app.current().editor.rows[0].unit, "in");
    assert!(app.current().sketch.selected_solid().is_none());
}

#[test]
fn tool_first_scale_footer_is_painted_and_clickable_after_target_selection() {
    for (width, height, density) in [
        (1360., 420., 1.),
        (1024., 600., 2.),
        (1360., 860., 1.),
        (1360., 860., 2.),
        (1360., 1000., 2.),
    ] {
        let size = egui::vec2(width, height);
        let mut seed = Session::new(Document::new("Scale footer transition").unwrap()).unwrap();
        let stock = PrimitiveRequest::new(
            "Source block",
            PrimitiveParameters::Box {
                size: [model::length(60.), model::length(40.), model::length(12.)],
                frame: Default::default(),
            },
        );
        seed.commit(
            model::prepare_primitive(&seed, seed.revision(), Actor::local(Channel::Ui), &stock)
                .unwrap()
                .prepared,
        )
        .unwrap();
        let mut app =
            Application::with_document(Box::new(Storage), seed.document().clone()).unwrap();
        app.pending_files.clear();
        let factory: BackendFactory = Arc::new(|| Box::new(NativeBackend::new()));
        app.set_scene_backends(factory.clone());
        app.set_model_backends(factory);
        app.mode = Mode::Model;
        let original = app.current().session.document().clone();
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(density);
        ctx.enable_accesskit();
        crate::theme::configure(&ctx);
        let until = Instant::now() + Duration::from_secs(5);
        while !app.current().scene.is_current(original.id(), 0) {
            frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
        // Preserve the physical-review path through a different native tool
        // before acquiring Scale targets in this same Inspector/scroll context.
        app.invoke(Command::Modeling(ModelingTool::Cylinder), &[], Channel::Ui)
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let out = frame(&ctx, &mut app, size, vec![]);
            let ready = out
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .any(|(_, n)| n.label() == Some("Apply") && !n.is_disabled());
            let texts = out
                .shapes
                .iter()
                .filter_map(|s| {
                    if let egui::Shape::Text(t) = &s.shape {
                        Some(t.galley.text().to_owned())
                    } else {
                        None
                    }
                })
                .collect::<Vec<_>>();
            out.drop_without_applying_deltas();
            if ready {
                break;
            }
            assert!(
                Instant::now() < until,
                "Cylinder Preview failed at height {height}: {texts:?}"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
        if width == 1024. {
            let open_width = app.current().sketch.viewport_rect.unwrap().width();
            click(&ctx, &mut app, size, "Settings");
            click(&ctx, &mut app, size, "Model Tree");
            click(&ctx, &mut app, size, "Settings");
            click(&ctx, &mut app, size, "Inspector");
            frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
            assert!(app.current().sketch.viewport_rect.unwrap().width() > open_width + 300.);
            assert!(app.current().sketch.model_interaction_active());
            assert_eq!(app.current().session.document(), &original);

            let roomy = egui::vec2(1360., 860.);
            click(&ctx, &mut app, roomy, "Settings");
            click(&ctx, &mut app, roomy, "Inspector");
            click(&ctx, &mut app, size, "Settings");
            click(&ctx, &mut app, size, "Model Tree");
            let out = frame(&ctx, &mut app, size, vec![]);
            assert!(
                out.platform_output
                    .accesskit_update
                    .as_ref()
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some("Apply") && !n.is_disabled()),
                "the existing native preview must still be ready after reopening the Inspector"
            );
            assert!((app.current().sketch.viewport_rect.unwrap().width() - open_width).abs() < 1.);
            out.drop_without_applying_deltas();
        }
        click(&ctx, &mut app, size, "Cancel");
        assert!(!app.current().sketch.model_interaction_active());
        assert_eq!(app.current().session.document(), &original);
        app.invoke(Command::Modeling(ModelingTool::Scale), &[], Channel::Ui)
            .unwrap();
        assert!(app.current().sketch.awaiting_model_targets());
        let out = frame(&ctx, &mut app, size, vec![]);
        let row = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == "Source block" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("native Part tree row");
        out.drop_without_applying_deltas();
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut app,
                size,
                vec![
                    egui::Event::PointerMoved(row),
                    egui::Event::PointerButton {
                        pos: row,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            )
            .drop_without_applying_deltas();
        }
        assert!(!app.current().sketch.awaiting_model_targets());
        click(&ctx, &mut app, size, "Fit selection");
        let mut cancel = None;
        for _ in 0..3 {
            let out = frame(&ctx, &mut app, size, vec![]);
            let mut missing = vec![];
            for label in ["Apply", "Cancel"] {
                let painted = out
                    .shapes
                    .iter()
                    .enumerate()
                    .find_map(|(index, s)| match &s.shape {
                        egui::Shape::Text(t) if t.galley.text() == label => Some((
                            egui::Rect::from_min_size(t.pos, t.galley.size()),
                            s.clip_rect,
                            index,
                        )),
                        _ => None,
                    });
                if let Some((rect, clip, index)) = painted.filter(|(r, c, _)| c.contains_rect(*r)) {
                    let occlusion =
                        out.shapes
                            .iter()
                            .skip(index + 1)
                            .find_map(|s| match &s.shape {
                                egui::Shape::Rect(r)
                                    if r.fill.a() == 255
                                        && r.rect.contains(rect.center())
                                        && s.clip_rect.contains(rect.center()) =>
                                {
                                    Some((r.rect, r.fill))
                                }
                                _ => None,
                            });
                    assert!(
                        occlusion.is_none(),
                        "height {height}: {label} overpainted by {occlusion:?}"
                    );
                    if label == "Cancel" {
                        cancel = Some(rect.center());
                    }
                    assert!(clip.bottom() > height - 100.);
                } else {
                    missing.push((label, painted));
                }
            }
            out.drop_without_applying_deltas();
            assert!(
                missing.is_empty(),
                "height {height}: clipped or missing fixed actions {missing:?}"
            );
        }
        for pressed in [true, false] {
            let pos = cancel.unwrap();
            frame(
                &ctx,
                &mut app,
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
            )
            .drop_without_applying_deltas();
        }
        assert!(!app.current().sketch.model_interaction_active());
        assert_eq!(app.current().session.document(), &original);
        assert_eq!(app.current().session.revision(), 0);
    }
}

/// Room → Door from the ribbon command: refused without a wall, then a door
/// is previewed natively and applied as one transaction on the wall.
#[test]
fn room_door_tool_previews_and_applies_one_wall_transaction() {
    use multicad_core::model::{
        BodyOutput, Justification, NewType, NewTypeKind, WallChange, WallDefinition, WallRequest,
        WallTypeDefinition,
    };
    let size = egui::vec2(1360., 860.);
    let mut empty =
        Application::with_document(Box::new(Storage), Document::new("No walls").unwrap()).unwrap();
    empty.pending_files.clear();
    let factory: BackendFactory = Arc::new(|| Box::new(NativeBackend::new()));
    empty.set_scene_backends(factory.clone());
    empty.set_model_backends(factory.clone());
    empty.mode = Mode::Sketch;
    let refused = empty
        .invoke(Command::Modeling(ModelingTool::Door), &[], Channel::Ui)
        .unwrap_err();
    assert!(refused.contains("Draw a wall first"), "{refused}");

    let mut seed = Session::new(Document::new("Room door").unwrap()).unwrap();
    let ty = NewType::new(
        "Block 200",
        NewTypeKind::Wall(WallTypeDefinition {
            thickness: model::length(200.),
            height: model::length(2500.),
            justification: Justification::Center,
            material: None,
        }),
    );
    let request = WallRequest::new(
        "Wall 1",
        WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            layer_placement: None,
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type: ty.id,
            path: vec![
                [model::length(0.), model::length(0.)],
                [model::length(4000.), model::length(0.)],
            ],
            closed: false,
            level: None,
            base_z: model::length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let wall = request.feature;
    seed.commit(
        model::prepare_wall_change(
            &seed,
            0,
            Actor::local(Channel::Ui),
            &[ty],
            &WallChange::Create(&request),
        )
        .unwrap()
        .prepared,
    )
    .unwrap();
    let mut app = Application::with_document(Box::new(Storage), seed.document().clone()).unwrap();
    app.pending_files.clear();
    app.set_scene_backends(factory.clone());
    app.set_model_backends(factory);
    app.mode = Mode::Sketch;
    let original = app.current().session.document().clone();
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    let until = Instant::now() + Duration::from_secs(5);
    while !app.current().scene.is_current(original.id(), 0) {
        frame(&ctx, &mut app, size, vec![]).drop_without_applying_deltas();
        assert!(Instant::now() < until);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(app.enabled(Command::Modeling(ModelingTool::Door)));
    app.invoke(Command::Modeling(ModelingTool::Door), &[], Channel::Ui)
        .unwrap();
    assert!(app.current().sketch.model_interaction_active());
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        let out = frame(&ctx, &mut app, size, vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let has_manual_preview = nodes.iter().any(|(_, n)| n.label() == Some("Preview"));
        let ready = nodes
            .iter()
            .any(|(_, n)| n.label() == Some("Apply") && !n.is_disabled());
        out.drop_without_applying_deltas();
        assert!(
            !has_manual_preview,
            "The Model footer has no manual Preview action"
        );
        if ready {
            break;
        }
        assert!(
            Instant::now() < until,
            "Automatic Door preview never became ready"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(app.current().session.document(), &original);
    click(&ctx, &mut app, size, "Apply");
    let session = &app.current().session;
    assert_eq!(
        session.revision(),
        1,
        "one transaction on the reopened document"
    );
    let placed = model::read_wall(session.document(), wall).unwrap();
    assert_eq!(placed.openings.len(), 1);
    assert_eq!(placed.openings[0].offset, model::length(500.));
    assert_eq!(
        session.activity().last().map(|a| a.label.as_str()),
        Some("Place door")
    );
}

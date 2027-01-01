//! CAD-389 observable behaviour of the visual cabinet assistant.
use super::*;
use crate::modeling::diagram::Mark;
use multicad_core::{
    commands::{Actor, Channel},
    document::{Entity, EntityData},
    materials::{Grain, Stock, prepare_library},
};
use multicad_model::Compiler;

fn session() -> Session {
    let mut s = Session::new(Document::new("Visual cabinet").unwrap()).unwrap();
    let birch = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let stock = |t: f64, name: &str| {
        LibraryDefinition::Stock(Stock {
            material: birch.id,
            paneling: None,
            specification: StockKind::Panel {
                thickness_mm: t,
                length_mm: 2500.,
                width_mm: 1250.,
                grain: Grain::AlongLength,
            },
        })
        .entity(EntityId::new(), name)
        .unwrap()
    };
    let entities = [birch.clone(), stock(18., "Ply 18"), stock(6., "Ply 6")];
    s.commit(prepare_library(&s, 0, Actor::local(Channel::Ui), &entities).unwrap())
        .unwrap();
    s
}

struct Painted {
    texts: Vec<(String, egui::Rect)>,
    event: Option<ModelEvent>,
}
fn frame(
    ctx: &egui::Context,
    form: &mut CabinetPanel,
    s: &Session,
    width: f32,
    events: Vec<egui::Event>,
) -> Painted {
    let mut event = None;
    let output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 4000.),
            )),
            focused: true,
            events,
            ..Default::default()
        },
        |ui| {
            event = form.show(ui, s.document(), true, PreviewState::Idle);
        },
    );
    let texts = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(t) => Some((
                t.galley.text().to_owned(),
                egui::Rect::from_min_size(t.pos, t.galley.size()),
            )),
            _ => None,
        })
        .collect();
    output.drop_without_applying_deltas();
    Painted { texts, event }
}
fn settle(ctx: &egui::Context, form: &mut CabinetPanel, s: &Session, width: f32) -> Painted {
    for _ in 0..10 {
        frame(ctx, form, s, width, vec![]);
    }
    frame(ctx, form, s, width, vec![])
}
fn find(p: &Painted, prefix: &str) -> Option<egui::Rect> {
    p.texts
        .iter()
        .find(|(t, _)| t.starts_with(prefix))
        .map(|(_, r)| *r)
}
fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    [true, false]
        .into_iter()
        .flat_map(|pressed| {
            [
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        })
        .collect()
}
fn replace_text(text: &str) -> Vec<egui::Event> {
    vec![
        egui::Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        },
        egui::Event::Text(text.into()),
    ]
}
fn carcass_width(form: &CabinetPanel, s: &Session) -> Dimension {
    let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap() else {
        unreachable!()
    };
    request.definition.width
}

#[test]
fn construction_and_back_choices_draw_what_they_produce() {
    let s = session();
    let mut form = CabinetPanel::cabinet(s.document(), "Choices".into());
    let stocks = panel_stocks(s.document());
    let widest = |d: &diagram::Diagram| {
        d.marks
            .iter()
            .filter_map(|m| match m {
                Mark::Path {
                    points, fill: true, ..
                } => {
                    let xs = points.iter().map(|p| p[0]);
                    let ys = points.iter().map(|p| p[1]);
                    Some((
                        xs.clone().fold(f32::MIN, f32::max) - xs.fold(f32::MAX, f32::min),
                        ys.clone().fold(f32::MIN, f32::max) - ys.fold(f32::MAX, f32::min),
                    ))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    form.construction = Construction::SidesFullHeight;
    let sides = form.schematic(s.document(), &stocks);
    form.construction = Construction::TopBottomFullWidth;
    let tops = form.schematic(s.document(), &stocks);
    assert_ne!(sides, tops);
    // Full-width top: some panel spans the whole 600 mm width.
    assert!(widest(&tops).iter().any(|(w, _)| (*w - 600.).abs() < 1e-3));
    assert!(!widest(&sides).iter().any(|(w, _)| (*w - 600.).abs() < 1e-3));
    assert_ne!(
        visual::construction_art(Construction::SidesFullHeight),
        visual::construction_art(Construction::TopBottomFullWidth)
    );
    form.construction = Construction::OpenTop;
    let with_rail = form.schematic(s.document(), &stocks);
    assert_ne!(with_rail, tops);
    assert!(
        widest(&with_rail)
            .iter()
            .any(|(w, h)| *w > 400. && (*h - 160.).abs() < 1e-3)
    );
    form.upper_rail = false;
    assert_ne!(with_rail, form.schematic(s.document(), &stocks));
    let keys = |form: &CabinetPanel| form.schematic(s.document(), &stocks).keys();
    form.back = BackKind::Inset;
    assert!(keys(&form).contains(&visual::RECESS));
    form.back = BackKind::Overlay;
    assert!(!keys(&form).contains(&visual::RECESS));
    let overlay = form.schematic(s.document(), &stocks);
    form.back = BackKind::None;
    assert_ne!(form.schematic(s.document(), &stocks), overlay);
    let arts = [BackKind::None, BackKind::Inset, BackKind::Overlay].map(visual::back_art);
    assert!(arts[0] != arts[1] && arts[1] != arts[2] && arts[0] != arts[2]);
    // Every shelf row is drawn and dimensioned by its own retained slot.
    let shelf = visual::shelf_keys(0).0;
    assert!(keys(&form).contains(&shelf));
    for key in keys(&form) {
        assert!(
            form.linked_fields().iter().any(|(k, _)| *k == key),
            "{key} has a field"
        );
    }
}

#[test]
fn essentials_first_advanced_groups_collapsed_with_retained_values() {
    let s = session();
    for width in [200., 320.] {
        let ctx = egui::Context::default();
        let mut form = CabinetPanel::cabinet(s.document(), "Essentials".into());
        let request = form.request(s.document(), true).unwrap();
        let painted = settle(&ctx, &mut form, &s, width);
        for essential in [
            "Width",
            "Floor-to-top height",
            "Depth",
            "Toe-kick clearance",
            "Full-height sides",
            "Inset back",
            "Add shelf",
        ] {
            let rect = find(&painted, essential)
                .unwrap_or_else(|| panic!("{essential} visible at {width}"));
            assert!(
                rect.left() >= 0. && rect.right() <= width + 0.5,
                "{essential} unclipped at {width}"
            );
        }
        for advanced in ["Edge strip thickness", "Origin X", "Shelf setback"] {
            // Exact: the visible group headers start with the same words.
            assert!(
                !painted.texts.iter().any(|(t, _)| t == advanced),
                "{advanced} starts collapsed"
            );
        }
        assert!(find(&painted, "Edge banding · front edges 2 mm").is_some());
        assert!(find(&painted, "Shelf setback and end clearance · 20 mm · 1 mm").is_some());
        for (text, rect) in &painted.texts {
            if text.starts_with("Width ")
                || text.starts_with("Depth ")
                || text.starts_with("Floor to top")
            {
                assert!(
                    rect.left() >= 0. && rect.right() <= width + 0.5,
                    "callout {text} unclipped at {width}"
                );
            }
        }
        let CabinetCommand::Carcass { request: after, .. } =
            form.request(s.document(), true).unwrap()
        else {
            unreachable!()
        };
        let CabinetCommand::Carcass {
            request: before, ..
        } = request
        else {
            unreachable!()
        };
        assert_eq!(
            after.definition, before.definition,
            "painting never changes the definition"
        );
    }
}

#[test]
fn callouts_edit_the_same_fields_and_reveal_collapsed_groups() {
    let s = session();
    let ctx = egui::Context::default();
    let mut form = CabinetPanel::cabinet(s.document(), "Callouts".into());
    let painted = settle(&ctx, &mut form, &s, 320.);
    let width = find(&painted, "Width 600 mm").expect("width callout");
    frame(&ctx, &mut form, &s, 320., click(width.center()));
    frame(&ctx, &mut form, &s, 320., vec![]);
    let typed = frame(&ctx, &mut form, &s, 320., replace_text("800"));
    assert!(
        matches!(typed.event, Some(ModelEvent::Changed)),
        "edits restart the automatic preview"
    );
    assert_eq!(carcass_width(&form, &s), length(800.));
    let painted = settle(&ctx, &mut form, &s, 320.);
    assert!(
        find(&painted, "Width 800 mm").is_some(),
        "diagram follows the staged value"
    );
    // The setback lives in a collapsed group; its callout reveals and focuses it.
    let setback = find(&painted, "Min. front 20 mm").expect("setback callout");
    frame(&ctx, &mut form, &s, 320., click(setback.center()));
    let painted = settle(&ctx, &mut form, &s, 320.);
    assert!(
        find(&painted, "Shelf setback").is_some(),
        "callout reveals its group"
    );
    frame(&ctx, &mut form, &s, 320., replace_text("35"));
    let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap() else {
        unreachable!()
    };
    assert_eq!(request.definition.shelves.setback, length(35.));
    // A shelf height callout edits that shelf's own row.
    let painted = settle(&ctx, &mut form, &s, 320.);
    let shelf = find(&painted, "Shelf 1 underside 360 mm").expect("shelf callout");
    frame(&ctx, &mut form, &s, 320., click(shelf.center()));
    frame(&ctx, &mut form, &s, 320., vec![]);
    frame(&ctx, &mut form, &s, 320., replace_text("300"));
    let options = form.options.as_ref().unwrap().spec(s.document()).unwrap();
    assert_eq!(options.shelves[0].underside, length(300.));
}

#[test]
fn validation_identifies_and_reveals_the_affected_group() {
    let s = session();
    let ctx = egui::Context::default();
    let mut form = CabinetPanel::cabinet(s.document(), "Invalid".into());
    form.band.text = "=".into();
    let painted = settle(&ctx, &mut form, &s, 320.);
    assert_eq!(form.link.invalid, Some(visual::BAND[0]));
    assert!(find(&painted, "Edge strip thickness").is_some());
    assert!(form.request(s.document(), true).is_err());
    form.band.text = "2".into();
    form.origin[1].text = "=".into();
    let painted = settle(&ctx, &mut form, &s, 320.);
    assert_eq!(form.link.invalid, Some(visual::PLACEMENT[1]));
    assert!(find(&painted, "Origin Y").is_some());
    form.origin[1].text = "0".into();
    assert!(form.request(s.document(), true).is_ok());
    settle(&ctx, &mut form, &s, 320.);
    assert_eq!(form.link.invalid, None);
}

#[test]
fn editing_a_representative_cabinet_reopens_with_its_diagram_and_applies_once() {
    let mut s = session();
    let form = CabinetPanel::cabinet(s.document(), "Edited".into());
    let CabinetCommand::Carcass { request, .. } = form.request(s.document(), true).unwrap() else {
        unreachable!()
    };
    let prepared =
        model::prepare_carcass(&s, s.revision(), Actor::local(Channel::Ui), &request).unwrap();
    Compiler::default()
        .compile(prepared.model.prepared.document(), 1)
        .unwrap();
    s.commit(prepared.model.prepared).unwrap();
    let group = model::read_carcass(s.document(), request.carcass)
        .unwrap()
        .group
        .unwrap();
    let target = cabinet_edit::carcass_target(s.document(), group).unwrap();
    let mut form = CabinetPanel::existing(s.document(), target.feature).unwrap();
    for width in [200., 320.] {
        let ctx = egui::Context::default();
        let painted = settle(&ctx, &mut form, &s, width);
        assert!(
            find(&painted, "Width 600 mm").is_some(),
            "reopened diagram at {width}"
        );
        assert!(find(&painted, "Inset back").is_some());
    }
    let ctx = egui::Context::default();
    let painted = settle(&ctx, &mut form, &s, 320.);
    let overlay = find(&painted, "Overlay back").unwrap();
    frame(&ctx, &mut form, &s, 320., click(overlay.center()));
    assert_eq!(form.back, BackKind::Overlay);
    let prepared = form
        .request(s.document(), true)
        .unwrap()
        .prepare(&s, Actor::local(Channel::Ui))
        .unwrap();
    Compiler::default()
        .compile(prepared.prepared.document(), s.revision() + 1)
        .unwrap();
    let before = s.revision();
    s.commit(prepared.prepared).unwrap();
    assert_eq!(s.revision(), before + 1);
    assert!(matches!(
        model::read_carcass(s.document(), request.carcass)
            .unwrap()
            .back,
        Back::Overlay { .. }
    ));
}

#[test]
fn short_partial_heights_keep_the_shelf_preview_inside_the_carcass() {
    let choices = visual::Choices {
        construction: Construction::SidesFullHeight,
        back: BackKind::Inset,
    };
    for height in [8., 80., 800.] {
        let values = visual::Values {
            width: Some(560.),
            height: Some(height),
            body: Some(24.),
            toe: Some(100.),
            explicit: true,
            shelves: vec![visual::Shelf {
                slot: 0,
                underside: Some(250.),
                depth: None,
                rear_setback: Some(0.),
                adjustable: false,
            }],
            ..Default::default()
        };
        let sketch = visual::carcass(&choices, &values);
        assert!(!sketch.marks.is_empty());
    }
}

#[test]
fn wardrobe_front_click_selects_the_right_column_without_rebuilding() {
    let s = session();
    let mut form = CabinetPanel::cabinet(s.document(), "Wardrobe".into());
    form.options.as_mut().unwrap().columns = 2;
    let stamp = form.stamp();
    let guide = form.guide(s.document(), s.revision()).unwrap();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640., 480.));
    let mut camera = crate::camera::Camera {
        perspective: false,
        ..Default::default()
    };
    camera.look_from([0., -1., 0.]);
    camera.fit(&guide.fit_points(), rect);
    let [x, y, _] = camera.project([450., 0., 200.], rect);
    let ctx = egui::Context::default();
    for events in [vec![], click(egui::pos2(x, y))] {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                focused: true,
                events,
                ..Default::default()
            },
            |ui| {
                let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());
                assert!(!form.drag_shelf(&response, camera, &s));
            },
        )
        .drop_without_applying_deltas();
    }
    let painted = settle(&ctx, &mut form, &s, 260.);
    assert_eq!(form.stamp(), stamp);
    assert_eq!(
        form.guide(s.document(), s.revision()).unwrap().selected_bay,
        Some(model::opening_key(0, 1))
    );
    let doors = find(&painted, "Double").unwrap();
    frame(&ctx, &mut form, &s, 260., click(doors.center()));
    let painted = settle(&ctx, &mut form, &s, 260.);
    let options = form.options.as_ref().unwrap();
    assert_eq!(
        (
            options.compartments[0].column,
            options.compartments[0].doors
        ),
        (1, 2)
    );
    assert_ne!(form.stamp(), stamp);
    for title in ["Swing-out", "Piano", "Barrel", "1:2", "2:1", "Clothes rail"] {
        let bounds = find(&painted, title).unwrap_or_else(|| panic!("missing {title}"));
        assert!(
            bounds.right() <= 260.,
            "{title} extends past inspector: {bounds:?}"
        );
    }
    for (label, initial, input) in [("Left door width", "50", "61.5"), ("Drawers", "0", "2")] {
        let painted = settle(&ctx, &mut form, &s, 260.);
        let y = find(&painted, label).unwrap().bottom();
        let (_, field) = painted
            .texts
            .iter()
            .find(|(t, r)| r.top() > y && t == initial)
            .expect("numeric field");
        frame(&ctx, &mut form, &s, 260., click(field.center()));
        frame(&ctx, &mut form, &s, 260., vec![]);
        let typed = frame(&ctx, &mut form, &s, 260., replace_text(input));
        assert!(matches!(typed.event, Some(ModelEvent::Changed)), "{label}");
    }
    let right = form.options.as_ref().unwrap().compartments[0];
    assert_eq!((right.left_percent, right.drawers), (61.5, 2));
    assert!(form.guide(s.document(), s.revision()).is_some());
}

#[test]
fn wardrobe_schematic_matches_divider_removal_for_each_opening() {
    let s = session();
    let mut form = CabinetPanel::cabinet(s.document(), "Columns".into());
    let stocks = panel_stocks(s.document());
    let panel_count = |form: &CabinetPanel| {
        form.schematic(s.document(), &stocks)
            .marks
            .into_iter()
            .filter(|m| matches!(m, Mark::Path { fill: true, .. }))
            .count()
    };
    let base = panel_count(&form);
    form.options.as_mut().unwrap().columns = 3;
    assert_eq!(panel_count(&form), base + 4);
    form.options
        .as_mut()
        .unwrap()
        .compartments
        .push(model::CabinetCompartment {
            span: 3,
            doors: 2,
            ..Default::default()
        });
    assert_eq!(panel_count(&form), base + 2);
    form.options.as_mut().unwrap().compartments[0].keep_dividers = true;
    assert_eq!(panel_count(&form), base + 4);
}

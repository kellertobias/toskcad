//! CAD-413: Model tool lifecycle through the full application. A plain
//! viewport right-click ends the active tool (a complete form applies as
//! Apply does, an incomplete one ends unchanged), and in Select restarts the
//! last tool with its settings; a right-drag only navigates.
use super::ui_harness::Harness;
use super::*;
use crate::modeling::ModelingTool;
use multicad_core::{
    constraint_sketch::Dimension,
    model::{self, PrimitiveParameters, PrimitiveRequest},
    references::{GeometryIntent, TopologyKind},
};
use std::collections::BTreeSet;

fn box_document() -> (Document, model::BodyInput) {
    let mut session = Session::new(Document::new("Model tool lifecycle").unwrap()).unwrap();
    let request = PrimitiveRequest::new(
        "Stock",
        PrimitiveParameters::Box {
            size: [model::length(30.), model::length(20.), model::length(10.)],
            frame: Default::default(),
        },
    );
    session
        .commit(
            model::prepare_primitive(&session, 0, Actor::local(Channel::Ui), &request)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let body = model::BodyInput {
        body: request.body,
        producer: request.feature,
    };
    (session.document().clone(), body)
}
fn select_part(h: &mut Harness, body: EntityId) {
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([body]));
}

#[test]
fn fdm_selector_keeps_both_aids_in_sync_by_keyboard_and_pointer() {
    use model::AidKind;

    let document = Document::new("FDM selector").unwrap();
    let labels = ["Bridge", "Support"];
    let kinds = [AidKind::Bridge, AidKind::Support];
    for (size, width) in [
        (egui::vec2(1360., 860.), 250.),
        (egui::vec2(1024., 600.), 180.),
    ] {
        let mut h = Harness::with_size(document.clone(), size);
        h.ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("source-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size.x - width, 0.),
                        size.to_pos2(),
                    ),
                },
            )
        });
        h.app
            .invoke(Command::Modeling(ModelingTool::FdmBridge), &[], Channel::Ui)
            .unwrap();
        let read_tiles = |h: &mut Harness, expected: usize| {
            assert_eq!(h.app.mode, Mode::Model);
            assert_eq!(h.app.current().sketch.fdm_aid_kind(), Some(kinds[expected]));
            let mut out = h.render(vec![]);
            out.textures_delta.clear();
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            assert!(
                nodes
                    .iter()
                    .all(|(_, node)| !matches!(node.label(), Some("Tab" | "Breakaway tab")))
            );
            let tiles = labels.map(|label| {
                let (_, node) = nodes
                    .iter()
                    .find(|(_, node)| {
                        node.label() == Some(label) && node.role() == egui::accesskit::Role::Button
                    })
                    .unwrap();
                let bounds = node.bounds().unwrap();
                assert!(node.description().is_some());
                let expected_state = if label == labels[expected] {
                    egui::accesskit::Toggled::True
                } else {
                    egui::accesskit::Toggled::False
                };
                assert_eq!(node.toggled(), Some(expected_state));
                let tile = egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                assert!(tile.left() >= size.x - width && tile.right() <= size.x);
                let captions = out
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        let egui::Shape::Text(text) = &shape.shape else {
                            return None;
                        };
                        let rect = text.visual_bounding_rect();
                        (tile.contains(rect.center()) && shape.clip_rect.contains(rect.center()))
                            .then(|| (text.galley.text(), rect))
                    })
                    .collect::<Vec<_>>();
                assert_eq!(captions.len(), 1, "{label} at {size:?}: {captions:?}");
                assert_eq!(captions[0].0, label);
                assert!(tile.contains_rect(captions[0].1));
                tile
            });
            for (index, tile) in tiles.iter().enumerate() {
                assert!(tiles[..index].iter().all(|other| !tile.intersects(*other)));
            }
            out.drop_without_applying_deltas();
            tiles
        };

        let tiles = read_tiles(&mut h, 0);
        for variant in [1, 0] {
            h.click_at(tiles[variant].center());
            read_tiles(&mut h, variant);
        }
        h.key(egui::Key::Tab);
        read_tiles(&mut h, 0);
        h.key(egui::Key::Enter);
        read_tiles(&mut h, 1);
        for key in [egui::Key::ArrowRight, egui::Key::Enter] {
            h.frame(vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }]);
        }
        read_tiles(&mut h, 1);
        h.key(egui::Key::ArrowLeft);
        read_tiles(&mut h, 0);

        let scroll = |h: &mut Harness, direction| {
            h.frame(vec![
                egui::Event::PointerMoved(egui::pos2(size.x - 45., size.y * 0.69)),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., direction),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
        };
        for (variant, dimension) in ["End 20, 0, 0 mm", "Top gap 0.2 mm"]
            .into_iter()
            .enumerate()
        {
            for _ in 0..10 {
                scroll(&mut h, 300.);
            }
            h.click_at(tiles[variant].center());
            read_tiles(&mut h, variant);
            let mut visible = false;
            for _ in 0..8 {
                let out = h.render(vec![]);
                visible = out.shapes.iter().any(|shape| match &shape.shape {
                    egui::Shape::Text(text) => {
                        text.galley.text() == dimension
                            && shape
                                .clip_rect
                                .contains(text.visual_bounding_rect().center())
                    }
                    _ => false,
                });
                out.drop_without_applying_deltas();
                if visible {
                    break;
                }
                scroll(&mut h, -110.);
            }
            assert!(visible, "{dimension} schematic callout at {size:?}");
        }

        assert_eq!(h.app.current().session.document(), &document);
        assert_eq!(h.revision(), 0);
        assert!(!h.app.current().session.can_undo());
    }
}

fn open_fillet(h: &mut Harness, body: EntityId) {
    select_part(h, body);
    h.app
        .invoke(
            Command::Modeling(ModelingTool::EdgeTreatment),
            &[],
            Channel::Ui,
        )
        .unwrap();
    h.frame(vec![]);
    assert!(fillet_active(h));
}
fn fillet_active(h: &Harness) -> bool {
    h.app
        .current()
        .sketch
        .model_for_tests()
        .edge_treatment_active()
}
/// Pick the first edge of the body's current producer and wait for the
/// native preview.
fn pick_edge(h: &mut Harness, producer: EntityId) {
    let p = h.app.current_mut();
    let scene = p.scene.visible().unwrap().clone();
    let topology = scene.geometry_snapshot(producer).unwrap();
    let edge = topology
        .elements
        .iter()
        .find(|e| e.key.kind == TopologyKind::Edge)
        .unwrap();
    let capture = GeometryIntent::capture(&topology, edge.key).unwrap();
    p.sketch
        .model_for_tests_mut()
        .set_edge_treatment_edges(&p.session, &p.resources, &scene, vec![capture])
        .unwrap();
    h.until("the fillet preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
}
/// An empty corner of the 3D viewport.
fn viewport_corner(h: &Harness) -> egui::Pos2 {
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    rect.left_top() + egui::vec2(60., 60.)
}
fn right_click(h: &mut Harness) {
    let at = viewport_corner(h);
    h.frame(vec![egui::Event::PointerMoved(at)]);
    for pressed in [true, false] {
        h.frame(vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
}
fn wait_current(h: &mut Harness) {
    h.until("the current model", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
}
fn last_radius_mm(document: &Document, body: EntityId) -> f64 {
    let EntityData::Part { features, .. } = &document.get(body).unwrap().data else {
        panic!("Part expected")
    };
    let (saved, _) = model::read_edge_treatment(document, *features.last().unwrap()).unwrap();
    match saved.parameters.size {
        Dimension::Literal { value, .. } => value,
        other => panic!("literal size expected, got {other:?}"),
    }
}

fn size_text(h: &Harness) -> Option<String> {
    h.app
        .current()
        .sketch
        .model_for_tests()
        .edge_treatment_size_text()
}

#[test]
fn edge_cross_section_tracks_native_treatments_in_both_inspector_sizes() {
    let wait = |h: &mut Harness| {
        h.until("the native treatment preview", |app| {
            let p = app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
    };
    for size in [super::ui_harness::SIZE, egui::vec2(1024., 600.)] {
        let (document, body) = box_document();
        let mut h = Harness::with_size(document.clone(), size);
        open_fillet(&mut h, body.body);
        assert!(
            h.texts()
                .iter()
                .any(|text| text == "Cross-section unavailable")
        );
        let sketch = &h.app.current().sketch;
        let viewport = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project([0., 20., 5.], viewport);
        let pointer = egui::pos2(x, y);
        h.frame(vec![egui::Event::PointerMoved(pointer)]);
        h.click_at(pointer);
        wait(&mut h);
        let rounded = cutaway_paths(&mut h, size);
        assert!(
            rounded.iter().map(Vec::len).sum::<usize>() >= 5,
            "expected the corner and several arc facets"
        );

        let out = h.render(vec![]);
        let g2 = out
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .find_map(|(id, node)| {
                (node.label() == Some("G2 curvature") && !node.is_disabled()).then_some(*id)
            })
            .expect("the G2 choice is available");
        out.drop_without_applying_deltas();
        h.frame(vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: egui::accesskit::Action::Focus,
                target_node: g2,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )]);
        h.key(egui::Key::Enter);
        assert!(fillet_active(&h));
        assert_eq!(h.revision(), 0);
        wait(&mut h);
        assert_ne!(cutaway_paths(&mut h, size), rounded);
        h.click_label("G1 tangent");
        wait(&mut h);

        h.type_into_field("Radius", "3");
        wait(&mut h);
        let larger = cutaway_paths(&mut h, size);
        assert_ne!(larger, rounded);
        h.click_label("Chamfer");
        wait(&mut h);
        let bevel = cutaway_paths(&mut h, size);
        assert_ne!(bevel, larger);
        assert!(
            bevel.iter().map(Vec::len).sum::<usize>() < larger.iter().map(Vec::len).sum::<usize>(),
            "a bevel has fewer section segments than the arc"
        );
        h.type_into_field("Symmetric distance", "4");
        wait(&mut h);
        let wider = cutaway_paths(&mut h, size);
        assert_ne!(wider, bevel);

        if size == super::ui_harness::SIZE {
            h.click_label("Symmetric distances");
            h.click_label("Two distances");
            h.click_label("Choose side face for edge 1");
            let p = h.app.current_mut();
            let scene = p.scene.visible().unwrap();
            let topology = scene.geometry_snapshot(body.producer).unwrap();
            let face = topology.elements.iter().find(|element| {
                matches!(element.geometry, Some(multicad_core::references::AnalyticGeometry::Plane { frame })
                    if frame.normal() == [-1., 0., 0.])
            }).unwrap();
            let capture = GeometryIntent::capture(&topology, face.key).unwrap();
            p.sketch
                .model_for_tests_mut()
                .set_edge_treatment_pick_captures(&p.session, &p.resources, scene, vec![capture])
                .unwrap();
            h.type_into_field("Second distance", "6");
            wait(&mut h);
            let unequal = cutaway_paths(&mut h, size);
            assert_ne!(unequal, wider);

            h.click_label("Two distances");
            h.click_label("Distance + angle");
            h.type_into_field("Chamfer angle", "30");
            wait(&mut h);
            assert_ne!(cutaway_paths(&mut h, size), unequal);
            h.click_label("Distance + angle");
            h.click_label("Symmetric distances");
            wait(&mut h);
        }

        h.type_into_field("Symmetric distance", "100");
        h.until("the rejected native chamfer", |app| {
            app.current().sketch.model_for_tests().error().is_some()
        });
        let (_, output, _) = scroll_to_cutaway_label(&mut h, size, "Cross-section unavailable");
        assert!(visible_text(&output, "Dashed original, solid preview").is_none());
        output.drop_without_applying_deltas();
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), &document);
    }
}

fn cutaway_paths(h: &mut Harness, size: egui::Vec2) -> Vec<Vec<[f32; 2]>> {
    let legend = "Dashed original, solid preview";
    let (inspector, output, scrolled) = scroll_to_cutaway_label(h, size, legend);
    let legend = visible_text(&output, legend).unwrap();
    let (plot, clip) = output
        .shapes
        .iter()
        .find_map(|shape| {
            if let egui::Shape::Rect(background) = &shape.shape
                && (60. ..=96.).contains(&background.rect.height())
                && background
                    .rect
                    .contains(egui::pos2(inspector.x, background.rect.center().y))
                && (0. ..=8.).contains(&(legend.top() - background.rect.bottom()))
                && shape.clip_rect.contains_rect(background.rect)
            {
                Some((background.rect, shape.clip_rect))
            } else {
                None
            }
        })
        .expect("the full cutaway fits its Inspector");
    let mut dashed = false;
    let mut solid = Vec::new();
    for shape in output.shapes.iter().filter(|shape| shape.clip_rect == clip) {
        match &shape.shape {
            egui::Shape::LineSegment { points, .. } => {
                assert!(points.iter().all(|&point| plot.contains(point)));
                dashed = true;
            }
            egui::Shape::Path(path) => {
                assert!(path.points.iter().all(|&point| plot.contains(point)));
                solid.push(
                    path.points
                        .iter()
                        .map(|pos| [pos.x - plot.left(), pos.y - plot.top()])
                        .collect(),
                );
            }
            _ => {}
        }
    }
    assert!(dashed && !solid.is_empty(), "both contours must be drawn");
    output.drop_without_applying_deltas();
    if scrolled {
        scroll_inspector(h, inspector, 300.);
    }
    solid
}

fn visible_text(output: &egui::FullOutput, caption: &str) -> Option<egui::Rect> {
    output.shapes.iter().find_map(|shape| {
        let egui::Shape::Text(text) = &shape.shape else {
            return None;
        };
        let text_rect = egui::Rect::from_min_size(text.pos, text.galley.size());
        (text.galley.text() == caption && shape.clip_rect.contains_rect(text_rect))
            .then_some(text_rect)
    })
}

fn scroll_to_cutaway_label(
    h: &mut Harness,
    size: egui::Vec2,
    caption: &str,
) -> (egui::Pos2, egui::FullOutput, bool) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let inspector = egui::pos2((viewport.right() + size.x) * 0.5, viewport.center().y);
    for scrolled in [false, true] {
        let output = h.render(vec![]);
        if visible_text(&output, caption).is_some() {
            return (inspector, output, scrolled);
        }
        output.drop_without_applying_deltas();
        scroll_inspector(h, inspector, -180.);
    }
    panic!("{caption} must fit within the Inspector");
}

fn scroll_inspector(h: &mut Harness, position: egui::Pos2, amount: f32) {
    h.frame(vec![
        egui::Event::PointerMoved(position),
        egui::Event::MouseWheel {
            phase: egui::TouchPhase::Move,
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., amount),
            modifiers: egui::Modifiers::NONE,
        },
    ]);
    for _ in 0..10 {
        h.frame(vec![]);
    }
}

/// AC2 for Model tools: a right-click on a complete Fillet applies it exactly
/// as Apply does and ends the tool.
#[test]
fn right_click_applies_a_complete_model_fillet_and_ends_the_tool() {
    let (document, body) = box_document();
    let mut h = Harness::new(document);
    open_fillet(&mut h, body.body);
    pick_edge(&mut h, body.producer);
    assert_eq!(h.revision(), 0);
    right_click(&mut h);
    h.until("the right-click to apply the fillet", |app| {
        app.current().session.revision() == 1
    });
    assert!(!h.modeling(), "the tool ended");
    assert!(
        h.app.message.contains("right-click repeats"),
        "{}",
        h.app.message
    );
    let document = h.app.current().session.document().clone();
    let EntityData::Part { features, .. } = &document.get(body.body).unwrap().data else {
        panic!("Part expected")
    };
    model::read_edge_treatment(&document, *features.last().unwrap()).unwrap();
}

/// AC3 for Model tools: in Select, a plain right-click restarts the last
/// tool with the 3 mm radius it was applied with.
#[test]
fn right_click_in_select_repeats_the_model_fillet_with_its_radius() {
    let (document, body) = box_document();
    let mut h = Harness::new(document);
    open_fillet(&mut h, body.body);
    assert_ne!(size_text(&h).as_deref(), Some("3"), "the default differs");
    pick_edge(&mut h, body.producer);
    // Enter in the Radius field applies, as Apply does (CAD-410).
    h.type_into_field_and_enter("Radius", "3");
    h.until("the 3 mm fillet", |app| {
        app.current().session.revision() == 1
    });
    assert!(!h.modeling());
    let document = h.app.current().session.document().clone();
    assert!((last_radius_mm(&document, body.body) - 3.).abs() < 1e-9);
    wait_current(&mut h);
    select_part(&mut h, body.body);
    right_click(&mut h);
    h.frame(vec![]);
    assert!(fillet_active(&h), "{}", h.app.message);
    assert!(h.app.message.contains("repeated"), "{}", h.app.message);
    assert_eq!(size_text(&h).as_deref(), Some("3"), "the radius is kept");
    assert_eq!(h.revision(), 1, "repeating commits nothing");
    // A fresh Fillet from the ribbon starts from the default again.
    h.key(egui::Key::Escape);
    open_fillet(&mut h, body.body);
    assert_ne!(size_text(&h).as_deref(), Some("3"));
}

/// AC2: an incomplete Model tool ends on right-click or Enter without
/// changing the document; Escape still cancels.
#[test]
fn right_click_or_enter_ends_an_incomplete_model_tool_unchanged() {
    let (document, body) = box_document();
    let mut h = Harness::new(document.clone());
    open_fillet(&mut h, body.body);
    right_click(&mut h);
    assert!(!h.modeling());
    assert_eq!(h.app.current().session.document(), &document);
    assert!(h.app.message.contains("ended"), "{}", h.app.message);
    open_fillet(&mut h, body.body);
    h.key(egui::Key::Enter);
    assert!(!h.modeling());
    assert_eq!(h.app.current().session.document(), &document);
    open_fillet(&mut h, body.body);
    h.key(egui::Key::Escape);
    assert!(!h.modeling());
    assert_eq!(h.revision(), 0);
}

/// AC3: a right-drag in the Model viewport navigates and does not repeat.
#[test]
fn a_right_drag_in_the_model_viewport_does_not_repeat_the_tool() {
    let (document, body) = box_document();
    let mut h = Harness::new(document);
    open_fillet(&mut h, body.body);
    h.key(egui::Key::Escape);
    assert!(!h.modeling());
    select_part(&mut h, body.body);
    let camera = h.app.current().sketch.camera;
    let start = viewport_corner(&h);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![egui::Event::PointerMoved(start)]);
    h.frame(vec![button(start, true)]);
    for i in 1..=8 {
        h.frame(vec![egui::Event::PointerMoved(
            start + egui::vec2(6. * i as f32, 4. * i as f32),
        )]);
    }
    h.frame(vec![button(start + egui::vec2(48., 32.), false)]);
    h.frame(vec![]);
    assert!(!h.modeling(), "a right-drag does not repeat the tool");
    assert_ne!(h.app.current().sketch.camera, camera, "the drag navigated");
}

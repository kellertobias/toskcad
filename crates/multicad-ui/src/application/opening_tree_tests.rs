//! CAD-428: doors, windows and cutouts are listed under the wall that hosts
//! them in the model tree, from the canonical wall source. Selecting one
//! selects it in the 3D view (its reveal faces), the 2D plan (its footprint)
//! and the Inspector; adding, removing and moving it to another wall update
//! the tree, and so does reopening the saved file.
use super::ui_harness::Harness;
use super::*;
use crate::{icons::Icon, model_tree::NodeKind};
use multicad_core::model::{
    self, BodyOutput, Hinge, Justification, NewType, NewTypeKind, Opening, OpeningKind,
    OpeningTypeDefinition, Swing, WallChange, WallDefinition, WallOpeningChange, WallRequest,
    WallTypeDefinition, length,
};
use std::collections::BTreeSet;

struct Room {
    document: Document,
    north: EntityId,
    north_part: EntityId,
    south: EntityId,
    south_part: EntityId,
    door: EntityId,
    window: EntityId,
    window_type: EntityId,
}
/// Two parallel 6 m walls 3 m apart; the north wall hosts a door and a
/// window.
fn room() -> Room {
    let mut session = Session::new(Document::new("Hosted openings").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let wall_type = NewType::new(
        "Block 200",
        NewTypeKind::Wall(WallTypeDefinition {
            thickness: length(200.),
            height: length(2500.),
            justification: Justification::Center,
            material: None,
        }),
    );
    let door_type = NewType::new(
        "Door 900",
        NewTypeKind::Opening(OpeningTypeDefinition {
            kind: OpeningKind::Door {
                hinge: Hinge::Start,
                swing: Swing::Left,
            },
            width: length(900.),
            height: length(2100.),
            sill: length(0.),
        }),
    );
    let window_type = NewType::new(
        "Window 1200",
        NewTypeKind::Opening(OpeningTypeDefinition {
            kind: OpeningKind::Window,
            width: length(1200.),
            height: length(1200.),
            sill: length(900.),
        }),
    );
    let opening = |ty: EntityId, offset: f64| Opening {
        door_orientation: None,
        id: EntityId::new(),
        opening_type: ty,
        segment: 0,
        offset: length(offset),
        width: None,
        height: None,
        sill: None,
    };
    let door = opening(door_type.id, 1000.);
    let window = opening(window_type.id, 3500.);
    let mut created = vec![];
    let mut types = vec![wall_type.clone(), door_type, window_type.clone()];
    for (name, y, openings) in [
        ("North wall", 3000., vec![door.clone(), window.clone()]),
        ("South wall", 0., vec![]),
    ] {
        let request = WallRequest::new(
            name,
            WallDefinition {
                route: None,
                tilt_deg: 0.,
                stair_cut: None,
                automatic_slab: false,
                layer_placement: None,
                output: BodyOutput {
                    body: EntityId::new(),
                },
                wall_type: wall_type.id,
                path: vec![[length(0.), length(y)], [length(6000.), length(y)]],
                closed: false,
                level: model::levels(session.document())
                    .next()
                    .map(|level| level.id),
                base_z: length(0.),
                thickness: None,
                height: None,
                justification: None,
                openings,
                cutouts: vec![],
            },
        );
        let prepared = model::prepare_wall_change(
            &session,
            session.revision(),
            actor(),
            &types,
            &WallChange::Create(&request),
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        types.clear();
        created.push((request.feature, request.body));
    }
    Room {
        document: session.document().clone(),
        north: created[0].0,
        north_part: created[0].1,
        south: created[1].0,
        south_part: created[1].1,
        door: door.id,
        window: window.id,
        window_type: window_type.id,
    }
}

/// (row, parent row) for every row of the model tree.
fn tree(h: &mut Harness) -> Vec<(crate::model_tree::TreeRow, Option<EntityId>)> {
    let p = h.app.current_mut();
    let rows = p.sketch.tree_rows_for_tests(&p.session);
    let mut out = vec![];
    let mut parents: Vec<EntityId> = vec![];
    for row in rows {
        parents.truncate(row.depth);
        let parent = row
            .depth
            .checked_sub(1)
            .and_then(|d| parents.get(d))
            .copied();
        parents.push(row.id);
        out.push((row, parent));
    }
    out
}
/// The hosted openings under `part`: (identity, type label, icon, name).
fn children(h: &mut Harness, part: EntityId) -> Vec<(EntityId, &'static str, Icon, String)> {
    tree(h)
        .into_iter()
        .filter(|(row, parent)| *parent == Some(part) && row.kind == NodeKind::Opening)
        .map(|(row, _)| (row.id, row.type_label(), row.icon(), row.name.clone()))
        .collect()
}
fn ready(h: &mut Harness, what: &str) {
    h.until(what, |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
}
fn apply(h: &mut Harness) {
    apply_named(h, "Apply");
}
fn apply_named(h: &mut Harness, label: &str) {
    h.until("an applicable opening preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let revision = h.app.current().session.revision();
    h.click_label(label);
    h.until("the applied opening change", |app| {
        app.current().session.revision() == revision + 1
    });
    ready(h, "the rebuilt walls");
}

#[test]
fn configured_window_types_save_preview_place_reuse_and_reopen_from_the_native_inspector() {
    use crate::camera::Camera;
    use multicad_core::{model::WindowPanelMotion, project_file};

    fn click_picker(h: &mut Harness, label: &str) {
        h.frame(vec![]);
        let boundary = h.app.current().sketch.viewport_rect.unwrap().max.x;
        let frame = h.render(vec![]);
        let position = frame
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .filter(|(_, node)| node.label() == Some(label))
            .filter_map(|(_, node)| node.bounds())
            .find(|bounds| bounds.x0 as f32 >= boundary)
            .map(|bounds| {
                egui::pos2(
                    ((bounds.x0 + bounds.x1) * 0.5) as f32,
                    ((bounds.y0 + bounds.y1) * 0.5) as f32,
                )
            })
            .or_else(|| {
                frame.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == label && t.pos.x >= boundary => {
                        Some(t.pos + t.galley.size() * 0.5)
                    }
                    _ => None,
                })
            });
        frame.drop_without_applying_deltas();
        h.click_at(position.unwrap_or_else(|| panic!("Missing window inspector control {label}")));
    }

    fn start_window(h: &mut Harness) {
        h.click_label("Window");
        assert!(h.modeling());
    }

    fn choose_type(h: &mut Harness, choice: &str) {
        let first = model::opening_types(h.app.current().session.document())
            .find(|entity| {
                model::read_opening_type(h.app.current().session.document(), entity.id)
                    .is_ok_and(|ty| ty.kind.is_window())
            })
            .unwrap()
            .name
            .clone();
        if first != choice {
            click_picker(h, &first);
            click_picker(h, choice);
        }
    }

    fn save_type(h: &mut Harness, name: &str) -> EntityId {
        let revision = h.revision();
        let opening_count = model::hosted_openings(h.app.current().session.document()).len();
        click_picker(h, "Save window type");
        h.until("the saved named window type", |app| {
            app.current().session.revision() == revision + 1
        });
        assert!(h.modeling());
        let document = h.app.current().session.document();
        assert_eq!(model::hosted_openings(document).len(), opening_count);
        let ty = model::opening_types(document)
            .find(|entity| entity.name == name)
            .unwrap()
            .id;
        ready(h, "the scene after saving the reusable type");
        ty
    }

    fn switch_view(h: &mut Harness, plan: bool) {
        let current_plan = h.app.current().sketch.architecture_recall().plan;
        if plan != current_plan {
            h.click_label(if plan { "3D" } else { "2D" });
        }
        assert_eq!(h.app.current().sketch.architecture_recall().plan, plan);
    }

    fn place(h: &mut Harness, plan: bool, point: [f32; 3]) {
        assert_eq!(h.app.current().sketch.architecture_recall().plan, plan);
        h.app.current_mut().sketch.camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: if plan {
                std::f32::consts::FRAC_PI_2
            } else {
                0.2
            },
            target: point,
            scale: 0.125,
            ..Default::default()
        };
        h.frame(vec![]);
        let sketch = &h.app.current().sketch;
        let rect = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project(point, rect);
        assert!(rect.contains(egui::pos2(x, y)));
        h.click_at(egui::pos2(x, y));
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        apply(h);
    }

    let original = room();
    let legacy_window = model::read_wall(&original.document, original.north)
        .unwrap()
        .openings
        .into_iter()
        .find(|opening| opening.id == original.window)
        .unwrap();
    let mut h = Harness::with_size(original.document, egui::vec2(1360., 1050.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    if h.texts().iter().all(|text| text != "Window") {
        h.click_label("Room");
    }

    switch_view(&mut h, true);
    start_window(&mut h);
    choose_type(&mut h, "New type…");
    h.type_into_field("Type name", "Asymmetric casement");
    h.type_into_field("Panel 1 width", "400");
    h.type_into_field("Panel 2 width", "900");
    let texts = h.texts();
    assert!(texts.iter().any(|label| label == "Hinged left"));
    assert!(texts.iter().any(|label| label == "Hinged right"));
    let hinged = save_type(&mut h, "Asymmetric casement");
    place(&mut h, true, [2050., 0., 0.]);

    switch_view(&mut h, false);
    start_window(&mut h);
    choose_type(&mut h, "New type…");
    h.type_into_field("Type name", "Two-track slider");
    h.type_into_field("Panel 1 width", "650");
    h.type_into_field("Panel 2 width", "550");
    click_picker(&mut h, "Panel 1 motion");
    click_picker(&mut h, "Sliding right");
    click_picker(&mut h, "Panel 2 motion");
    click_picker(&mut h, "Sliding left");
    let texts = h.texts();
    assert!(texts.iter().any(|label| label == "Sliding left"));
    assert!(texts.iter().any(|label| label == "Sliding right"));
    let slider = save_type(&mut h, "Two-track slider");
    place(&mut h, false, [4200., -100., 1200.]);

    switch_view(&mut h, true);
    start_window(&mut h);
    choose_type(&mut h, "Asymmetric casement");
    place(&mut h, true, [2650., 3000., 0.]);

    let project =
        project_file::ProjectFile::new(h.app.current().session.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reloaded = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(reloaded, project.document);
    for (id, widths, motions) in [
        (
            hinged,
            [400., 900.],
            [
                WindowPanelMotion::Hinged {
                    hinge: Hinge::Start,
                },
                WindowPanelMotion::Hinged { hinge: Hinge::End },
            ],
        ),
        (
            slider,
            [650., 550.],
            [
                WindowPanelMotion::Sliding {
                    direction: Hinge::End,
                },
                WindowPanelMotion::Sliding {
                    direction: Hinge::Start,
                },
            ],
        ),
    ] {
        let definition = model::read_opening_type(&reloaded, id).unwrap();
        let panels = definition.kind.window_panels().unwrap();
        assert_eq!(
            panels
                .iter()
                .map(|panel| panel.width_mm)
                .collect::<Vec<_>>(),
            widths
        );
        assert_eq!(
            panels.iter().map(|panel| panel.motion).collect::<Vec<_>>(),
            motions
        );
    }
    let south = model::read_wall(&reloaded, original.south).unwrap();
    let north = model::read_wall(&reloaded, original.north).unwrap();
    assert!(north.openings.contains(&legacy_window));
    for (host, opening_type, offset) in [
        (&south, hinged, 1400.),
        (&south, slider, 3600.),
        (&north, hinged, 2000.),
    ] {
        let opening = host
            .openings
            .iter()
            .find(|opening| opening.opening_type == opening_type)
            .unwrap();
        assert_eq!(opening.offset, length(offset));
        assert_eq!(opening.width, None);
    }
}

#[test]
fn german_door_on_closed_room_with_automatic_floor_previews_applies_and_reopens() {
    use crate::localization::Language;
    use multicad_core::project_file;
    use multicad_model::Compiler;

    let actor = || Actor::local(Channel::Ui);
    let mut session = Session::new(Document::new("Tür im geschlossenen Raum").unwrap()).unwrap();
    let (level, prepared) = model::prepare_level(
        &session,
        0,
        actor(),
        "Erdgeschoss",
        &model::LevelDefinition {
            elevation: length(0.),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let wall_type = NewType::new(
        "Mauerwerk 200",
        NewTypeKind::Wall(WallTypeDefinition {
            thickness: length(200.),
            height: length(2500.),
            justification: Justification::Center,
            material: None,
        }),
    );
    let door_name = "Eingang 900";
    let door_type = NewType::new(
        door_name,
        NewTypeKind::Opening(OpeningTypeDefinition {
            kind: OpeningKind::Door {
                hinge: Hinge::Start,
                swing: Swing::Left,
            },
            width: length(900.),
            height: length(2100.),
            sill: length(0.),
        }),
    );
    let door_type_id = door_type.id;
    let room = WallRequest::new(
        "Raumwand",
        WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: true,
            layer_placement: None,
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type: wall_type.id,
            path: [[0., 0.], [6000., 0.], [6000., 4000.], [0., 4000.]]
                .map(|point| point.map(length))
                .to_vec(),
            closed: true,
            level: Some(level),
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let prepared = model::prepare_wall_change(
        &session,
        session.revision(),
        actor(),
        &[wall_type, door_type],
        &WallChange::Create(&room),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let source = session.document().clone();
    let floor = model::slabs(&source).next().unwrap().id;
    let floor_source = model::read_slab(&source, floor).unwrap();
    assert_eq!(floor_source.room_walls, [room.feature]);

    let native_volumes = |document: &Document, revision| {
        let compiled = Compiler::default().compile(document, revision).unwrap();
        let snapshot = compiled.snapshot();
        assert_eq!(snapshot.bodies.len(), 2);
        assert_eq!(snapshot.bodies[&room.body], room.feature);
        assert_eq!(snapshot.bodies[&floor_source.output.body], floor);
        [room.feature, floor].map(|id| {
            let shape = &snapshot.shapes[&id];
            assert_eq!(shape.solid_count, 1);
            shape.volume_mm3
        })
    };
    let [wall_volume, floor_volume] = native_volumes(&source, 0);
    let check_cut = |document: &Document, revision| {
        let [wall, slab] = native_volumes(document, revision);
        let expected = wall_volume - 900. * 2100. * 200.;
        assert!(
            (wall - expected).abs() < 1e-3,
            "wall volume {wall}, expected {expected}"
        );
        assert!(
            (slab - floor_volume).abs() < 1e-3,
            "slab volume {slab}, expected {floor_volume}"
        );
        assert_eq!(model::read_slab(document, floor).unwrap(), floor_source);
    };
    let apply_german = |h: &mut Harness| {
        let revision = h.revision();
        let before = h.app.current().session.document().clone();
        h.until("an applicable door preview", |app| {
            let p = app.current();
            assert_eq!(p.sketch.model_for_tests().error(), None, "door preview");
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        assert_eq!(h.revision(), revision);
        assert_eq!(h.app.current().session.document(), &before);
        h.click_label("Übernehmen");
        h.until("the applied door change", |app| {
            app.current().session.revision() == revision + 1
        });
        ready(h, "the rebuilt room");
    };

    let mut h = Harness::new(source);
    h.app.set_system_language(Language::German);
    h.click_label("Architektur");
    h.click_label("Tür");
    h.type_into_field("Versatz entlang des Segments", "1000 mm");
    apply_german(&mut h);
    let placed = h.app.current().session.document().clone();
    let placed_wall = model::read_wall(&placed, room.feature).unwrap();
    let [door] = placed_wall.openings.as_slice() else {
        panic!("expected one new door");
    };
    let id = door.id;
    assert_eq!(door.opening_type, door_type_id);
    assert_eq!(door.offset, length(1000.));
    let host = model::opening_host(&placed, id).unwrap();
    assert_eq!((host.wall, host.part), (room.feature, room.body));
    check_cut(&placed, h.revision());

    h.click_label(door_name);
    h.click_label("door bearbeiten");
    h.type_into_field("Versatz entlang des Segments", "1400 mm");
    apply_german(&mut h);
    let edited = h.app.current().session.document().clone();
    let mut expected = placed_wall;
    expected.openings[0].offset = length(1400.);
    assert_eq!(model::read_wall(&edited, room.feature).unwrap(), expected);
    check_cut(&edited, h.revision());

    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    ready(&mut h, "the room after Undo");
    assert_eq!(h.app.current().session.document(), &placed);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    ready(&mut h, "the room after Redo");
    assert_eq!(h.app.current().session.document(), &edited);

    let mut bytes = vec![];
    let project = project_file::ProjectFile::new(edited.clone()).unwrap();
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(reopened, edited);
    check_cut(&reopened, 0);
    let mut again = Harness::new(reopened);
    again.app.set_system_language(Language::German);
    assert_eq!(
        children(&mut again, room.body),
        [(id, "Door", Icon::Door, door_name.to_owned())]
    );
    again.click_label(door_name);
    again.click_label("door bearbeiten");
    assert!(again.modeling());
    assert_eq!(again.revision(), 0);
}

#[test]
fn door_swing_diagrams_apply_each_orientation_and_reopen_in_english_and_german() {
    use crate::localization::Language;
    use multicad_core::{model::DoorOrientation, project_file};

    let fixture = room();
    let north = model::read_wall(&fixture.document, fixture.north).unwrap();
    let door_type = north.openings[0].opening_type;
    let saved_type = model::read_opening_type(&fixture.document, door_type).unwrap();
    let mut session = Session::new(fixture.document).unwrap();
    let prepared = model::prepare_wall_opening(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        fixture.north,
        &[],
        &WallOpeningChange::Remove(fixture.door),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();

    let expected = [
        (Hinge::Start, Swing::Left),
        (Hinge::End, Swing::Left),
        (Hinge::Start, Swing::Right),
        (Hinge::End, Swing::Right),
    ]
    .map(|(hinge, swing)| DoorOrientation { hinge, swing });
    for (language, size, width, workspace, tool, edit, apply, labels) in [
        (
            Language::English,
            egui::vec2(1360., 860.),
            288.,
            "Architecture",
            "Door",
            "Edit door",
            "Apply",
            [
                "Start jamb, swing left",
                "End jamb, swing left",
                "Start jamb, swing right",
                "End jamb, swing right",
            ],
        ),
        (
            Language::German,
            egui::vec2(1024., 600.),
            180.,
            "Architektur",
            "Tür",
            "door bearbeiten",
            "Übernehmen",
            [
                "Scharnier am Wandanfang, öffnet nach links",
                "Scharnier am Wandende, öffnet nach links",
                "Scharnier am Wandanfang, öffnet nach rechts",
                "Scharnier am Wandende, öffnet nach rechts",
            ],
        ),
    ] {
        let open = |document| {
            let mut h = Harness::with_size(document, size);
            h.app.set_system_language(language);
            h.ctx.data_mut(|data| {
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
            h
        };
        let diagrams = |h: &mut Harness, selected| {
            h.frame(vec![]);
            if language == Language::German {
                // The compact Inspector scrolls above its pinned Apply row.
                // Bring both rows into the scroll viewport before clicking them.
                for _ in 0..8 {
                    let output = h.render(vec![]);
                    let bounds: Vec<_> = output
                        .platform_output
                        .accesskit_update
                        .as_ref()
                        .unwrap()
                        .nodes
                        .iter()
                        .filter(|(_, node)| {
                            node.role() == egui::accesskit::Role::RadioButton
                                && node.label().is_some_and(|label| labels.contains(&label))
                        })
                        .filter_map(|(_, node)| node.bounds())
                        .collect();
                    output.drop_without_applying_deltas();
                    let delta = if bounds.iter().any(|tile| tile.y1 > 450.) {
                        -100.
                    } else if bounds.iter().any(|tile| tile.y0 < 160.) {
                        100.
                    } else {
                        break;
                    };
                    h.frame(vec![
                        egui::Event::PointerMoved(egui::pos2(size.x - width * 0.5, 335.)),
                        egui::Event::MouseWheel {
                            phase: egui::TouchPhase::Move,
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0., delta),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]);
                    for _ in 0..8 {
                        h.frame(vec![]);
                    }
                }
            }
            let out = h.render(vec![]);
            let paths = lines(&out.shapes);
            let arcs: Vec<_> = paths
                .iter()
                .filter(|path| path.points.len() == 25)
                .map(|path| egui::Rect::from_points(&path.points))
                .collect();
            let hint = language.text("Viewed along the wall from start to end");
            let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let tiles = std::array::from_fn::<_, 4, _>(|index| {
                let label = labels[index];
                let (id, node) = nodes
                    .iter()
                    .find(|(_, node)| {
                        node.role() == egui::accesskit::Role::RadioButton
                            && node.label() == Some(label)
                    })
                    .unwrap_or_else(|| panic!("missing swing diagram {label}"));
                assert!(!node.is_disabled(), "{label}");
                assert_eq!(node.description(), Some(hint));
                let toggled = if index == selected {
                    egui::accesskit::Toggled::True
                } else {
                    egui::accesskit::Toggled::False
                };
                assert_eq!(node.toggled(), Some(toggled), "{label}");
                let bounds = node.bounds().unwrap();
                let tile = egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                );
                assert!(tile.is_positive());
                assert!(tile.left() >= size.x - width - 1. && tile.right() <= size.x);
                assert!(
                    tile.top() >= 0. && tile.bottom() <= size.y,
                    "{label}: {tile:?}"
                );
                assert!(
                    arcs.iter().any(|arc| tile.contains_rect(*arc)),
                    "missing painted swing arc for {label} at {tile:?}, arcs: {arcs:?}"
                );
                if index == selected {
                    assert!(
                        out.shapes.iter().any(|entry| matches!(
                            &entry.shape,
                            egui::Shape::Rect(rect) if rect.stroke.width == 2.
                                && rect.rect.min.distance(tile.min) < 1.
                                && rect.rect.max.distance(tile.max) < 1.
                                && entry.clip_rect.contains_rect(rect.rect)
                        )),
                        "missing two-point selection outline for {label} at {tile:?}"
                    );
                }
                (tile, *id)
            });
            out.drop_without_applying_deltas();
            let bounds = tiles.map(|(bounds, _)| bounds);
            let [first, second, third, fourth] = bounds;
            for (index, tile) in bounds.iter().enumerate() {
                assert!(bounds[..index].iter().all(|other| !tile.intersects(*other)));
            }
            let same_row = |a: egui::Rect, b: egui::Rect| (a.top() - b.top()).abs() < 1.;
            assert!(same_row(first, second) && same_row(third, fourth));
            if language == Language::German {
                assert!(third.top() > first.bottom());
            } else {
                assert!(same_row(first, third));
            }
            tiles
        };

        // The compact layout can put these rows outside the Model Tree's visible area.
        // Select the fixture entities by identity so all four diagram choices run at either size.
        let select = |h: &mut Harness, id| {
            h.app
                .current_mut()
                .sketch
                .set_tree_selection_for_tests([id].into());
        };
        let mut h = open(session.document().clone());
        h.click_label(workspace);
        select(&mut h, fixture.south_part);
        h.click_label(tool);
        let mut selected = 0;
        let mut saved_id = None;
        for choice in [1, 2, 3, 0] {
            if let Some(id) = saved_id {
                select(&mut h, id);
                h.click_label(edit);
            }
            let mut tiles = diagrams(&mut h, selected);
            let before = h.app.current().session.document().clone();
            if saved_id.is_none() {
                h.until("an applicable door preview before keyboard input", |app| {
                    let p = app.current();
                    p.sketch.model_can_apply(&p.session, &p.resources)
                });
                let revision = h.revision();
                h.frame(vec![egui::Event::AccessKitActionRequest(
                    egui::accesskit::ActionRequest {
                        action: egui::accesskit::Action::Focus,
                        target_node: tiles[2].1,
                        target_tree: egui::accesskit::TreeId::ROOT,
                        data: None,
                    },
                )]);
                h.key(egui::Key::Enter);
                assert_eq!(h.revision(), revision, "Enter must select without applying");
                tiles = diagrams(&mut h, 2);
            }
            h.click_at(tiles[choice].0.center());
            diagrams(&mut h, choice);
            assert_eq!(h.app.current().session.document(), &before);
            apply_named(&mut h, apply);
            let document = h.app.current().session.document();
            let wall = model::read_wall(document, fixture.south).unwrap();
            let [door] = wall.openings.as_slice() else {
                panic!("expected one door on the selected wall");
            };
            let id = *saved_id.get_or_insert(door.id);
            assert_eq!(door.id, id);
            assert_eq!(door.opening_type, door_type);
            assert_eq!(door.door_orientation, Some(expected[choice]));
            assert_eq!(
                model::opening_host(document, id).unwrap().part,
                fixture.south_part
            );
            assert_eq!(
                model::read_opening_type(document, door_type).unwrap(),
                saved_type
            );
            selected = choice;
        }

        let file =
            project_file::ProjectFile::new(h.app.current().session.document().clone()).unwrap();
        let mut bytes = vec![];
        project_file::write(&file, &mut bytes, Default::default()).unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project
        .document;
        let mut again = open(reopened);
        select(&mut again, saved_id.unwrap());
        again.click_label(edit);
        diagrams(&mut again, selected);
        let wall = model::read_wall(again.app.current().session.document(), fixture.south).unwrap();
        assert_eq!(Some(wall.openings[0].id), saved_id);
        assert_eq!(wall.openings[0].door_orientation, Some(expected[selected]));
        assert_eq!(again.revision(), 0);
    }
}

/// Every painted line, flattened.
fn lines(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::epaint::PathShape> {
    fn walk(shape: &egui::Shape, out: &mut Vec<egui::epaint::PathShape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| walk(s, out)),
            egui::Shape::Path(path) => out.push(path.clone()),
            _ => {}
        }
    }
    let mut out = vec![];
    for clipped in shapes {
        walk(&clipped.shape, &mut out);
    }
    out
}

#[test]
fn hosted_doors_and_windows_list_under_their_wall_select_everywhere_and_follow_edits() {
    let r = room();
    let mut h = Harness::new(r.document.clone());
    let source = h.app.current().session.document().clone();

    // Each wall lists the openings its source hosts, with type and glyph.
    assert_eq!(
        children(&mut h, r.north_part),
        vec![
            (r.door, "Door", Icon::Door, "Door 900".into()),
            (r.window, "Window", Icon::Window, "Window 1200".into()),
        ]
    );
    assert!(children(&mut h, r.south_part).is_empty());

    // A click on the door row selects the opening: its reveal faces on the
    // wall in 3D and the Inspector, without changing the document.
    h.click_label("Door 900");
    h.until("the door selection", |app| {
        app.current().sketch.tree_selection_for_tests() == &BTreeSet::from([r.door])
    });
    h.frame(vec![]);
    let solid = h.app.current().sketch.solid_for_tests();
    assert_eq!(solid.selected_openings(), &BTreeSet::from([r.door]));
    assert!(solid.selected_ids().is_empty(), "no Part is selected");
    let faces = solid.selected_member_faces().to_vec();
    assert!(
        faces.len() >= 3 && faces.iter().all(|(instance, _)| *instance == r.north_part),
        "the door's jambs and head on the north wall: {faces:?}"
    );
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "Door · Door 900"), "{texts:?}");
    assert!(
        texts
            .iter()
            .any(|t| t == "Hosted by North wall · segment 1"),
        "{texts:?}"
    );
    assert_eq!(h.app.current().session.document(), &source);

    // Adding an opening to the south wall lists it there.
    let added = Opening {
        door_orientation: None,
        id: EntityId::new(),
        opening_type: r.window_type,
        segment: 0,
        offset: length(500.),
        width: None,
        height: None,
        sill: None,
    };
    {
        let session = &mut h.app.current_mut().session;
        let prepared = model::prepare_wall_opening(
            session,
            session.revision(),
            Actor::local(Channel::Ui),
            r.south,
            &[],
            &WallOpeningChange::AddOpening(added.clone()),
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
    }
    ready(&mut h, "the added window");
    assert_eq!(
        children(&mut h, r.south_part)
            .iter()
            .map(|c| c.0)
            .collect::<Vec<_>>(),
        vec![added.id]
    );

    // Edit door → Move to wall: one Apply moves it under the south wall.
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([r.door]));
    h.frame(vec![]);
    h.click_label("Edit door");
    h.until("the door form", |app| {
        app.current().sketch.model_interaction_active()
    });
    {
        let p = h.app.current_mut();
        let document = p.session.document().clone();
        p.sketch
            .model_for_tests_mut()
            .rehost_opening_for_tests(&document, Some(r.south))
            .unwrap();
    }
    let texts = h.texts();
    assert!(
        texts.iter().any(|t| t == "Move to wall"),
        "the door form offers Move to wall: {texts:?}"
    );
    apply(&mut h);
    let session = &h.app.current().session;
    assert_eq!(
        session.activity().last().map(|a| a.label.as_str()),
        Some("Move door to South wall")
    );
    assert_eq!(
        model::opening_host(session.document(), r.door)
            .unwrap()
            .wall,
        r.south
    );
    assert_eq!(
        children(&mut h, r.north_part)
            .iter()
            .map(|c| c.0)
            .collect::<Vec<_>>(),
        vec![r.window]
    );
    assert_eq!(
        children(&mut h, r.south_part)
            .iter()
            .map(|c| c.0)
            .collect::<Vec<_>>(),
        vec![added.id, r.door]
    );

    // Remove the window through its form: it leaves the tree.
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(BTreeSet::from([r.window]));
    h.frame(vec![]);
    h.click_label("Edit window");
    h.until("the window form", |app| {
        app.current().sketch.model_interaction_active()
    });
    h.click_label("Remove this window on Apply");
    apply(&mut h);
    assert!(model::opening_host(h.app.current().session.document(), r.window).is_none());
    assert!(children(&mut h, r.north_part).is_empty());
    assert!(
        tree(&mut h).iter().all(|(row, _)| row.id != r.window),
        "a removed opening leaves no row"
    );

    // Saving and reopening keeps the hierarchy: it is the wall source.
    let file =
        multicad_core::project_file::ProjectFile::new(h.app.current().session.document().clone())
            .unwrap();
    let mut bytes = vec![];
    multicad_core::project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let reopened = multicad_core::project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let before_south = children(&mut h, r.south_part);
    let mut again = Harness::new(reopened);
    assert_eq!(children(&mut again, r.south_part), before_south);
    assert!(children(&mut again, r.north_part).is_empty());
    let _ = r.north;
}

/// The 2D plan emphasizes a selected opening's footprint on its drawn wall,
/// from the canonical wall source; openings of walls not in the plan and
/// unselected openings are not drawn.
#[test]
fn architecture_plan_outlines_the_selected_opening_footprint() {
    let r = room();
    let session = Session::new(r.document.clone()).unwrap();
    let ctx = egui::Context::default();
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
    let camera = crate::camera::Camera {
        yaw: 0.,
        pitch: std::f32::consts::FRAC_PI_2,
        perspective: false,
        target: [3000., 1500., 0.],
        ..Default::default()
    };
    let paint = |sources: BTreeSet<EntityId>, selected: BTreeSet<EntityId>| {
        let plan = crate::viewport::ArchitecturePlan {
            source_hash: multicad_core::project_file::ContentHash::of(b"plan"),
            sources,
            vectors: vec![],
        };
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ui| {
                plan.paint_openings(ui.painter(), &session, camera, rect, &selected);
            },
        );
        let shapes = lines(&out.shapes);
        out.drop_without_applying_deltas();
        shapes
    };
    let drawn = paint(BTreeSet::from([r.north_part]), BTreeSet::from([r.door]));
    assert_eq!(drawn.len(), 1);
    let footprint = model::opening_footprint(&r.document, session.parameters(), r.door).unwrap();
    // The door spans x 1000–1900 through the 200 mm north wall at y = 3000.
    assert_eq!(
        footprint,
        [
            [1000., 2900.],
            [1900., 2900.],
            [1900., 3100.],
            [1000., 3100.]
        ]
    );
    let expected: Vec<_> = footprint
        .iter()
        .chain(&footprint[..1])
        .map(|p| {
            let q = camera.project([p[0] as f32, p[1] as f32, camera.target[2]], rect);
            egui::pos2(q[0], q[1])
        })
        .collect();
    assert_eq!(drawn[0].points, expected);
    assert!(matches!(drawn[0].stroke.color,
        egui::epaint::ColorMode::Solid(c) if c == egui::Color32::from_rgb(90, 170, 255)));
    assert!(paint(BTreeSet::from([r.south_part]), BTreeSet::from([r.door])).is_empty());
    assert!(paint(BTreeSet::from([r.north_part]), BTreeSet::new()).is_empty());
    let _ = (r.south, r.window);
}

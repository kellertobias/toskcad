use super::{ui_harness::Harness, *};
use multicad_core::{model::*, project_file};

fn reopened(document: &Document) -> Document {
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document
}

fn motion_project() -> (Document, EntityId, EntityId, EntityId) {
    let mut session = Session::new(Document::new("Assembly travel").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let rail = PrimitiveRequest::new(
        "Guide rail",
        PrimitiveParameters::Box {
            size: [10., 20., 30.].map(length),
            frame: Default::default(),
        },
    );
    let prepared = prepare_primitive(&session, 0, actor(), &rail).unwrap();
    session.commit(prepared.prepared).unwrap();
    let mut member = ComponentPlacementRequest::new(rail.body, Default::default());
    member.name = "Rail member".into();
    let prepared = prepare_place_component(&session, session.revision(), actor(), &member).unwrap();
    session.commit(prepared.prepared).unwrap();
    let group = AssemblyRequest::new("Travel mechanism", vec![member.instance], vec![rail.body]);
    let prepared = prepare_assembly(&session, session.revision(), actor(), &group).unwrap();
    session.commit(prepared.prepared).unwrap();
    let mut mounted = ComponentPlacementRequest::new(group.assembly, Default::default());
    mounted.name = "Mounted mechanism".into();
    let prepared =
        prepare_place_component(&session, session.revision(), actor(), &mounted).unwrap();
    session.commit(prepared.prepared).unwrap();
    let values = |z| JointValues {
        translation: [0., 0., z].map(length),
        ..Default::default()
    };
    let joint = JointRequest::new(
        mounted.instance,
        JointParameters {
            kind: JointKind::Slider,
            target: JointAnchor::Frame {
                frame: Box::new(PrimitiveFrame {
                    origin: [40., 20., 5.].map(length),
                    ..Default::default()
                }),
            },
            values: values(20.),
            limits: JointLimits {
                translation: [
                    None,
                    None,
                    Some(JointLimit {
                        min: length(0.),
                        max: length(80.),
                    }),
                ],
                rotation: None,
            },
            ..Default::default()
        },
        vec![],
    );
    let prepared = prepare_joint(&session, session.revision(), actor(), &joint).unwrap();
    session.commit(prepared.prepared).unwrap();
    let mut service_pose = EntityId::default();
    for (name, travel) in [("Closed", 0.), ("Service position", 60.)] {
        let pose = NamedPoseRequest::new(
            name,
            vec![JointPoseValue {
                joint: joint.driver,
                values: values(travel),
            }],
        );
        let prepared = prepare_named_pose(&session, session.revision(), actor(), &pose).unwrap();
        session.commit(prepared.prepared).unwrap();
        if travel > 0. {
            service_pose = pose.pose;
        }
    }
    (
        reopened(session.document()),
        mounted.instance,
        joint.driver,
        service_pose,
    )
}

#[test]
fn compact_motion_inspector_selects_one_study_and_accepts_exact_mm_and_degrees() {
    let (source, instance, ids, factory) = crate::assembly::study_project();
    let mut h = Harness::with_size(source.clone(), egui::vec2(1024., 600.));
    h.app.set_assembly_query_backends(factory);
    h.click_label("Simulation");
    h.click_label("Studies");
    h.click_label("A travel");
    let mut out = h.render(vec![]);
    let nodes = out.platform_output.accesskit_update.take().unwrap().nodes;
    out.drop_without_applying_deltas();
    let bounds = |name| {
        nodes
            .iter()
            .find(|(_, n)| n.label() == Some(name))
            .unwrap()
            .1
            .bounds()
            .unwrap()
    };
    let tabs = ["Joints", "Studies", "Poses"].map(bounds);
    for tab in &tabs[1..] {
        assert_eq!(tab.y0, tabs[0].y0);
        assert!(((tab.x1 - tab.x0) - (tabs[0].x1 - tabs[0].x0)).abs() <= 1.);
    }
    for name in ["A travel", "B travel", "C travel", "D swing"] {
        let row = bounds(name);
        assert!(row.x1 - row.x0 > 0.8 * (tabs[2].x1 - tabs[0].x0));
    }
    h.type_into_field("Exact travel", "4.375");
    h.until("typed linear travel between samples", |app| {
        let p = app.current();
        p.sketch
            .assembly_for_tests()
            .display_scene(&p.session, &p.resources)
            .and_then(|view| view.native_instance_bounds(instance))
            .is_some_and(|bounds| bounds[0][2] == 9.375)
    });
    h.click_label("D swing");
    assert_eq!(
        h.app.current().sketch.assembly_for_tests().saved_view(),
        Some(ids[3])
    );
    h.type_into_field("Exact travel", "32.25");
    h.until("typed angular travel in a descending range", |app| {
        let p = app.current();
        p.sketch
            .assembly_for_tests()
            .display_scene(&p.session, &p.resources)
            .is_some_and(|view| {
                let receipt = view.assembly_evaluation().unwrap();
                let leaf = receipt
                    .leaves
                    .iter()
                    .find(|leaf| leaf.path.root == instance)
                    .unwrap();
                let x = leaf.pose.vector([1., 0., 0.]);
                (multicad_precision::PortableMath::portable_atan2(x[1], x[0]).to_degrees() - 32.25)
                    .abs()
                    < 1e-8
            })
    });
    assert!(h.texts().iter().any(|label| label == "32.25°"));
    h.click_label("Close");
    assert_eq!(h.app.current().session.document(), &source);
    assert_eq!(h.app.current().session.revision(), 0);
}

#[test]
fn editing_a_selected_motion_study_cancels_or_commits_one_undoable_change() {
    let (source, _, ids, factory) = crate::assembly::study_project();
    let mut h = Harness::new(source.clone());
    h.app.set_assembly_query_backends(factory);
    h.click_label("Simulation");
    h.click_label("Studies");
    h.click_label("B travel");
    h.click_label("Edit study");
    h.type_into_field("Study name", "Discard this edit");
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &source);
    h.click_label("B travel");
    h.click_label("Edit study");
    h.type_into_field("Study name", "Short travel");
    h.click_label("Apply");
    let session = &mut h.app.current_mut().session;
    assert_eq!(session.revision(), 1);
    assert_eq!(session.document().get(ids[1]).unwrap().name, "Short travel");
    assert_eq!(
        read_saved_motion_study(session.document(), ids[1]).unwrap(),
        read_saved_motion_study(&source, ids[1]).unwrap()
    );
    session.undo(1, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(session.document(), &source);
}

fn follower_project() -> (Harness, [EntityId; 4]) {
    let (source, driver, ids, factory) = crate::assembly::study_project();
    let part = read_saved_motion_study(&source, ids[0]).unwrap().pairs[0]
        .a
        .root;
    let mut session = Session::new(source).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let [middle, runner, hinge] = [
        ("Rail midpoint", JointKind::Slider, 80.),
        ("Runner", JointKind::Slider, 120.),
        ("Second hinge", JointKind::Revolute, 160.),
    ]
    .map(|(name, kind, x)| {
        let mut instance = ComponentPlacementRequest::new(part, Default::default());
        instance.name = name.into();
        let prepared =
            prepare_place_component(&session, session.revision(), actor(), &instance).unwrap();
        session.commit(prepared.prepared).unwrap();
        let joint = JointRequest::new(
            instance.instance,
            JointParameters {
                kind,
                target: JointAnchor::Frame {
                    frame: Box::new(PrimitiveFrame {
                        origin: [x, 20., 0.].map(length),
                        ..Default::default()
                    }),
                },
                ..Default::default()
            },
            vec![],
        );
        let prepared = prepare_joint(&session, session.revision(), actor(), &joint).unwrap();
        session.commit(prepared.prepared).unwrap();
        instance.instance
    });
    let mut h = Harness::with_size(reopened(session.document()), egui::vec2(1024., 600.));
    h.app.set_assembly_query_backends(factory);
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Simulation");
    h.click_label("Studies");
    (h, [driver, middle, runner, hinge])
}

#[test]
fn linked_motion_study_saves_multiple_sliders_restores_and_removes_a_follower() {
    let (mut h, [driver, middle, runner, _]) = follower_project();
    let before = h.app.current().session.document().clone();
    h.click_label("New study");
    h.type_into_field("Study name", "Linked rails");
    h.click_label("Links");
    h.click_label("Add follower");
    h.click_label("Rail midpoint · Slider");
    h.type_into_field("Multiplier", "-");
    h.click_label("Range");
    assert!(!h.app.enabled(Command::Apply));
    h.click_label("Links");
    h.type_into_field("Multiplier", "0.5");
    h.click_label("Add follower");
    h.click_label("Runner · Slider");
    h.click_label("Preview");
    h.type_into_field("Exact travel", "4.375");
    h.until(
        "simultaneous linked travel between sample positions",
        |app| {
            let p = app.current();
            p.sketch
                .assembly_for_tests()
                .display_scene(&p.session, &p.resources)
                .is_some_and(|view| {
                    [(driver, 9.375), (middle, 2.1875), (runner, 4.375)]
                        .into_iter()
                        .all(|(id, z)| {
                            view.native_instance_bounds(id)
                                .is_some_and(|bounds| bounds[0][2] == z)
                        })
                })
        },
    );
    assert_eq!(h.app.current().session.document(), &before);
    h.until("all inspection replies", |app| app.enabled(Command::Apply));
    h.click_label("Apply");
    let stored = reopened(h.app.current().session.document());
    let id = stored
        .entities()
        .find(|e| e.name == "Linked rails")
        .unwrap()
        .id;
    let study = read_saved_motion_study(&stored, id).unwrap();
    assert_eq!(study.followers.len(), 2);
    assert_eq!(study.followers[0].drive, MotionDrive::Ratio { ratio: 0.5 });
    assert_eq!(study.followers[1].drive, MotionDrive::Ratio { ratio: 1. });
    h.until("stored study source", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    h.resize(egui::vec2(1360., 960.));
    h.click_label("Linked rails");
    h.type_into_field("Exact travel", "8");
    let labels = h.texts();
    assert!(labels.iter().any(|label| label == "Rail midpoint · Slider"));
    assert!(labels.contains(&format!("{} · 0.5 ×", crate::preferences::format_mm(4.))));
    assert!(labels.contains(&format!("{} · 1 ×", crate::preferences::format_mm(8.))));
    h.click_label("Edit study");
    h.click_label("Links");
    h.click_label("Unlink Rail midpoint · Slider");
    h.click_label("Apply");
    let session = &mut h.app.current_mut().session;
    let updated = read_saved_motion_study(session.document(), id).unwrap();
    assert_eq!(updated.followers, study.followers[1..]);
    session.undo(2, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(session.document(), &stored);
}

#[test]
fn linked_motion_study_previews_paired_hinges_and_a_crank_slider_together() {
    let (mut h, [_, middle, _, hinge]) = follower_project();
    h.resize(egui::vec2(1360., 960.));
    let before = h.app.current().session.document().clone();
    h.click_label("D swing");
    h.click_label("Edit study");
    h.click_label("Links");
    h.click_label("Add follower");
    h.click_label("Rail midpoint · Slider");
    h.click_label("Crank slider");
    h.type_into_field("Crank radius", "8");
    h.type_into_field("Rod length", "25");
    h.click_label("Add follower");
    h.click_label("Second hinge · Revolute");
    h.click_label("Preview");
    h.type_into_field("Exact travel", "90");
    h.until("simultaneous slide and hinge rotation", |app| {
        let p = app.current();
        p.sketch
            .assembly_for_tests()
            .display_scene(&p.session, &p.resources)
            .is_some_and(|view| {
                let x = view
                    .assembly_evaluation()
                    .unwrap()
                    .leaves
                    .iter()
                    .find(|leaf| leaf.path.root == hinge)
                    .unwrap()
                    .pose
                    .vector([1., 0., 0.]);
                let z = view.native_instance_bounds(middle).unwrap()[0][2];
                (x[1] - 1.).abs() < 1e-8 && (z - (8. + 25. - (625_f64 - 64.).sqrt())).abs() < 1e-8
            })
    });
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &before);
    assert_eq!(h.app.current().session.revision(), 0);
}

#[test]
fn joint_motion_shortcut_shows_inline_sliders_and_close_restores_source() {
    use egui::accesskit::{Action, ActionData, ActionRequest, Role, TreeId};
    let (source, mounted, _, _) = motion_project();
    let mut h = Harness::new(source.clone());
    h.click_label("Simulation");
    h.click_label("Poses");
    h.app.submit_line("joint-motion".into());
    assert!(!h.app.current().sketch.model_active());
    let mut out = h.render(vec![]);
    let nodes = out.platform_output.accesskit_update.take().unwrap().nodes;
    let label = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Label && node.value() == Some("Z travel"))
        .unwrap()
        .0;
    let slider = nodes
        .iter()
        .find(|(_, node)| node.role() == Role::Slider && node.labelled_by().contains(&label))
        .unwrap()
        .0;
    out.drop_without_applying_deltas();
    h.frame(vec![egui::Event::AccessKitActionRequest(ActionRequest {
        action: Action::SetValue,
        target_node: slider,
        target_tree: TreeId::ROOT,
        data: Some(ActionData::NumericValue(38.125)),
    })]);
    h.until("the joint preview", |app| {
        let p = app.current();
        p.sketch
            .assembly_for_tests()
            .display_scene(&p.session, &p.resources)
            .and_then(|scene| scene.native_instance_bounds(mounted))
            .is_some_and(|bounds| bounds[0][2] == 43.125)
    });
    assert!(!h.app.current().sketch.has_pending_edits());
    assert!(!h.app.enabled(Command::Apply));
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Motion preview · Close restores the starting position")
    );
    h.click_label("Close");
    let p = h.app.current();
    assert!(!p.sketch.model_active());
    assert!(
        p.sketch
            .assembly_for_tests()
            .display_scene(&p.session, &p.resources)
            .is_none()
    );
    assert_eq!(
        p.scene
            .visible()
            .unwrap()
            .native_instance_bounds(mounted)
            .unwrap()[0][2],
        25.
    );
    assert_eq!(p.session.document(), &source);
    assert_eq!(p.session.revision(), 0);
}

#[test]
fn motion_keeps_authored_relationships_and_saved_poses_after_tool_removal() {
    let (source, mounted, joint, service_pose) = motion_project();
    let mut h = Harness::new(source.clone());
    h.click_label("Simulation");
    // The Joints tab also displays this occurrence name. Target the model
    // tree explicitly, independent of the order of accessibility nodes.
    h.frame(vec![]);
    let left = h.app.current().sketch.viewport_rect.unwrap().left();
    let output = h.render(vec![]);
    let row = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.pos.x < left && t.galley.text() == "Mounted mechanism" => {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("mounted mechanism in the model tree");
    output.drop_without_applying_deltas();
    h.click_at(row);
    assert_eq!(h.app.mode, Mode::Motion);
    assert!(
        h.app
            .current()
            .sketch
            .tree_selection_for_tests()
            .contains(&mounted)
    );
    let ribbon = h.texts();
    assert!(ribbon.iter().any(|label| label == "Relationship"));
    assert!(ribbon.iter().any(|label| label == "Named pose"));
    assert!(
        !ribbon
            .iter()
            .any(|label| label.to_lowercase().contains("exploded view"))
    );

    h.click_label("Find a tool…");
    h.frame(vec![egui::Event::Text("Exploded View".into())]);
    assert!(h.texts().iter().any(|label| label == "No matching tools"));
    h.key(egui::Key::Escape);

    let authored = [[40., 20., 25.], [50., 40., 55.]];
    let canonical = h.app.current().scene.visible().unwrap().clone();
    assert_eq!(canonical.native_instance_bounds(mounted), Some(authored));
    assert!(h.texts().iter().any(|label| label == "Z travel"));
    assert!(!h.texts().iter().any(|label| label == "Service position"));
    h.click_label("Studies");
    assert!(!h.texts().iter().any(|label| label == "Z travel"));
    h.click_label("Poses");
    h.click_label("Service position");
    h.until("the saved motion preview", |app| {
        let project = app.current();
        project
            .sketch
            .assembly_for_tests()
            .display_scene(&project.session, &project.resources)
            .is_some()
    });
    let project = h.app.current();
    let controller = project.sketch.assembly_for_tests();
    assert_eq!(controller.saved_view(), Some(service_pose));
    let scene = controller
        .display_scene(&project.session, &project.resources)
        .unwrap();
    assert_eq!(
        scene.native_instance_bounds(mounted),
        Some([[40., 20., 65.], [50., 40., 95.]])
    );
    assert_eq!(canonical.native_instance_bounds(mounted), Some(authored));
    assert_eq!(project.session.document(), &source);

    h.click_label("Cancel");
    let project = h.app.current();
    assert!(
        project
            .sketch
            .assembly_for_tests()
            .display_scene(&project.session, &project.resources)
            .is_none()
    );
    assert_eq!(
        project
            .scene
            .visible()
            .unwrap()
            .native_instance_bounds(mounted),
        Some(authored)
    );
    assert_eq!(
        joint_driver(project.session.document(), mounted).unwrap(),
        Some(joint)
    );
    h.click_label("Joints");
    h.click_label("Edit relationship");
    assert!(h.app.current().sketch.assembly_for_tests().active());
    assert!(h.texts().iter().any(|label| label == "Slider"));
    h.click_label("Cancel");
    assert_eq!(h.app.current().session.document(), &source);
}

fn open_stack_control(h: &mut Harness) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    for _ in 0..15 {
        let output = h.render(vec![]);
        let position = output.shapes.iter().find_map(|clipped| {
            let egui::Shape::Text(text) = &clipped.shape else {
                return None;
            };
            let center = text.visual_bounding_rect().center();
            (text.galley.text() == "Exploded stack" && clipped.clip_rect.contains(center))
                .then_some(center)
        });
        output.drop_without_applying_deltas();
        if let Some(position) = position {
            h.click_at(position);
            return;
        }
        h.frame(vec![
            egui::Event::PointerMoved(egui::pos2(viewport.max.x + 120., viewport.center().y)),
            egui::Event::MouseWheel {
                phase: egui::TouchPhase::Move,
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -100.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
    }
    panic!("the Model inspector has no Exploded stack control");
}

#[test]
fn model_still_opens_the_saved_screw_stack_inspector() {
    let (document, connection, _) = crate::modeling::native_fixture::screw_connection::fixture();
    let mut session = Session::new(document).unwrap();
    let prepared =
        prepare_screw_connection(&session, 0, Actor::local(Channel::Ui), &connection).unwrap();
    session.commit(prepared.prepared).unwrap();
    let source = reopened(session.document());
    let mut h = Harness::with_size(source.clone(), egui::vec2(1440., 1050.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Unrelated receiving stock");
    h.click_label("Edit screw connection");
    open_stack_control(&mut h);
    let project = h.app.current();
    assert_eq!(h.app.mode, Mode::Model);
    assert_eq!(
        project.sketch.model_for_tests().connection_view_options(),
        Some((false, true))
    );
    assert_eq!(project.session.document(), &source);
    assert_eq!(project.session.revision(), 0);
}

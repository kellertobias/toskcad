//! CAD-440: the Frame tool driven through the full application by real
//! input: typed segments with units and `=$width`, clicks on the drawing
//! plane, keys, joint badges and the joint editor. Waits are on readiness
//! (native preview ready, model current), never on frame counts.
use super::ui_harness::Harness;
use super::*;
use crate::{camera::Camera, modeling::ModelingTool};
use multicad_core::{
    constraint_sketch::Dimension,
    document::{Entity, EntityData, Mutation},
    materials::{LibraryDefinition, ProfileShape, Stock, StockKind, prepare_library},
    model::{self, ConnectionKind, NodePosition},
};
#[path = "weld_drawing_tests.rs"]
mod weld_drawing_tests;

const LENGTH: &str = "Segment length";
const TURN: &str = "Turn angle";

pub(super) fn document() -> Document {
    let mut session = Session::new(Document::new("Frame tool").unwrap()).unwrap();
    let steel = Entity::new(
        "S235 steel",
        EntityData::Material {
            density_kg_m3: Some(7850.),
            color_rgba: [120, 124, 130, 255],
            section_hatch: None,
        },
    );
    let shs = LibraryDefinition::Stock(Stock {
        material: steel.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "SHS 40×40×2".into(),
            length_mm: 6000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: Some(2.),
            shape: ProfileShape::Rectangular,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "SHS 40×40×2")
    .unwrap();
    let actor = Actor::local(Channel::Ui);
    session
        .commit(prepare_library(&session, 0, actor.clone(), &[steel, shs]).unwrap())
        .unwrap();
    let width = Entity::new(
        "width",
        EntityData::Parameter {
            expression: "1000".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    );
    let p = session
        .prepare(multicad_core::commands::Request {
            expected_revision: session.revision(),
            actor,
            label: "Add width".into(),
            edits: vec![Mutation::Insert(width)],
        })
        .unwrap();
    session.commit(p).unwrap();
    session.document().clone()
}
fn open_tool(h: &mut Harness) {
    h.app
        .invoke(Command::Modeling(ModelingTool::Frame), &[], Channel::Ui)
        .unwrap();
    h.until("the Frame form", |app| app.current().sketch.model_active());
    h.frame(vec![]);
}

fn open_frame_details(h: &mut Harness, name: &str) {
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label(name);
    h.frame(vec![]);
}

fn project_with_flat_stock() -> (Session, EntityId) {
    let mut source = Session::new(document()).unwrap();
    let material = source
        .document()
        .entities()
        .find(|entity| matches!(entity.data, EntityData::Material { .. }))
        .unwrap()
        .id;
    let specification = StockKind::Profile {
        designation: "30×50 mm flat bar".into(),
        length_mm: 3000.,
        width_mm: 30.,
        height_mm: 50.,
        wall_mm: None,
        shape: ProfileShape::Rectangular,
        section: None,
        corner_radius_mm: None,
        web_mm: None,
        standard_size: None,
        saw_kerf_mm: None,
    };
    let flat = LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification,
    })
    .entity(EntityId::new(), "Shared 30×50 stock")
    .unwrap();
    let flat_id = flat.id;
    let actor = Actor::local(Channel::Ui);
    let prepared = prepare_library(&source, source.revision(), actor, &[flat]).unwrap();
    source.commit(prepared).unwrap();
    (source, flat_id)
}

#[test]
fn wood_and_metal_members_share_direct_endpoint_and_rigid_placement() {
    use crate::{camera::Camera, wood_navigation::Preset};
    use multicad_core::sketch::dot;
    let add = |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|i| a[i] + b[i]);
    let sub = |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|i| a[i] - b[i]);
    let mul = |a: [f64; 3], b: f64| a.map(|v| v * b);
    let (source, flat_id) = project_with_flat_stock();

    for (command, metal_stock) in [
        (Command::WoodPreset(Preset::Batten), None),
        (
            Command::Modeling(ModelingTool::Frame),
            Some("Flat bar 30×50 mm"),
        ),
    ] {
        let mut h = Harness::new(source.document().clone());
        open_direct_member(&mut h, command, metal_stock);
        let camera = Camera {
            yaw: -0.6,
            pitch: 0.6,
            roll: 0.,
            target: [500., 0., 0.],
            scale: 0.3,
            perspective: false,
        };
        h.app.current_mut().sketch.camera = camera;
        h.frame(vec![]);
        assert!(h.texts().iter().any(|label| label == "Start"));
        assert!(h.texts().iter().any(|label| label == "End"));
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let pixel = |point: [f64; 3]| {
            let [x, y, _] = camera.project(point.map(|n| n as f32), rect);
            egui::pos2(x, y)
        };
        let [right, up, _] = camera.basis().map(|axis| axis.map(f64::from));
        let start = add(mul(right, 80.), mul(up, 40.));
        let end = add([1000., 0., 0.], add(mul(right, -120.), mul(up, 100.)));
        drag_member_handle(&mut h, pixel([0.; 3]), pixel(start));
        drag_member_handle(&mut h, pixel([1000., 0., 0.]), pixel(end));
        h.click_label("Start point, direction and length");
        assert!(h.texts().iter().any(|label| label == "Direction"));
        h.click_label("Point to point");
        assert!(h.texts().iter().any(|label| label == "End"));
        h.click_label("Start point, direction and length");
        let texts = h.texts();
        assert!(
            texts.iter().any(|label| label == "Length"),
            "{command:?} {texts:?}"
        );
        h.type_into_field_and_enter("Length", "650");

        let span = sub(end, start);
        let span = mul(span, 650. / dot(span, span).sqrt());
        let midpoint = add(start, mul(span, 0.5));
        select_whole_member_from_empty_viewport(&mut h);
        let camera = h.app.current().sketch.camera;
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let pixel = |point: [f64; 3]| {
            let [x, y, _] = camera.project(point.map(|n| n as f32), rect);
            egui::pos2(x, y)
        };
        let axis = 82. / f64::from(camera.scale);
        drag_member_handle(
            &mut h,
            pixel(add(midpoint, [axis * 0.9, 0., 0.])),
            pixel(add(midpoint, [axis * 0.9 + 100., 0., 0.])),
        );
        let midpoint = add(midpoint, [100., 0., 0.]);
        let ring = axis * 0.74 * std::f64::consts::FRAC_1_SQRT_2;
        drag_member_handle(
            &mut h,
            pixel(add(midpoint, [ring, ring, 0.])),
            pixel(add(midpoint, [-ring, ring, 0.])),
        );

        assert_eq!(h.app.current().session.document(), source.document());
        apply(&mut h);
        let document = h.app.current().session.document();
        let records = cut_list(document);
        let [record] = records.as_slice() else {
            panic!("one native member expected")
        };
        assert_eq!(record.stock, flat_id);
        assert_eq!(record.section_mm, [30., 50.]);
        assert!((record.length_mm - 650.).abs() < 1e-5);
        let [x, y, z] = span;
        let turned = [-y, x, z];
        let expected_start = sub(midpoint, mul(turned, 0.5));
        for (index, expected) in expected_start.into_iter().enumerate() {
            assert!(
                (record.path_start[index] - expected).abs() < 1e-3,
                "{record:?}"
            );
            assert!(
                (record.frame.axis[index] - turned[index] / 650.).abs() < 1e-6,
                "{record:?}"
            );
        }
        assert!((record.measured_section_mm[0] - 30.).abs() < 1e-6);
        assert!((record.measured_section_mm[1] - 50.).abs() < 1e-6);
        assert!((record.volume_mm3 - 30. * 50. * 650.).abs() < 1e-3);
    }
}

fn open_direct_member(h: &mut Harness, command: Command, metal_stock: Option<&str>) {
    let standalone_profile = command == Command::Modeling(ModelingTool::Member);
    if standalone_profile {
        h.click_label("Metal");
        h.click_label("Tube / profile");
    } else {
        h.app.invoke(command, &[], Channel::Ui).unwrap();
    }
    h.until("the member form", |app| app.current().sketch.model_active());
    if let Some(desired) = metal_stock {
        let texts = h.texts();
        if standalone_profile {
            let current = texts
                .iter()
                .find(|label| {
                    ["SHS 40×40×2", "Shared 30×50 stock", "Line 8 40×40"].contains(&label.as_str())
                })
                .expect("the selected profile stock");
            h.click_label(current);
            h.click_label(desired);
        } else if !texts.iter().any(|label| label == desired) {
            let current = texts
                .iter()
                .find(|label| {
                    ["Square tube", "Flat bar", "Aluminium slot profile"]
                        .iter()
                        .any(|family| label.starts_with(family))
                })
                .expect("the selected profile stock");
            h.click_label(current);
            h.click_label(desired);
        }
        if !standalone_profile {
            h.click_label("Place member in 3D");
        }
    }
}

/// Return whether the snap label was visible under the pointer before release.
fn drag_member_handle(h: &mut Harness, from: egui::Pos2, to: egui::Pos2) -> bool {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![egui::Event::PointerMoved(from)]);
    h.frame(vec![button(from, true)]);
    for step in 1..=5 {
        h.frame(vec![egui::Event::PointerMoved(
            from + (to - from) * (step as f32 / 5.),
        )]);
    }
    let snapped = h
        .texts()
        .iter()
        .any(|label| label.contains("Member endpoint"));
    h.frame(vec![button(to, false)]);
    snapped
}

fn select_whole_member_from_empty_viewport(h: &mut Harness) {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    h.click_at(egui::pos2(viewport.center().x, viewport.bottom() - 90.));
    let texts = h.texts();
    assert!(
        texts.iter().any(|label| label.starts_with("Drag an axis")),
        "empty viewport space should select the whole member: {texts:?}"
    );
}

const START_FIELDS: [&str; 3] = ["Start X", "Start Y", "Start Z"];
const END_FIELDS: [&str; 3] = ["End X", "End Y", "End Z"];

fn assert_member_endpoint_fields(h: &mut Harness, start: bool, expected: [f64; 3]) {
    let out = h.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let field_value = |caption: &str| {
        nodes
            .iter()
            .find(|(_, field)| {
                field.role() == egui::accesskit::Role::TextInput
                    && field.labelled_by().iter().any(|label_id| {
                        nodes.iter().any(|(id, node)| {
                            id == label_id && node.label().or(node.value()) == Some(caption)
                        })
                    })
            })
            .and_then(|(_, field)| field.value())
    };
    let (selected, other) = if start {
        (START_FIELDS, END_FIELDS)
    } else {
        (END_FIELDS, START_FIELDS)
    };
    for (caption, value) in selected.into_iter().zip(expected) {
        let shown = field_value(caption).unwrap_or_else(|| panic!("missing {caption}"));
        near(shown.parse().unwrap(), value);
    }
    for caption in other {
        assert!(field_value(caption).is_none(), "unexpected {caption}");
    }
    out.drop_without_applying_deltas();
}

#[test]
fn member_tip_snaps_to_another_path_in_plan_and_perspective_and_survives_reopen() {
    use crate::wood_navigation::Preset;
    let (mut reference, stock) = project_with_flat_stock();
    let target = [172.125, 92.5, 37.25];
    let [stationary] = joint_members(
        &mut reference,
        stock,
        [("Anchor", target, [172.125, 302.5, 37.25])],
    );
    for perspective in [false, true] {
        let mut h = Harness::new(reference.document().clone());
        settle_view(&mut h);
        if perspective {
            open_direct_member(
                &mut h,
                Command::Modeling(ModelingTool::Member),
                Some("Square tube 40×40×2 mm"),
            );
        } else {
            open_direct_member(&mut h, Command::WoodPreset(Preset::Batten), None);
        }
        h.app.current_mut().sketch.camera = Camera {
            yaw: if perspective { -0.5 } else { Camera::PLAN_YAW },
            pitch: if perspective {
                0.62
            } else {
                std::f32::consts::FRAC_PI_2
            },
            roll: 0.,
            target: [500., 0., 0.],
            scale: 0.55,
            perspective,
        };
        h.frame(vec![]);
        let from = screen_of(&h, [0.; 3]);
        let to = screen_of(&h, target) + egui::vec2(-3., 2.);
        assert!(drag_member_handle(&mut h, from, to));
        assert_member_endpoint_fields(&mut h, true, target);
        apply(&mut h);
        let reopened = reopen_joint_document(h.app.current().session.document());
        let records = cut_list(&reopened);
        let added = records.iter().find(|r| r.part != stationary).unwrap();
        for (axis, coordinate) in target.into_iter().enumerate() {
            near(added.path_start[axis], coordinate);
        }
    }
}

#[test]
fn member_tip_move_respects_toggle_misses_and_locked_axes() {
    for (enabled, raw, z, snaps) in [
        (true, 98., 0., true),
        (false, 98., 0., false),
        (true, 70., 0., false),
        (true, 98., 1., false),
    ] {
        let (mut reference, stock) = project_with_flat_stock();
        let target = [102.125, 0., z];
        let [moving, _] = joint_members(
            &mut reference,
            stock,
            [
                ("Moving rail", [0.; 3], [400., 0., 0.]),
                ("Anchor", target, [102.125, 232., z]),
            ],
        );
        let mut h = Harness::new(reference.document().clone());
        settle_view(&mut h);
        h.click_label("Moving rail");
        h.app
            .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
            .unwrap();
        h.app
            .current_mut()
            .sketch
            .set_geometry_snap_for_tests(enabled);
        h.app.current_mut().sketch.camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            roll: 0.,
            target: [250., 0., 0.],
            scale: 0.9,
            perspective: false,
        };
        h.frame(vec![]);
        let out = h.render(vec![]);
        let from = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == egui::Color32::from_rgb(194, 55, 61)
                        && points[0].distance(points[1]) > 25. =>
                {
                    Some(points[0].lerp(points[1], 0.9))
                }
                _ => None,
            })
            .expect("Move X arrow");
        out.drop_without_applying_deltas();
        let motion = screen_of(&h, [raw, 0., 0.]) - screen_of(&h, [0.; 3]);
        assert_eq!(drag_member_handle(&mut h, from, from + motion), snaps);
        apply(&mut h);
        let reopened = reopen_joint_document(h.app.current().session.document());
        let rail = cut_list(&reopened)
            .into_iter()
            .find(|r| r.part == moving)
            .unwrap();
        assert_eq!(
            (rail.path_start[0] - target[0]).abs() < 1e-7,
            snaps,
            "raw {raw}, enabled {enabled}, z {z}, start {:?}",
            rail.path_start
        );
        near(rail.path_start[2], 0.);
        near(rail.length_mm, 400.);
    }
}

#[test]
fn member_tip_edited_after_rotate_uses_displayed_handles_and_preserves_placement() {
    let (mut reference, stock) = project_with_flat_stock();
    let target = [230., 137.25, 16.];
    let [moving, _] = joint_members(
        &mut reference,
        stock,
        [
            ("Moving rail", [0.; 3], [400., 0., 0.]),
            ("Anchor", target, [540., 137.25, 16.]),
        ],
    );
    let feature = model::member_feature(reference.document(), moving).unwrap();
    let request = model::TransformRequest::new(
        model::BodyInput {
            body: moving,
            producer: feature,
        },
        model::NumericTransform {
            translation: [230., -100., 16.].map(model::length),
            angle: Dimension::Literal {
                value: 90.,
                unit: "deg".into(),
            },
            ..Default::default()
        },
    );
    let prepared = model::prepare_transform(
        &reference,
        reference.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap();
    reference.commit(prepared.prepared).unwrap();
    let mut h = Harness::new(reference.document().clone());
    settle_view(&mut h);
    let p = h.app.current_mut();
    p.sketch
        .begin_feature_edit(&p.session, &p.resources, &p.scene, feature, Channel::Ui)
        .unwrap();
    p.sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        roll: 0.,
        target: [300., 100., 0.],
        scale: 0.9,
        perspective: false,
    };
    h.frame(vec![]);
    let from = screen_of(&h, [230., -100., 16.]);
    let to = screen_of(&h, target) + egui::vec2(-2., 1.);
    assert!(drag_member_handle(&mut h, from, to));
    apply(&mut h);
    let reopened = reopen_joint_document(h.app.current().session.document());
    let rail = cut_list(&reopened)
        .into_iter()
        .find(|r| r.part == moving)
        .unwrap();
    for (a, b) in rail.path_start.into_iter().zip(target) {
        near(a, b)
    }
    near(rail.length_mm, 300. - target[1]);
    assert_eq!(model::panel_placements(&reopened, moving).len(), 1);
}

#[test]
fn wood_and_metal_members_snap_both_endpoints_and_edit_each_independently() {
    use crate::{camera::Camera, wood_navigation::Preset};

    let (mut reference, flat_stock) = project_with_flat_stock();
    let anchors = [[180.25, 145.5, 35.75], [830.75, -95.25, 70.5]];
    let block_size = [115., 105., 35.];
    for (name, origin) in [
        ("Start reference", [180.25, 145.5, 0.75]),
        ("End reference", [715.75, -200.25, 35.5]),
    ] {
        let block = model::PrimitiveRequest::new(
            name,
            model::PrimitiveParameters::Box {
                size: block_size.map(model::length),
                frame: model::PrimitiveFrame {
                    origin: origin.map(model::length),
                    ..Default::default()
                },
            },
        );
        let prepared = model::prepare_primitive(
            &reference,
            reference.revision(),
            Actor::local(Channel::Ui),
            &block,
        )
        .unwrap()
        .prepared;
        reference.commit(prepared).unwrap();
    }
    let tube_stock = reference
        .document()
        .entities()
        .find(|entity| entity.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let line8_stock = add_line8_stock(&mut reference);

    for (command, metal_stock, stock, section) in [
        (
            Command::WoodPreset(Preset::Batten),
            None,
            flat_stock,
            [30., 50.],
        ),
        (
            Command::Modeling(ModelingTool::Frame),
            Some("Square tube 40×40×2 mm"),
            tube_stock,
            [40., 40.],
        ),
        (
            Command::Modeling(ModelingTool::Member),
            Some("Square tube 40×40×2 mm"),
            tube_stock,
            [40., 40.],
        ),
        (
            Command::Modeling(ModelingTool::Member),
            Some("Aluminium slot profile 40×40, 8 mm slot (item Line 8 system)"),
            line8_stock,
            [40., 40.],
        ),
    ] {
        let mut h = Harness::new(reference.document().clone());
        settle_view(&mut h);
        open_direct_member(&mut h, command, metal_stock);
        h.app.current_mut().sketch.camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            roll: 0.,
            target: [500., 0., 0.],
            scale: 0.48,
            perspective: false,
        };
        h.frame(vec![]);
        let texts = h.texts();
        for former_switch in ["Adjust endpoints", "Move / rotate member"] {
            assert!(!texts.iter().any(|label| label == former_switch));
        }

        // Release outside each block and away from the precise screen point.
        // A free drag or face pick cannot land on the boxes' exact top Z.
        for (initial, anchor, offset) in [
            ([0.; 3], anchors[0], egui::vec2(-4., 3.)),
            ([1000., 0., 0.], anchors[1], egui::vec2(4., -3.)),
        ] {
            let from = screen_of(&h, initial);
            let to = screen_of(&h, anchor) + offset;
            drag_member_handle(&mut h, from, to);
        }
        h.click_at(screen_of(&h, anchors[0]));
        assert_member_endpoint_fields(&mut h, true, anchors[0]);
        let mut start = anchors[0];
        let camera_scale = h.app.current().sketch.camera.scale;
        let y_axis = screen_of(&h, start) + egui::vec2(0., -82. * 0.9);
        drag_member_handle(
            &mut h,
            y_axis,
            y_axis + egui::vec2(6., -100. * camera_scale),
        );
        start[1] += 100.;
        assert_member_endpoint_fields(&mut h, true, start);
        h.click_at(screen_of(&h, anchors[1]));
        assert_member_endpoint_fields(&mut h, false, anchors[1]);

        h.click_at(screen_of(&h, start));
        start[0] = 199.125;
        h.type_into_field("Start X", "199.125");
        assert_member_endpoint_fields(&mut h, true, start);

        h.click_at(screen_of(&h, anchors[1]));
        assert_member_endpoint_fields(&mut h, false, anchors[1]);
        let mut end = anchors[1];
        end[2] = 102.25;
        h.type_into_field("End Z", "102.25");
        assert_member_endpoint_fields(&mut h, false, end);
        h.click_at(screen_of(&h, start));
        assert_member_endpoint_fields(&mut h, true, start);

        select_whole_member_from_empty_viewport(&mut h);
        let texts = h.texts();
        assert!(
            START_FIELDS
                .into_iter()
                .chain(END_FIELDS)
                .all(|label| !texts.iter().any(|text| text == label)),
            "{texts:?}"
        );
        assert_eq!(h.app.current().session.document(), reference.document());
        let revision = h.revision();
        apply(&mut h);
        assert_eq!(h.revision(), revision + 1);
        let records = cut_list(h.app.current().session.document());
        let [record] = records.as_slice() else {
            panic!("one native member expected")
        };
        for (axis, (start, end)) in start.into_iter().zip(end).enumerate() {
            let actual_start = record.path_start[axis];
            let actual_end = actual_start + record.frame.axis[axis] * record.length_mm;
            near(actual_start, start);
            near(actual_end, end);
        }
        let length = end
            .into_iter()
            .zip(start)
            .map(|(b, a)| (b - a).powi(2))
            .sum::<f64>()
            .sqrt();
        assert_eq!(record.stock, stock);
        assert_eq!(record.section_mm, section);
        near(record.length_mm, length);
        if command == Command::Modeling(ModelingTool::Member) {
            let operation = crate::model_tree::feature_operation(
                h.app.current().session.document(),
                record.feature,
            );
            h.click_label(&record.name);
            h.click_label(&format!("Edit {operation}"));
            h.until("the existing profile inspector", |app| {
                app.current().sketch.model_active()
            });
            h.click_at(screen_of(&h, start));
            assert_member_endpoint_fields(&mut h, true, start);
            assert_eq!(h.revision(), revision + 1);
        }
    }
}

#[test]
fn move_presents_create_copy_first_and_keeps_the_batten_at_its_original_pose() {
    let (mut session, stock) = project_with_flat_stock();
    let request = model::MemberRequest::new(
        "Copy source batten",
        model::MemberDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            stock,
            path: model::MemberPath::Points {
                start: [0.; 3].map(model::length),
                end: [1000., 0., 0.].map(model::length),
            },
            anchor: [model::AxisAnchor::Center; 2],
            rotation: None,
            extend_start: None,
            extend_end: None,
        },
    );
    let prepared = model::prepare_members(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &[request],
        None,
    )
    .unwrap();
    let source = prepared.outputs[0].body;
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    h.frame(vec![]);
    let original_bounds = h
        .app
        .current()
        .scene
        .visible()
        .unwrap()
        .native_instance_bounds(source)
        .unwrap();

    h.click_label("Copy source batten");
    h.app
        .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
        .unwrap();
    h.until("the Move inspector", |app| {
        app.current().sketch.model_active()
    });
    assert_eq!(h.app.current().sketch.model_label(), "Move");
    let controls = h.texts();
    let copy = controls
        .iter()
        .position(|label| label == "Create copy")
        .unwrap();
    let points = controls
        .iter()
        .position(|label| label == "Point to point")
        .unwrap();
    assert!(copy < points);
    assert!(
        controls
            .iter()
            .any(|label| label == "Apply moves the selection")
    );
    h.click_label("Create copy");
    assert_eq!(h.app.current().sketch.model_label(), "Copy");
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Apply creates an independent copy")
    );

    h.type_into_field_and_enter("X", "250");
    if !h
        .app
        .current()
        .sketch
        .model_can_apply(&h.app.current().session, &h.app.current().resources)
    {
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    }
    h.until("the native copy preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert!(
        h.texts()
            .iter()
            .any(|label| label == "Copy preview · not applied")
    );
    assert_eq!(h.app.current().session.document(), &before);

    h.app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    h.until("the copied batten's native scene", |app| {
        let project = app.current();
        project
            .scene
            .is_current(project.session.document().id(), project.session.revision())
    });
    let project = h.app.current();
    let document = project.session.document();
    assert_eq!(document.get(source), before.get(source));
    let copies: Vec<_> = document
        .entities()
        .filter(|entity| {
            before.get(entity.id).is_none() && matches!(entity.data, EntityData::Part { .. })
        })
        .collect();
    let [copy] = copies.as_slice() else {
        panic!("expected one new independently editable batten Part")
    };
    let scene = project.scene.visible().unwrap();
    assert_eq!(
        scene.native_instance_bounds(source).unwrap(),
        original_bounds
    );
    let copied_bounds = scene.native_instance_bounds(copy.id).unwrap();
    assert_eq!(
        copied_bounds,
        original_bounds.map(|[x, y, z]| [x + 250., y, z])
    );
}

#[test]
fn wood_joint_keeps_both_parts_named_for_valid_and_invalid_mixed_pairs() {
    let (mut session, batten_stock) = project_with_flat_stock();
    let actor = || Actor::local(Channel::Ui);
    let material = model::read_profile_stock(session.document(), batten_stock)
        .unwrap()
        .material;
    let panel_stock = LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification: StockKind::Panel {
            thickness_mm: 30.,
            length_mm: 1000.,
            width_mm: 1000.,
            grain: multicad_core::materials::Grain::None,
        },
    })
    .entity(EntityId::new(), "Panel stock 30 mm")
    .unwrap();
    let stock = panel_stock.id;
    let prepared = prepare_library(&session, session.revision(), actor(), &[panel_stock]).unwrap();
    session.commit(prepared).unwrap();
    let panel = model::PanelRequest::new(
        "Bottom panel",
        model::PanelDefinition {
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            source: model::PanelSource::Rectangle {
                stock,
                plane: model::PanelPlane::Xy,
                origin: [model::length(0.), model::length(0.), model::length(0.)],
                length: model::length(300.),
                width: model::length(200.),
            },
            grain: model::GrainAxis::U,
            edges: model::PanelEdges::default(),
            oversize: None,
        },
    );
    let prepared = model::prepare_panel(&session, session.revision(), actor(), &panel).unwrap();
    session.commit(prepared.prepared).unwrap();
    let requests = [
        ("Flush upright", [15., 100., 0.], [15., 100., 120.]),
        ("Parallel batten", [15., 100., 60.], [135., 100., 60.]),
    ]
    .map(|(name, start, end)| {
        model::MemberRequest::new(
            name,
            model::MemberDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                stock: batten_stock,
                path: model::MemberPath::Points {
                    start: start.map(model::length),
                    end: end.map(model::length),
                },
                anchor: [model::AxisAnchor::Center; 2],
                rotation: None,
                extend_start: None,
                extend_end: None,
            },
        )
    });
    let prepared =
        model::prepare_members(&session, session.revision(), actor(), &requests, None).unwrap();
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    h.click_label("Wood");
    for (request, allowed) in [(&requests[1], false), (&requests[0], true)] {
        let selection = [panel.body, request.body].into();
        h.app
            .current_mut()
            .sketch
            .set_tree_selection_for_tests(selection);
        h.click_label("Joint");
        assert_eq!(
            h.app.current().sketch.model_label(),
            "Panel and batten joint"
        );
        let texts = h.texts();
        for label in ["Bottom panel", request.name.as_str(), "Miter"] {
            assert!(texts.iter().any(|text| text == label), "missing {label}");
        }
        assert!(!texts.iter().any(|text| text == "Fingers"));
        if allowed {
            h.until("a mixed miter preview", |app| {
                let project = app.current();
                project
                    .sketch
                    .model_can_apply(&project.session, &project.resources)
            });
        } else {
            assert!(
                texts
                    .iter()
                    .any(|text| text.contains("must meet the panel edge end-on at a right angle"))
            );
            assert!(h.app.invoke(Command::Preview, &[], Channel::Ui).is_err());
            h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        assert_eq!(h.app.current().session.document(), &before);
    }

    h.click_label("Apply");
    h.until(
        "the applied panel and batten joint in the native scene",
        |app| {
            let project = app.current();
            !project.sketch.model_active()
                && project
                    .scene
                    .is_current(project.session.document().id(), project.session.revision())
        },
    );
    let doc = h.app.current().session.document();
    let cuts: Vec<_> = model::panel_joint_cuts(doc)
        .map(|entity| {
            (
                entity.id,
                model::read_panel_joint_cut(doc, entity.id).unwrap(),
            )
        })
        .collect();
    assert_eq!(cuts.len(), 2);
    assert_eq!(cuts[0].1.joint, cuts[1].1.joint);
    assert!(cuts.iter().any(|(_, cut)| cut.output.body == panel.body));
    assert!(
        cuts.iter()
            .any(|(_, cut)| cut.output.body == requests[0].body)
    );
    for (feature, _) in cuts {
        let project = h.app.current_mut();
        project
            .sketch
            .begin_feature_edit(
                &project.session,
                &project.resources,
                &project.scene,
                feature,
                Channel::Ui,
            )
            .unwrap();
        h.frame(vec![]);
        let texts = h.texts();
        for label in ["Bottom panel", "Flush upright", "Miter", "Close"] {
            assert!(texts.iter().any(|text| text == label), "missing {label}");
        }
        h.click_label("Close");
        assert!(!h.app.current().sketch.model_active());
    }
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &before);
}

pub(super) fn wood_joint_panels<const N: usize>(
    thickness: f64,
    panels: [(&str, model::PanelPlane, [f64; 3], f64, f64); N],
) -> (Session, [EntityId; N]) {
    let actor = || Actor::local(Channel::Ui);
    let mut source = Session::new(Document::new("Illustrated wood joints").unwrap()).unwrap();
    let birch = Entity::new(
        "Birch",
        EntityData::Material {
            density_kg_m3: None,
            color_rgba: [210, 180, 140, 255],
            section_hatch: None,
        },
    );
    let ply = LibraryDefinition::Stock(Stock {
        material: birch.id,
        paneling: None,
        specification: StockKind::Panel {
            thickness_mm: thickness,
            length_mm: 2500.,
            width_mm: 1250.,
            grain: multicad_core::materials::Grain::None,
        },
    })
    .entity(EntityId::new(), "Birch plywood")
    .unwrap();
    let stock = ply.id;
    let prepared = prepare_library(&source, source.revision(), actor(), &[birch, ply]).unwrap();
    source.commit(prepared).unwrap();

    let panels = panels.map(|(name, plane, origin, length, width)| {
        let request = model::PanelRequest::new(
            name,
            model::PanelDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                source: model::PanelSource::Rectangle {
                    stock,
                    plane,
                    origin: origin.map(model::length),
                    length: model::length(length),
                    width: model::length(width),
                },
                grain: model::GrainAxis::U,
                edges: model::PanelEdges::default(),
                oversize: None,
            },
        );
        let prepared = model::prepare_panel(&source, source.revision(), actor(), &request).unwrap();
        source.commit(prepared.prepared).unwrap();
        request.body
    });

    (source, panels)
}

fn reopen_joint_document(document: &Document) -> Document {
    use multicad_core::project_file::{self, ProjectFile};
    let file = ProjectFile::new(document.clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document
}

fn wood_joint_preview(h: &mut Harness) -> std::sync::Arc<crate::viewport::Scene> {
    h.until("the native Wood Joint preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    p.sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .unwrap()
}

#[test]
fn wood_joint_applies_both_finger_pairs_on_one_bottom_in_one_revision() {
    use model::{PanelJointKind, PanelJointPair, PanelPlane};
    let (source, [bottom, left, right]) = wood_joint_panels(
        6.,
        [
            ("Bottom", PanelPlane::Xy, [2.; 3], 341., 231.),
            ("Left", PanelPlane::Yz, [2.; 3], 231., 300.),
            ("Right", PanelPlane::Yz, [337., 2., 2.], 231., 300.),
        ],
    );
    let before = source.document();
    let mut h = Harness::with_size(before.clone(), egui::vec2(1440., 1300.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Wood");
    h.click_label("Joint");
    h.click_label("Fingers");
    h.type_into_field("Fingers", "9");

    // Look straight down to pick the middle of Bottom and each side's top edge.
    h.app.current_mut().sketch.camera = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        scale: 1.5,
        target: [172., 117., 0.],
        ..Camera::default()
    };
    settle_view(&mut h);
    let pick = |h: &mut Harness, x, z| {
        let sketch = &h.app.current().sketch;
        let [x, y, _] = sketch
            .camera
            .project([x, 117., z], sketch.viewport_rect.unwrap());
        h.click_at(egui::pos2(x, y));
    };
    pick(&mut h, 172., 8.);
    pick(&mut h, 5., 302.);
    h.click_label("Add pair");
    pick(&mut h, 172., 8.);
    pick(&mut h, 340., 302.);
    let targets = vec![bottom, left, bottom, right];
    assert_eq!(
        h.app.current().sketch.model_for_tests().form_targets(),
        Some(targets.clone())
    );

    let preview = wood_joint_preview(&mut h);
    h.app
        .current()
        .sketch
        .model_for_tests()
        .assert_chained_preview_for_tests(bottom);
    assert_eq!(h.app.current().session.document(), before);
    let revision = h.revision();
    h.click_label("Apply");
    settle_view(&mut h);
    assert_eq!(h.revision(), revision + 1);
    let saved = h.app.current().session.document().clone();
    assert_eq!(model::panel_joints(&saved).count(), 1);
    let joint = model::panel_joints(&saved).next().unwrap();
    let definition = model::read_panel_joint(&saved, joint.id).unwrap();
    assert_eq!(
        definition.kind,
        PanelJointKind::Finger {
            count: 9,
            fit: model::length(0.2)
        }
    );
    assert_eq!(
        definition.pairs,
        [
            PanelJointPair { a: bottom, b: left },
            PanelJointPair {
                a: bottom,
                b: right
            }
        ]
    );
    assert_eq!(model::panel_joint_cuts(&saved).count(), 4);
    let EntityData::Part { features, .. } = &saved.get(bottom).unwrap().data else {
        unreachable!()
    };
    let [panel, first, last] = features.as_slice() else {
        panic!("expected panel and both cuts")
    };
    for (feature, input, pair) in [(*first, *panel, 0), (*last, *first, 1)] {
        let cut = model::read_panel_joint_cut(&saved, feature).unwrap();
        assert_eq!(
            (cut.joint, cut.pair, cut.input.producer),
            (joint.id, pair, input)
        );
    }
    let displayed = |scene: &crate::viewport::Scene| {
        assert!(
            scene
                .reference_instances()
                .iter()
                .any(|i| i.id == bottom && i.geometry == *last)
        );
    };
    displayed(&preview);
    displayed(h.app.current().scene.visible().unwrap());
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), before);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    settle_view(&mut h);
    assert_eq!(h.app.current().session.document(), &saved);
    displayed(h.app.current().scene.visible().unwrap());
    let mut reopened = Harness::new(reopen_joint_document(h.app.current().session.document()));
    assert_eq!(reopened.app.current().session.document(), &saved);
    displayed(reopened.app.current().scene.visible().unwrap());
    reopened.click_label("Wood");
    reopened.right_click_label(&joint.name);
    reopened.click_label("Edit Joint");
    assert_eq!(
        reopened
            .app
            .current()
            .sketch
            .model_for_tests()
            .form_targets(),
        Some(targets)
    );
}

#[test]
fn wood_joint_schematics_select_preview_and_reopen_a_saved_finger_joint() {
    use egui::accesskit::{Action, Role, Toggled};
    use multicad_core::model::PanelJointKind;

    let actor = || Actor::local(Channel::Ui);
    let (source, panels) = wood_joint_panels(
        18.,
        [
            ("Side", model::PanelPlane::Yz, [0.; 3], 400., 300.),
            ("Bottom", model::PanelPlane::Xy, [0.; 3], 600., 400.),
        ],
    );
    let size = egui::vec2(1360., 860.);
    let inspector_width = 250.;
    let open = |document| {
        let mut h = Harness::with_size(document, size);
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.ctx.data_mut(|data| {
            data.insert_persisted(
                egui::Id::new("source-inspector"),
                egui::PanelState {
                    outer_rect: egui::Rect::from_min_max(
                        egui::pos2(size.x - inspector_width, 0.),
                        size.to_pos2(),
                    ),
                },
            );
        });
        h.click_label("Wood");
        h
    };
    let labels = [
        "Butt (A runs through)",
        "Butt (B runs through)",
        "Mitre",
        "Fingers",
        "Loose tenon (Domino)",
        "Paired dowels",
    ];
    let inspect = |h: &mut Harness, selected: usize, reopened: bool| {
        h.frame(vec![]);
        let out = h.render(vec![]);
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let tiles = labels.map(|label| {
            let (id, node) = nodes
                .iter()
                .find(|(_, node)| {
                    matches!(node.role(), Role::Button | Role::RadioButton)
                        && node.label() == Some(label)
                })
                .unwrap_or_else(|| panic!("missing illustrated choice {label}"));
            let disabled = reopened && label == "Loose tenon (Domino)";
            assert_eq!(node.is_disabled(), disabled, "{label}");
            if !disabled {
                assert!(node.supports_action(Action::Click), "{label}");
                assert!(node.supports_action(Action::Focus), "{label}");
            }
            let expected = if label == labels[selected] {
                Toggled::True
            } else {
                Toggled::False
            };
            assert_eq!(node.toggled(), Some(expected), "{label}");

            let bounds = node.bounds().unwrap();
            let tile = egui::Rect::from_min_max(
                egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
            );
            assert!(
                tile.is_positive()
                    && tile.left() >= size.x - inspector_width - 1.
                    && tile.right() <= size.x,
                "{label} at {tile:?} overflows the normal Inspector"
            );
            for text in [label, "A", "B"] {
                assert!(
                    out.shapes.iter().any(|entry| matches!(
                        &entry.shape,
                        egui::Shape::Text(painted) if painted.galley.text() == text
                            && tile.contains_rect(painted.visual_bounding_rect())
                            && entry.clip_rect.contains_rect(painted.visual_bounding_rect())
                    )),
                    "{text} is missing or clipped on {label} at {tile:?}"
                );
            }
            (tile, *id)
        });
        out.drop_without_applying_deltas();
        for (index, (tile, _)) in tiles.iter().enumerate() {
            assert!(
                tiles[..index]
                    .iter()
                    .all(|(other, _)| !tile.intersects(*other))
            );
        }
        tiles
    };
    let before = source.document().clone();
    let mut h = open(before.clone());
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(panels.into());
    h.click_label("Joint");
    let tiles = inspect(&mut h, 0, false);
    assert!(!h.texts().iter().any(|text| text == "Fit"));
    h.click_at(tiles[2].0.center());
    let tiles = inspect(&mut h, 2, false);
    let mitre_preview = wood_joint_preview(&mut h);

    let focus_choice = |h: &mut Harness, target_node| {
        h.frame(vec![egui::Event::AccessKitActionRequest(
            egui::accesskit::ActionRequest {
                action: Action::Focus,
                target_node,
                target_tree: egui::accesskit::TreeId::ROOT,
                data: None,
            },
        )]);
    };
    focus_choice(&mut h, tiles[2].1);
    h.key(egui::Key::ArrowRight);
    inspect(&mut h, 3, false);
    assert!(h.texts().iter().any(|text| text == "Fit"));
    // The fingerprinted native preview follows the changed intent.
    let finger_preview = wood_joint_preview(&mut h);
    assert!(!std::sync::Arc::ptr_eq(&mitre_preview, &finger_preview));
    assert_eq!(h.app.current().session.document(), &before);
    h.click_label("Apply");
    h.until("the applied finger joint", |app| {
        !app.current().sketch.model_active()
    });

    let saved = h.app.current().session.document();
    let joint = model::panel_joints(saved).next().unwrap();
    let definition = model::read_panel_joint(saved, joint.id).unwrap();
    assert!(matches!(
        definition.kind,
        PanelJointKind::Finger { count: 5, .. }
    ));
    let joint_id = joint.id;
    let joint_name = joint.name.clone();
    let cuts = |document: &Document| {
        model::panel_joint_cuts(document)
            .map(|entity| {
                (
                    entity.id,
                    model::read_panel_joint_cut(document, entity.id).unwrap(),
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    let original_cuts = cuts(saved);
    let mut moved = Session::new(saved.clone()).unwrap();
    let operations = panels.map(|part| {
        let (&producer, _) = original_cuts
            .iter()
            .find(|(_, cut)| cut.output.body == part)
            .unwrap();
        model::TransformRequest::new(
            model::BodyInput {
                body: part,
                producer,
            },
            model::NumericTransform {
                axis: [0., 0., 1.],
                angle: model::angle(90.),
                ..Default::default()
            },
        )
    });
    let moves = model::prepare_transforms(&moved, moved.revision(), actor(), &operations).unwrap();
    moved.commit(moves.prepared).unwrap();
    let reopened_document = reopen_joint_document(moved.document());
    let mut reopened = open(reopened_document.clone());
    reopened.right_click_label(&joint_name);
    reopened.click_label("Edit Joint");
    let tiles = inspect(&mut reopened, 3, true);
    let expected_pair = definition
        .pairs
        .iter()
        .flat_map(|pair| [pair.a, pair.b])
        .collect::<Vec<_>>();
    assert_eq!(
        reopened
            .app
            .current()
            .sketch
            .model_for_tests()
            .form_targets(),
        Some(expected_pair)
    );
    assert!(reopened.texts().iter().any(|text| text == "Fit"));
    focus_choice(&mut reopened, tiles[3].1);
    reopened.key(egui::Key::ArrowRight);
    inspect(&mut reopened, 5, true);
    reopened.click_label("Cancel");
    assert_eq!(reopened.revision(), 0);
    assert_eq!(
        reopened.app.current().session.document(),
        &reopened_document
    );

    reopened.click_label(&joint_name);
    reopened.click_label("Edit Joint");
    let tiles = inspect(&mut reopened, 3, true);
    reopened.click_at(tiles[2].0.center());
    let preview = wood_joint_preview(&mut reopened);
    reopened.click_label("Apply");
    reopened.until("the tree edit and its dependent native model", |app| {
        let p = app.current();
        !p.sketch.model_active()
            && p.scene
                .is_current(p.session.document().id(), p.session.revision())
    });
    let p = reopened.app.current();
    let edited = model::read_panel_joint(p.session.document(), joint_id).unwrap();
    assert_eq!(edited.pairs, definition.pairs);
    assert_eq!(edited.kind, PanelJointKind::Miter);
    assert_eq!(model::panel_joints(p.session.document()).count(), 1);
    assert_eq!(cuts(p.session.document()), original_cuts);
    assert_eq!(p.session.revision(), 1);
    for part in panels {
        assert_eq!(
            p.scene
                .visible()
                .unwrap()
                .native_instance_bounds(part)
                .unwrap(),
            preview.native_instance_bounds(part).unwrap()
        );
    }
}

#[test]
fn wood_joint_previews_matching_batten_mitres_and_preserves_a_larger_selection() {
    let (mut session, stock) = project_with_flat_stock();
    let corner = [500., 0., 0.];
    let requests = [
        ("East batten", [0.; 3], corner),
        ("North batten", corner, [500., 500., 0.]),
        ("South batten", corner, [500., -500., 0.]),
    ]
    .map(|(name, start, end)| {
        model::MemberRequest::new(
            name,
            model::MemberDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                stock,
                path: model::MemberPath::Points {
                    start: start.map(model::length),
                    end: end.map(model::length),
                },
                anchor: [model::AxisAnchor::Center; 2],
                rotation: None,
                extend_start: None,
                extend_end: None,
            },
        )
    });
    let prepared = model::prepare_members(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &requests,
        None,
    )
    .unwrap();
    let [east, north, south] = prepared.outputs.as_slice() else {
        panic!("expected three batten Parts");
    };
    let [east, north, south] = [east.body, north.body, south.body];
    session.commit(prepared.prepared).unwrap();
    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    h.click_label("Wood");
    let all: std::collections::BTreeSet<_> = [east, north, south].into();
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(all.clone());
    h.click_label("Joint");
    assert_eq!(h.app.current().sketch.tree_selection_for_tests(), &all);
    assert_eq!(h.app.current().sketch.model_label(), "Batten joint");
    let texts = h.texts();
    assert!(texts.iter().any(|label| {
        label.starts_with("Selected battens")
            && ["East batten", "North batten", "South batten"]
                .iter()
                .all(|name| label.contains(name))
    }));
    assert!(
        texts
            .iter()
            .any(|label| label.starts_with("Choose two of the selected battens"))
    );
    assert!(h.app.invoke(Command::Preview, &[], Channel::Ui).is_err());
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();

    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([east, north].into());
    h.click_label("Joint");
    h.click_label("Butt");
    h.click_label("Mitre");
    h.until("the checked batten mitre preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert_eq!(h.app.current().session.document(), &before);
    assert!(h.texts().iter().any(|label| {
        label.starts_with("Mitre joint preview")
            && label.contains("East batten")
            && label.contains("North batten")
    }));
    h.click_label("Apply");
    h.until("the applied batten joint", |app| {
        !app.current().sketch.model_active()
    });

    let doc = h.app.current().session.document();
    let list = cut_list(doc);
    for (part, end, partner) in [(east, 1, north), (north, 0, east)] {
        let member = list.iter().find(|member| member.part == part).unwrap();
        assert_eq!(member.measured_section_mm, [30., 50.]);
        let end = &member.ends[end];
        assert_eq!(end.kind, Some(ConnectionKind::Miter));
        assert_eq!(end.partner, Some(partner));
        assert!((end.angle_deg - 45.).abs() < 1e-6);
    }
    let third = list.iter().find(|member| member.part == south).unwrap();
    assert!(third.ends.iter().all(|end| end.kind.is_none()));
}

#[test]
fn joint_applies_two_native_interfaces_to_three_independent_wood_or_metal_members() {
    fn choose(h: &mut Harness, name: &str) {
        h.click_label("Choose a member");
        let out = h.render(vec![]);
        let pos = out
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) if text.galley.text() == name => {
                    let position = text.pos + text.galley.size() * 0.5;
                    clipped.clip_rect.contains(position).then_some(position)
                }
                _ => None,
            })
            .max_by(|a, b| a.x.total_cmp(&b.x));
        out.drop_without_applying_deltas();
        h.click_at(pos.unwrap_or_else(|| panic!("missing member choice {name}")));
    }

    for wood in [true, false] {
        let (mut source, flat) = project_with_flat_stock();
        let stock = if wood {
            flat
        } else {
            source
                .document()
                .entities()
                .find(|entity| entity.name == "SHS 40×40×2")
                .unwrap()
                .id
        };
        let members = [
            ("First rail", [0., 0., 0.], [500., 0., 0.]),
            ("Middle rail", [500., 0., 0.], [500., 400., 0.]),
            ("Last rail", [500., 400., 0.], [1000., 400., 0.]),
        ]
        .map(|(name, start, end)| {
            model::MemberRequest::new(
                name,
                model::MemberDefinition {
                    output: model::BodyOutput {
                        body: EntityId::new(),
                    },
                    stock,
                    path: model::MemberPath::Points {
                        start: start.map(model::length),
                        end: end.map(model::length),
                    },
                    anchor: Default::default(),
                    rotation: None,
                    extend_start: (!wood && name == "Middle rail").then(|| model::length(25.)),
                    extend_end: (!wood && name == "First rail").then(|| model::length(25.)),
                },
            )
        });
        let prepared = model::prepare_members(
            &source,
            source.revision(),
            Actor::local(Channel::Ui),
            &members,
            None,
        )
        .unwrap();
        source.commit(prepared.prepared).unwrap();
        let before = source.document().clone();
        let parts = members.each_ref().map(|member| member.body);
        let mut h = Harness::new(before.clone());
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.click_label(if wood { "Wood" } else { "Metal" });
        if !wood {
            assert!(!h.texts().iter().any(|label| label == "Frame"));
        }
        h.app
            .current_mut()
            .sketch
            .set_tree_selection_for_tests(parts.into());
        h.click_label("Joint");
        assert_eq!(
            h.app.current().sketch.model_label(),
            if wood { "Batten joint" } else { "Member joint" }
        );
        choose(&mut h, "First rail");
        choose(&mut h, "Middle rail");
        h.click_label("Add joint");
        choose(&mut h, "Last rail");
        choose(&mut h, "Middle rail");
        h.click_label("Butt");
        h.until("both checked member interfaces", |app| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
        });
        let captions = h.texts();
        assert!(
            captions
                .iter()
                .any(|label| label == "1 · Mitre · First rail (End) · Middle rail (Start)"),
            "{captions:?}"
        );
        assert!(
            captions
                .iter()
                .any(|label| label == "2 · Butt · Last rail (Start) · Middle rail (End)"),
            "{captions:?}"
        );
        assert_eq!(h.app.current().session.document(), &before);
        let revision = h.revision();
        h.click_label("Apply");
        h.until("one applied member joint group", |app| {
            app.current().session.revision() == revision + 1 && !app.current().sketch.model_active()
        });
        let saved = h.app.current().session.document().clone();
        assert_eq!(model::connections(&saved).count(), 2);
        let assert_ends = |doc: &Document| {
            let list = cut_list(doc);
            assert_eq!(list.len(), 3);
            let [a, b, c] =
                parts.map(|part| list.iter().find(|member| member.part == part).unwrap());
            assert_eq!(a.ends[1].kind, Some(ConnectionKind::Miter));
            assert_eq!(b.ends[0].kind, Some(ConnectionKind::Miter));
            assert_eq!(b.ends[1].kind, Some(ConnectionKind::Butt));
            assert_eq!(c.ends[0].kind, Some(ConnectionKind::Butt));
            assert_eq!(a.ends[1].partner, Some(b.part));
            assert_eq!(c.ends[0].partner, Some(b.part));
        };
        assert_ends(&saved);
        h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
        assert_eq!(h.app.current().session.document(), &before);
        h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
        assert_eq!(h.app.current().session.document(), &saved);

        let mut revised = Session::new(saved).unwrap();
        let feature = members[2].feature;
        let mut member = model::read_member(revised.document(), feature).unwrap();
        let model::MemberPath::Points { end, .. } = &mut member.path else {
            unreachable!()
        };
        end[0] = model::length(1200.);
        let prepared = model::prepare_member_edit(
            &revised,
            revised.revision(),
            Actor::local(Channel::Ui),
            feature,
            &member,
        )
        .unwrap();
        revised.commit(prepared.prepared).unwrap();
        assert_ends(revised.document());
    }
}

#[test]
fn wood_drill_cuts_the_picked_batten_face_and_undo_redo_rebuild_the_hole() {
    use multicad_core::references::AnalyticGeometry;

    let (source, stock) = project_with_flat_stock();
    let mut h = Harness::new(source.document().clone());
    h.click_label("Wood");
    h.click_label("Batten");
    apply(&mut h);
    let placed = h.app.current().session.document().clone();
    let feature = model::members(&placed).next().unwrap().id;
    let member = model::read_member(&placed, feature).unwrap();
    let part = member.output.body;
    assert_eq!(member.stock, stock);
    let name = &placed.get(part).unwrap().name;
    let translate = |h: &mut Harness| {
        h.click_label(name);
        h.app
            .invoke(Command::Modeling(ModelingTool::Move), &[], Channel::Ui)
            .unwrap();
        h.type_into_field_and_enter("X", "100");
        apply(h);
    };
    translate(&mut h);
    let before = h.app.current().session.document().clone();
    h.click_label("Wood");
    h.click_label(name);
    h.click_label("Drill");
    assert_eq!(
        h.app.current().sketch.model_for_tests().form_targets(),
        Some(vec![part])
    );
    h.type_into_field_and_enter("Diameter", "8");
    h.click_label("Through");

    let camera = crate::camera::Camera {
        yaw: crate::camera::Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [600., 0., 0.],
        scale: 0.6,
        ..Default::default()
    };
    h.app.current_mut().sketch.camera = camera;
    h.frame(vec![]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    let [x, y, _] = camera.project([375., 0., 25.], rect);
    h.click_at(egui::pos2(x, y));
    h.until("the checked through-hole preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert_eq!(h.app.current().session.document(), &before);

    let physical_rims = |scene: &crate::viewport::Scene| {
        let topology = scene.topology_snapshot(part).unwrap();
        let mut rims: Vec<_> = topology
            .elements
            .into_iter()
            .filter_map(|element| match element.geometry {
                Some(AnalyticGeometry::CircularArc {
                    frame, radius_mm, ..
                }) if (radius_mm - 4.).abs() < 1e-6 => Some(frame.origin_mm),
                _ => None,
            })
            .collect();
        rims.sort_by(|a, b| a[2].total_cmp(&b[2]));
        rims.dedup_by(|a, b| a.iter().zip(b).all(|(a, b)| (a - *b).abs() < 1e-6));
        rims
    };
    let project = h.app.current();
    let preview = project
        .sketch
        .model_for_tests()
        .display_scene(&project.session, &project.resources)
        .unwrap();
    let preview_rims = physical_rims(&preview);

    h.click_label("Apply");
    let scene_current = |app: &Application| {
        let project = app.current();
        project
            .scene
            .is_current(project.session.document().id(), project.session.revision())
    };
    h.until("the drilled batten's native scene", scene_current);
    let drilled = h.app.current().session.document().clone();
    assert!(model::machining_capabilities(&drilled).contains(model::BATTEN_DRILL_CAPABILITY));
    let evaluated = multicad_model::Compiler::default()
        .compile(&drilled, 0)
        .unwrap();
    let records = evaluated.machining(&drilled).unwrap();
    let [record] = records.as_slice() else {
        panic!("expected one drilling operation")
    };
    let [hole] = record.holes.as_slice() else {
        panic!("expected one actual hole")
    };
    assert_eq!(record.part, part);
    assert_eq!(record.stock, stock);
    assert_eq!(hole.at, [275., 15.]);
    assert_eq!(hole.center, [375., 0., 25.]);
    assert_eq!(hole.diameter_mm, 8.);
    assert_eq!(hole.depth_mm, 50.);
    assert!(hole.through);
    assert!((record.removed_mm3 - std::f64::consts::PI * 16. * 50.).abs() < 1e-4);

    let visible_rims = |h: &Harness| physical_rims(h.app.current().scene.visible().unwrap());
    let rims = visible_rims(&h);
    assert_eq!(rims, preview_rims);
    assert_eq!(rims.len(), 2);
    for (actual, expected) in rims.iter().zip([[375., 0., -25.], [375., 0., 25.]]) {
        assert!(
            actual
                .iter()
                .zip(expected)
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
    }
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    h.until("the restored undrilled batten", scene_current);
    assert_eq!(h.app.current().session.document(), &before);
    assert!(visible_rims(&h).is_empty());
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    h.until("the restored drilled batten", scene_current);
    assert_eq!(h.app.current().session.document(), &drilled);
    assert_eq!(visible_rims(&h), rims);

    translate(&mut h);
    h.until("the moved drilled batten", scene_current);
    assert_eq!(
        visible_rims(&h),
        rims.iter()
            .map(|[x, y, z]| [x + 100., *y, *z])
            .collect::<Vec<_>>()
    );
}

fn apply(h: &mut Harness) {
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the native frame preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    h.app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    h.until("the applied model", |app| {
        !app.current().sketch.model_active()
    });
}
fn the_frame(document: &Document) -> EntityId {
    model::frames(document).next().expect("an applied frame").id
}
fn cut_list(document: &Document) -> Vec<multicad_model::MemberRecord> {
    multicad_model::Compiler::default()
        .compile(document, 0)
        .unwrap()
        .member_cut_list(document)
        .unwrap()
}
/// Draw the closed 1000 × 600 rectangle by typed segments.
fn typed_rectangle(h: &mut Harness) {
    open_tool(h);
    h.type_into_field_and_enter(LENGTH, "=$width");
    h.type_into_field_and_enter(TURN, "90");
    h.type_into_field_and_enter(LENGTH, "60 cm");
    h.type_into_field_and_enter(LENGTH, "1 m");
    h.click_label("Close loop");
}

#[test]
fn frame_start_coordinates_stay_visible_and_aligned_in_the_drawing_inspector() {
    for (size, width) in [
        (egui::vec2(1100., 700.), 180.),
        (egui::vec2(1360., 860.), 250.),
    ] {
        let mut h = Harness::with_size(document(), size);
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
        open_tool(&mut h);
        let default = h.texts();
        for label in [
            "Profile stock",
            "Drawing plane",
            "Draw in viewport",
            "Frame settings",
        ] {
            assert!(
                default.iter().any(|text| text == label),
                "{label}: {default:?}"
            );
        }
        for label in ["Frame name", "Start u", "Start v"] {
            assert!(
                !default.iter().any(|text| text == label),
                "{label}: {default:?}"
            );
        }
        h.click_label("Draw in viewport");
        assert!(h.texts().iter().any(|label| label == "Finish drawing"));
        open_frame_details(&mut h, "Start coordinates");
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let output = h.render(vec![]);
        let texts = output.shapes.iter().filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.pos.x >= viewport.right() => Some((
                text.galley.text(),
                text.visual_bounding_rect(),
                shape.clip_rect,
            )),
            _ => None,
        });
        let headings: Vec<_> = texts
            .clone()
            .filter(|(label, bounds, clip)| {
                ["Frame", "Inspector"].contains(label) && clip.intersects(*bounds)
            })
            .map(|(label, _, _)| label)
            .collect();
        assert_eq!(headings, ["Frame"], "the Inspector has one tool heading");
        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        let [u, v] = ["Start u", "Start v"].map(|label| {
            let (_, caption, clip) = texts.clone().find(|(text, ..)| *text == label).unwrap();
            assert!(
                clip.contains_rect(caption),
                "{label} is clipped at {size:?}"
            );
            let field = nodes
                .iter()
                .filter(|(_, field)| field.role() == egui::accesskit::Role::TextInput)
                .find_map(|(_, field)| {
                    field
                        .labelled_by()
                        .iter()
                        .any(|label_id| {
                            nodes.iter().any(|(id, node)| {
                                id == label_id && node.label().or(node.value()) == Some(label)
                            })
                        })
                        .then(|| field.bounds())
                        .flatten()
                })
                .unwrap_or_else(|| panic!("missing numeric input for {label}"));
            let field = egui::Rect::from_min_max(
                egui::pos2(field.x0 as f32, field.y0 as f32),
                egui::pos2(field.x1 as f32, field.y1 as f32),
            );
            assert!(
                clip.contains_rect(field),
                "{label} input {field:?} is clipped by {clip:?} at {size:?}"
            );
            field
        });
        assert!(u.max.y < v.min.y, "start fields should stack vertically");
        assert!((u.min.x - v.min.x).abs() <= 1. && (u.max.x - v.max.x).abs() <= 1.);
        output.drop_without_applying_deltas();
    }
}

#[test]
fn first_frame_draws_a_live_planar_chain_before_applying_and_reopens_from_a_part() {
    let before = document();
    let mut h = Harness::new(before.clone());
    let revision = h.revision();
    open_tool(&mut h);
    h.until("the Frame inspector", |app| {
        app.current().sketch.model_active()
    });
    h.click_label("Square tube 40×40×2 mm");
    h.click_label("SHS 40×40×2");
    h.click_label("Top (XY)");
    h.click_label("Front (XZ)");
    h.click_label("View from −Y");
    assert_eq!(h.app.current().sketch.camera.basis()[2], [0., -1., 0.]);
    h.click_label("Draw in viewport");
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "Finish drawing"),
        "{labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|label| label == "Click the first point, or type X;Y."),
        "{labels:?}"
    );

    h.click_at(screen_of(&h, [-180., 0., 0.]));
    let labels = h.texts();
    assert!(
        labels.iter().any(|label| label == "0 members · 1 nodes"),
        "{labels:?}"
    );
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Click the next point.")),
        "{labels:?}"
    );
    for (i, point) in [[0., 0., 0.], [0., 0., 105.]].into_iter().enumerate() {
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        if !viewport.shrink(110.).contains(screen_of(&h, point)) {
            h.frame(vec![
                egui::Event::PointerMoved(viewport.center()),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: egui::vec2(0., -3.),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                },
            ]);
        }
        let at = screen_of(&h, point);
        assert!(
            viewport.shrink(95.).contains(at),
            "{point:?} projected at {at:?} near the edge of {viewport:?}"
        );
        let camera = h.app.current().sketch.camera;
        h.click_at(at);
        let members = i + 1;
        let staged = format!("{members} members · {} nodes", members + 1);
        let labels = h.texts();
        assert!(
            labels.contains(&staged),
            "{point:?} clicked at {at:?} in {viewport:?}: {labels:?}"
        );
        let ready = |app: &Application| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
                && project
                    .sketch
                    .model_for_tests()
                    .display_scene(&project.session, &project.resources)
                    .is_some_and(|scene| scene.instances().len() == members)
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while !ready(&h.app) {
            assert!(
                std::time::Instant::now() < deadline,
                "the native preview for {staged} did not settle: {:?}",
                h.texts()
            );
            h.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(
            h.app.current().sketch.camera,
            camera,
            "the live Frame preview keeps the chosen view"
        );
        assert_eq!(h.revision(), revision);
        assert_eq!(h.app.current().session.document(), &before);
    }
    h.click_label("Finish drawing");
    assert!(h.texts().iter().any(|label| label == "Draw in viewport"));
    assert_eq!(h.revision(), revision);
    let ids = |scene: &crate::viewport::Scene| {
        scene
            .instances()
            .iter()
            .map(|instance| instance.id)
            .collect::<std::collections::BTreeSet<_>>()
    };
    let preview = {
        let project = h.app.current();
        let scene = project
            .sketch
            .model_for_tests()
            .display_scene(&project.session, &project.resources)
            .unwrap();
        ids(&scene)
    };
    h.click_label("Apply");
    h.until("the applied frame and its model", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && !project.sketch.model_active()
            && project
                .scene
                .is_current(project.session.document().id(), revision + 1)
    });
    let (part, midpoint) = {
        let project = h.app.current();
        let document = project.session.document();
        let frame = model::read_frame(document, the_frame(document)).unwrap();
        assert_eq!(frame.members.len(), 2);
        assert_eq!(frame.plane.normal, [0., -1., 0.]);
        let scene = project.scene.visible().unwrap();
        assert_eq!(ids(scene), preview);
        let part = *preview.first().unwrap();
        let [low, high] = scene.native_instance_bounds(part).unwrap();
        let midpoint = std::array::from_fn(|i| low[i].midpoint(high[i]));
        (part, midpoint)
    };
    let document = h.app.current().session.document().clone();
    let project = multicad_core::project_file::ProjectFile::new(document.clone()).unwrap();
    let mut bytes = vec![];
    multicad_core::project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = multicad_core::project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    assert_eq!(reopened.document, document);
    let mut reopened = Harness::new(reopened.document);
    let saved_revision = reopened.revision();
    settle_view(&mut reopened);
    reopened.click_at(screen_of(&reopened, midpoint));
    assert_eq!(reopened.app.current().sketch.selected_solid(), Some(part));
    reopened.click_label("Edit frame");
    reopened.until("the reopened Frame inspector", |app| {
        app.current().sketch.model_active()
    });
    let texts = reopened.texts();
    assert!(texts.iter().any(|label| label == "Edit frame"));
    assert!(texts.iter().any(|label| label == "2 members · 3 nodes"));
    assert_eq!(
        reopened.revision(),
        saved_revision,
        "reopen makes no new edit"
    );
}

#[test]
fn a_typed_rectangle_applies_one_transaction_with_exact_mitred_members() {
    let mut h = Harness::new(document());
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    typed_rectangle(&mut h);
    // Inner placement is the default; the badges show four mitres.
    let texts = h.texts();
    assert_eq!(texts.iter().filter(|t| *t == "M").count(), 4, "{texts:?}");
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1, "one transaction");
    let document = h.app.current().session.document().clone();
    let frame = model::read_frame(&document, the_frame(&document)).unwrap();
    assert_eq!(frame.members.len(), 4);
    // The typed =$width is kept as an expression.
    let first = frame
        .nodes
        .iter()
        .find_map(|n| match &n.position {
            NodePosition::Polar { length, .. } => Some(length.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        matches!(&first, Dimension::Expression { expression } if expression.text == "=$width"),
        "{first:?}"
    );
    let list = cut_list(&document);
    let mut lengths: Vec<f64> = list.iter().map(|r| r.length_mm.round()).collect();
    lengths.sort_by(f64::total_cmp);
    assert_eq!(lengths, [600., 600., 1000., 1000.]);
    for r in &list {
        assert!(r.issues.is_empty(), "{:?}", r.issues);
        for end in &r.ends {
            assert_eq!(end.kind, Some(ConnectionKind::Miter));
            assert!((end.angle_deg - 45.).abs() < 1e-6);
        }
    }
    // Undo and Redo restore exactly.
    let after = document;
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &before);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &after);
}

#[test]
fn a_coordinate_pair_starts_a_frame_chain_on_its_drawing_plane() {
    let mut h = Harness::new(document());
    let revision = h.revision();
    open_tool(&mut h);
    h.click_label("Draw in viewport");
    h.frame(vec![egui::Event::Text("100;200".into())]);
    h.key(egui::Key::Enter);
    assert!(h.texts().iter().any(|text| text == "0 members · 1 nodes"));

    let viewport = h.app.current().sketch.viewport_rect.expect("viewport");
    h.click_at(viewport.center() + egui::vec2(120., 60.));
    assert!(h.texts().iter().any(|text| text == "1 members · 2 nodes"));
    assert_eq!(h.revision(), revision);
}

#[test]
fn clicks_draw_and_close_a_chain_backspace_and_esc_edit_it_and_discard_keeps_the_source() {
    let mut h = Harness::new(document());
    let source = h.app.current().session.document().clone();
    open_tool(&mut h);
    h.click_label("Draw in viewport");
    let viewport = h.app.current().sketch.viewport_rect.expect("viewport");
    let at = [
        viewport.center() + egui::vec2(-120., 60.),
        viewport.center() + egui::vec2(120., 60.),
        viewport.center() + egui::vec2(0., -90.),
        viewport.center() + egui::vec2(-170., -40.),
    ];
    for p in &at {
        h.click_at(*p);
    }
    let members = |h: &mut Harness| {
        h.texts()
            .into_iter()
            .find(|t| t.ends_with(" nodes"))
            .unwrap_or_default()
    };
    assert!(
        members(&mut h).starts_with("3 members"),
        "{}",
        members(&mut h)
    );
    // Backspace removes the last node and the member that reached it.
    h.key(egui::Key::Backspace);
    assert!(
        members(&mut h).starts_with("2 members"),
        "{}",
        members(&mut h)
    );
    // Clicking the first node closes the loop.
    h.click_at(at[0]);
    assert!(
        members(&mut h).starts_with("3 members"),
        "{}",
        members(&mut h)
    );
    assert!(
        h.texts().iter().any(|t| t == "Draw in viewport"),
        "closing ends the chain"
    );
    // Esc while drawing cancels the pending segment, keeping the form.
    h.click_label("Draw in viewport");
    h.key(egui::Key::Escape);
    assert!(h.modeling(), "Esc cancels the segment, not the form");
    assert!(h.texts().iter().any(|t| t == "Draw in viewport"));
    // Discard restores the source.
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    h.until("the discarded form", |app| {
        !app.current().sketch.model_active()
    });
    assert_eq!(h.app.current().session.document(), &source);
}

#[test]
fn a_reopened_frame_shows_joint_badges_and_the_joint_editor_overrides_a_corner() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame_id = the_frame(&document);
    let ids = model::frame_member_features(&document, frame_id);
    // Reopen through one of its member features.
    {
        let p = h.app.current_mut();
        p.sketch
            .begin_feature_edit(&p.session, &p.resources, &p.scene, ids[0].1, Channel::Ui)
            .unwrap();
    }
    h.until("the reopened frame", |app| {
        app.current().sketch.model_active()
    });
    settle_view(&mut h);
    assert_eq!(h.texts().iter().filter(|t| *t == "M").count(), 4);
    // Click the first corner on the plane: its joint editor opens.
    let frame = model::read_frame(&document, frame_id).unwrap();
    let corner = frame.members[0].start;
    let world = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&corner];
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(world.map(|v| v as f32), viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    assert!(h.texts().iter().any(|t| t == "Joint"), "joint editor opens");
    h.click_label("Butt");
    assert!(h.texts().iter().any(|t| t == "B→*"), "{:?}", h.texts());
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    assert_eq!(
        model::frame_member_features(&after, frame_id),
        ids,
        "member feature ids are kept"
    );
    let stored = model::read_frame(&after, frame_id).unwrap();
    assert_eq!(
        stored.joint(corner).and_then(|j| j.kind),
        Some(ConnectionKind::Butt)
    );
    let butts = cut_list(&after)
        .iter()
        .flat_map(|r| r.ends.clone())
        .filter(|e| e.kind == Some(ConnectionKind::Butt))
        .count();
    assert_eq!(butts, 2, "both ends at the corner are butted");
}

/// CAD-444: the joint editor offers overlap and notch; a kind the corner's
/// sections cannot take shows the red badge and the reason, and the stored
/// override survives Apply only when it builds.
#[test]
fn the_joint_editor_offers_overlap_and_notch_and_names_why_tubes_refuse_them() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    let corner = [0., 0., 0.];
    h.app.current_mut().sketch.camera.target = corner;
    h.frame(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h.app.current().sketch.camera.project(corner, viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    assert!(h.texts().iter().any(|t| t == "Joint"), "joint editor opens");
    h.click_label("Notch");
    assert!(h.texts().iter().any(|t| t == "!"), "{:?}", h.texts());
    assert!(
        h.texts()
            .iter()
            .any(|t| t.contains("Notches are cut into angle and channel members")),
        "{:?}",
        h.texts()
    );
    // Two centred tubes overlapping at the corner would intersect.
    h.click_label("Overlap");
    assert!(
        h.texts().iter().any(|t| t.contains("side by side")),
        "{:?}",
        h.texts()
    );
    h.click_label("Automatic");
    assert_eq!(h.texts().iter().filter(|t| *t == "M").count(), 4);
}

/// CAD-444: the joint editor sets a V preparation and a weld record at a
/// mitre corner; Apply stores both, bevels both ends and creates the weld.
#[test]
fn the_joint_editor_prepares_a_mitre_for_a_v_groove_and_creates_its_weld() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    let corner = [0., 0., 0.];
    h.app.current_mut().sketch.camera.target = corner;
    h.frame(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h.app.current().sketch.camera.project(corner, viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    open_frame_details(&mut h, "Joint settings");
    h.click_label("V groove");
    h.click_label("Create weld record");
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame = model::read_frame(&document, the_frame(&document)).unwrap();
    let joint = frame.joints.iter().find(|j| j.prep.is_some()).unwrap();
    assert_eq!(joint.prep.as_ref().unwrap().groove, model::Groove::V);
    assert!(joint.weld);
    let prepared = cut_list(&document)
        .iter()
        .flat_map(|r| r.ends.clone())
        .filter(|e| e.prep.is_some_and(|p| p.groove == model::Groove::V))
        .count();
    assert_eq!(prepared, 2, "both mitre ends at the corner are bevelled");
    let welds: Vec<_> = model::welds(&document).collect();
    assert_eq!(welds.len(), 1);
    let weld = model::read_weld(&document, welds[0].id).unwrap();
    assert_eq!(weld.symbol, multicad_core::drawings::WeldSymbol::VGroove);
    assert_eq!(weld.connection, the_frame(&document));
}

/// CAD-444: the joint editor adds a gusset of Project sheet stock at a
/// corner; Apply creates its own Part.
#[test]
fn the_joint_editor_adds_a_gusset_part_of_sheet_stock() {
    let mut session = Session::new(document()).unwrap();
    let steel = session
        .document()
        .entities()
        .find(|e| matches!(e.data, EntityData::Material { .. }))
        .unwrap()
        .id;
    let sheet = LibraryDefinition::Stock(Stock {
        material: steel,
        paneling: None,
        specification: StockKind::Sheet {
            thickness_mm: 5.,
            length_mm: 2000.,
            width_mm: 1000.,
            inside_bend_radius_mm: 5.,
            k_factor: 0.44,
        },
    })
    .entity(EntityId::new(), "Plate 5 mm")
    .unwrap();
    let sheet_id = sheet.id;
    session
        .commit(
            prepare_library(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                &[sheet],
            )
            .unwrap(),
        )
        .unwrap();
    let mut h = Harness::new(session.document().clone());
    typed_rectangle(&mut h);
    let corner = [0., 0., 0.];
    h.app.current_mut().sketch.camera.target = corner;
    h.frame(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h.app.current().sketch.camera.project(corner, viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    open_frame_details(&mut h, "Reinforcement");
    h.click_label("Gusset");
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let plates = model::frame_plates(&document, the_frame(&document));
    assert_eq!(plates.len(), 1);
    let feature = *plates.values().next().unwrap();
    let plate = model::read_plate(&document, feature).unwrap();
    assert_eq!(plate.stock, sheet_id);
    assert_eq!(plate.kind, model::PlateKind::Gusset);
    assert_eq!(document.get(plate.output.body).unwrap().name, "Gusset 1");
}

fn outside(document: &Document) -> ([f64; 2], [f64; 2]) {
    let model = multicad_model::Compiler::default()
        .compile(document, 0)
        .unwrap();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for r in model.member_cut_list(document).unwrap() {
        let b = model
            .solid(model.snapshot().bodies[&r.part])
            .unwrap()
            .bounds()
            .unwrap();
        for k in 0..2 {
            lo[k] = lo[k].min(b.min[k]);
            hi[k] = hi[k].max(b.max[k]);
        }
    }
    (lo, hi)
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6, "{a} != {b}");
}
fn reopen(h: &mut Harness) {
    let document = h.app.current().session.document().clone();
    let frame = the_frame(&document);
    let feature = model::frame_member_features(&document, frame)[0].1;
    let p = h.app.current_mut();
    p.sketch
        .begin_feature_edit(&p.session, &p.resources, &p.scene, feature, Channel::Ui)
        .unwrap();
    h.until("the reopened frame", |app| {
        app.current().sketch.model_active()
    });
    settle_view(h);
}
/// Run frames until the camera and viewport stop changing (reopening may
/// fit the view), so clicks land where the test projects them.
fn settle_view(h: &mut Harness) {
    // The first evaluated bounds of a document frame the view once (CAD-175);
    // wait for the scene of the current revision so that fit has happened.
    h.until("the evaluated model of the current revision", |app| {
        let p = app.current();
        p.scene
            .is_current(p.session.document().id(), p.session.revision())
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut previous = None;
    let mut still = 0;
    while still < 3 {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for the view to settle"
        );
        h.frame(vec![]);
        let sketch = &h.app.current().sketch;
        let now = (sketch.camera, sketch.viewport_rect);
        if previous == Some(now) {
            still += 1;
        } else {
            still = 0;
        }
        previous = Some(now);
    }
}

#[test]
fn inner_and_outer_put_the_sections_inside_or_outside_the_drawn_loop() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    apply(&mut h);
    let (lo, hi) = outside(h.app.current().session.document());
    near(lo[0], 0.);
    near(hi[0], 1000.);
    near(hi[1], 600.);
    reopen(&mut h);
    open_frame_details(&mut h, "Frame settings");
    h.click_label("Inner edge on the line");
    h.click_label("Outer edge on the line");
    apply(&mut h);
    let (lo, hi) = outside(h.app.current().session.document());
    near(lo[0], -40.);
    near(lo[1], -40.);
    near(hi[0], 1040.);
    near(hi[1], 640.);
}

#[test]
fn joints_a_section_cannot_take_and_clicks_off_the_plane_are_refused_with_the_reason() {
    let mut h = Harness::new(document());
    open_tool(&mut h);
    h.type_into_field_and_enter(LENGTH, "500");
    h.type_into_field_and_enter(TURN, "170");
    h.type_into_field_and_enter(LENGTH, "500");
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "!"), "a red badge: {texts:?}");
    // The joint editor at that node (500, 0) names the reason.
    h.app.current_mut().sketch.camera.target = [500., 0., 0.];
    h.frame(vec![]);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project([500., 0., 0.], viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    assert!(
        h.texts().iter().any(|t| t.contains("at least 15°")),
        "{:?}",
        h.texts()
    );
    h.app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    h.until("the discarded form", |app| {
        !app.current().sketch.model_active()
    });

    // A straight top view looks along the Front (XZ) plane: clicks cannot
    // hit it and are refused with the reason.
    open_tool(&mut h);
    h.click_label("Top (XY)");
    h.click_label("Front (XZ)");
    {
        let camera = &mut h.app.current_mut().sketch.camera;
        camera.yaw = crate::camera::Camera::PLAN_YAW;
        camera.pitch = std::f32::consts::FRAC_PI_2;
    }
    h.click_label("Draw in viewport");
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    h.click_at(viewport.center());
    assert!(
        h.texts()
            .iter()
            .any(|t| t.starts_with("That click does not hit the drawing plane")),
        "{:?}",
        h.texts()
    );
}

#[test]
fn new_profile_stock_is_created_in_the_project_without_leaving_the_tool() {
    let mut h = Harness::new(document());
    open_tool(&mut h);
    let stocks = |h: &Harness| {
        h.app
            .current()
            .session
            .document()
            .entities()
            .filter(|e| {
                matches!(
                    multicad_core::materials::read(e).ok().flatten(),
                    Some(LibraryDefinition::Stock(_))
                )
            })
            .count()
    };
    assert_eq!(stocks(&h), 1);
    // The picker lists the Project stock with its plain name.
    h.click_label("Square tube 40×40×2 mm");
    assert!(
        h.texts().iter().any(|t| t == "SHS 40×40×2"),
        "the catalogue name stays"
    );
    h.click_label("New profile stock…");
    h.click_label("Apply");
    h.until("the new stock", |app| {
        app.current()
            .session
            .document()
            .entities()
            .filter(|e| {
                matches!(
                    multicad_core::materials::read(e).ok().flatten(),
                    Some(LibraryDefinition::Stock(_))
                )
            })
            .count()
            == 2
    });
    assert!(h.modeling(), "the Frame tool stays open");
    assert!(h.texts().iter().any(|t| t == "Draw in viewport"));
}

#[test]
fn moving_a_node_of_an_applied_frame_keeps_member_and_part_ids() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame_id = the_frame(&document);
    let ids = model::frame_member_features(&document, frame_id);
    let parts: Vec<EntityId> = ids
        .iter()
        .map(|(_, f)| model::read_member(&document, *f).unwrap().output.body)
        .collect();
    reopen(&mut h);
    let frame = model::read_frame(&document, frame_id).unwrap();
    let corner = frame.members[0].start;
    let project = |h: &Harness, p: [f64; 3]| {
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let s = h
            .app
            .current()
            .sketch
            .camera
            .project(p.map(|v| v as f32), viewport);
        egui::pos2(s[0], s[1])
    };
    let world = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&corner];
    h.click_at(project(&h, world));
    h.click_label("Move node");
    // The new place: 100 mm along −u, −v, snapped to whole millimetres.
    h.click_at(project(&h, [-100., -100., 0.]));
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    assert_eq!(model::frame_member_features(&after, frame_id), ids);
    let parts_after: Vec<EntityId> = ids
        .iter()
        .map(|(_, f)| model::read_member(&after, *f).unwrap().output.body)
        .collect();
    assert_eq!(parts_after, parts);
    let moved = model::read_frame(&after, frame_id).unwrap();
    let p = moved
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&corner];
    assert!(p[0] < -50. && p[1] < -50., "{p:?}");
}

#[test]
fn inches_a_gap_set_in_the_joint_editor_and_reversing_a_member_apply_as_typed() {
    // An open chain typed in inches.
    let mut h = Harness::new(document());
    open_tool(&mut h);
    h.type_into_field_and_enter(LENGTH, "10 in");
    apply(&mut h);
    let list = cut_list(h.app.current().session.document());
    assert_eq!(list.len(), 1);
    near(list[0].length_mm, 254.);

    // A rectangle with a 2 mm gap typed at one corner.
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    apply(&mut h);
    reopen(&mut h);
    let document = h.app.current().session.document().clone();
    let frame_id = the_frame(&document);
    let frame = model::read_frame(&document, frame_id).unwrap();
    // The corner at the origin, in view.
    let corner = frame.members[0].start;
    let world = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&corner];
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(world.map(|v| v as f32), viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    open_frame_details(&mut h, "Joint settings");
    h.type_into_field_and_enter("Weld gap", "2");
    assert!(
        h.texts().iter().any(|t| t == "M*"),
        "the badge shows the override"
    );
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    let gapped: Vec<f64> = cut_list(&after)
        .iter()
        .map(|r| r.length_mm)
        .filter(|l| (l.round() - l).abs() > 1e-3)
        .collect();
    assert_eq!(gapped.len(), 2, "both members at the corner are shortened");
    for l in gapped {
        near(l.fract(), (1000f64 - std::f64::consts::SQRT_2).fract());
    }

    // Reversing a member keeps its section on the same side.
    reopen(&mut h);
    let front = model::read_frame(&after, frame_id).unwrap().members[0].clone();
    let nodes = model::read_frame(&after, frame_id)
        .unwrap()
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes;
    // A point on the front rail, 150 mm along and in view, selects it.
    let (a, b) = (nodes[&front.start], nodes[&front.end]);
    let mid: [f64; 3] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * 0.15);
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(mid.map(|v| v as f32), viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    h.click_label("Reverse");
    apply(&mut h);
    let reversed = h.app.current().session.document().clone();
    let stored = model::read_frame(&reversed, frame_id).unwrap();
    assert_eq!(
        stored.members[0].start, front.end,
        "the member was reversed"
    );
    let (lo, hi) = outside(&reversed);
    near(lo[0], 0.);
    near(lo[1], 0.);
    near(hi[0], 1000.);
    near(hi[1], 600.);
}

#[test]
fn dragging_a_node_updates_members_live_and_apply_keeps_member_ids() {
    let mut h = Harness::new(document());
    open_tool(&mut h);
    h.type_into_field_and_enter(LENGTH, "200");
    h.type_into_field_and_enter(TURN, "90");
    h.type_into_field_and_enter(LENGTH, "100");
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame_id = the_frame(&document);
    let ids = model::frame_member_features(&document, frame_id);
    reopen(&mut h);
    let frame = model::read_frame(&document, frame_id).unwrap();
    let tip = frame.members[1].end;
    let screen = |h: &Harness, p: [f64; 3]| {
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let s = h
            .app
            .current()
            .sketch
            .camera
            .project(p.map(|v| v as f32), viewport);
        egui::pos2(s[0], s[1])
    };
    let from = screen(&h, [200., 100., 0.]);
    let to = screen(&h, [250., 220., 0.]);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.frame(vec![egui::Event::PointerMoved(from)]);
    h.frame(vec![button(from, true)]);
    for k in 1..=10 {
        let p = from + (to - from) * (k as f32 / 10.);
        h.frame(vec![egui::Event::PointerMoved(p)]);
    }
    // While dragging, the second member's live length follows the node:
    // from (200, 0) to (250, 220).
    assert!(h.texts().iter().any(|t| t == "226 mm"), "{:?}", h.texts());
    h.frame(vec![button(to, false)]);
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    assert_eq!(
        model::frame_member_features(&after, frame_id),
        ids,
        "ids kept"
    );
    let p = model::read_frame(&after, frame_id)
        .unwrap()
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&tip];
    near(p[0], 250.);
    near(p[1], 220.);
    assert!(
        cut_list(&after).iter().all(|r| r.issues.is_empty()),
        "both members rebuild with their new joint"
    );
}

#[test]
fn a_frame_drawn_on_a_level_sits_at_its_elevation() {
    let mut session = Session::new(document()).unwrap();
    let (_, prepared) = model::prepare_level(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        "First floor",
        &model::LevelDefinition {
            elevation: model::length(3000.),
            height: model::length(2800.),
            slab_thickness: model::length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let choices = crate::modeling::frame_plane_choices(session.document());
    assert!(
        choices
            .iter()
            .any(|(label, plane)| label == "Level First floor"
                && plane.origin[2] == model::length(3000.))
    );
    let mut h = Harness::new(session.document().clone());
    open_tool(&mut h);
    h.click_label("Top (XY)");
    h.click_label("Level First floor");
    h.type_into_field_and_enter(LENGTH, "500");
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let model = multicad_model::Compiler::default()
        .compile(&document, 0)
        .unwrap();
    let r = &model.member_cut_list(&document).unwrap()[0];
    let b = model
        .solid(model.snapshot().bodies[&r.part])
        .unwrap()
        .bounds()
        .unwrap();
    near((b.min[2] + b.max[2]) / 2., 3000.);
}

#[test]
fn a_picked_planar_face_becomes_the_drawing_plane() {
    let mut session = Session::new(document()).unwrap();
    let request = model::PrimitiveRequest::new(
        "Block",
        model::PrimitiveParameters::Box {
            size: [model::length(30.), model::length(20.), model::length(10.)],
            frame: Default::default(),
        },
    );
    let prepared = model::prepare_primitive(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap()
    .prepared;
    session.commit(prepared).unwrap();
    let mut h = Harness::new(session.document().clone());
    // Where the box's top face is, from its own solid.
    let top = {
        let document = h.app.current().session.document().clone();
        let model = multicad_model::Compiler::default()
            .compile(&document, 0)
            .unwrap();
        let b = model
            .solid(model.snapshot().bodies[&request.body])
            .unwrap()
            .bounds()
            .unwrap();
        [
            (b.min[0] + b.max[0]) / 2.,
            (b.min[1] + b.max[1]) / 2.,
            b.max[2],
        ]
    };
    open_tool(&mut h);
    h.click_label("Pick a planar face");
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(top.map(|v| v as f32), viewport);
    h.click_at(egui::pos2(s[0], s[1]));
    assert!(
        h.texts().iter().any(|t| t == "Face of Block"),
        "{:?}",
        h.texts()
    );
    h.type_into_field_and_enter(LENGTH, "20");
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame = model::read_frame(&document, the_frame(&document)).unwrap();
    // The plane lies in the top face: its normal is ±Z at the top height.
    assert!(
        (frame.plane.normal[2].abs() - 1.).abs() < 1e-9,
        "{:?}",
        frame.plane
    );
    let model = multicad_model::Compiler::default()
        .compile(&document, 0)
        .unwrap();
    let r = model
        .member_cut_list(&document)
        .unwrap()
        .into_iter()
        .find(|r| matches!(r.path, model::MemberPath::FrameMember { .. }))
        .unwrap();
    let b = model
        .solid(model.snapshot().bodies[&r.part])
        .unwrap()
        .bounds()
        .unwrap();
    near((b.min[2] + b.max[2]) / 2., top[2]);
}

/// The frame tool document with a table frame: the inner 1000 × 600
/// rectangle of SHS 40×40×2 and four 700 mm legs down from its corners,
/// built through the same typed transaction the tool commits (drawing legs
/// in 3D is CAD-441). Returns the document and the rectangle's corners.
fn table_document() -> (Document, Vec<EntityId>) {
    use model::{ChainSegment, FrameDefinition, FrameMemberRequest, FramePlane, FrameRequest};
    let mut session = Session::new(document()).unwrap();
    let stock = session
        .document()
        .entities()
        .find(|e| e.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let mut frame = FrameDefinition::new(FramePlane::xy());
    frame.side = model::FrameSide::Inner;
    let start = frame.add_node(NodePosition::Absolute {
        u: model::length(0.),
        v: model::length(0.),
        w: None,
    });
    let seg = |l: f64, a: f64, rise: Option<f64>| ChainSegment {
        length: model::length(l),
        angle: model::angle(a),
        rise: rise.map(model::length),
    };
    let parameters = session.parameters().clone();
    let rails = frame
        .add_chain(
            &parameters,
            start,
            &[
                seg(1000., 0., None),
                seg(600., 90., None),
                seg(1000., 180., None),
            ],
            true,
        )
        .unwrap();
    let corners: Vec<EntityId> = rails
        .iter()
        .map(|m| frame.member(*m).unwrap().start)
        .collect();
    let mut members: Vec<FrameMemberRequest> = rails
        .iter()
        .zip(["Front", "Right", "Back", "Left"])
        .map(|(m, n)| FrameMemberRequest::new(*m, n, stock))
        .collect();
    for (i, corner) in corners.iter().enumerate() {
        let leg = frame
            .add_chain(&parameters, *corner, &[seg(0., 0., Some(-700.))], false)
            .unwrap()[0];
        members.push(FrameMemberRequest::new(
            leg,
            format!("Leg {}", i + 1),
            stock,
        ));
    }
    let prepared = model::prepare_frame(
        &session,
        session.revision(),
        Actor::local(Channel::Ui),
        &FrameRequest {
            frame: EntityId::new(),
            name: "Table".into(),
            definition: frame,
            members,
        },
    )
    .unwrap()
    .prepared;
    session.commit(prepared).unwrap();
    (session.document().clone(), corners)
}
/// The Part of the leg standing on `corner`.
fn leg_part(document: &Document, corner: EntityId) -> EntityId {
    let frame = the_frame(document);
    let definition = model::read_frame(document, frame).unwrap();
    let leg = definition
        .members
        .iter()
        .filter(|m| m.start == corner)
        .find(|m| {
            definition
                .node(m.end)
                .is_some_and(|n| matches!(n.position, NodePosition::Polar { .. }))
                && !definition.members.iter().any(|o| o.start == m.end)
        })
        .unwrap()
        .id;
    let feature = model::frame_member_features(document, frame)
        .into_iter()
        .find(|(m, _)| *m == leg)
        .unwrap()
        .1;
    model::read_member(document, feature).unwrap().output.body
}
/// Wait for the native preview of the current form and return the bounds
/// of `part` in the scene the viewport shows.
fn previewed_bounds(h: &mut Harness, part: EntityId) -> [[f64; 3]; 2] {
    h.until("the native corner preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    let scene = p
        .sketch
        .model_for_tests()
        .display_scene(&p.session, &p.resources)
        .expect("the preview scene is shown");
    let [lo, hi] = scene
        .native_instance_bounds(part)
        .expect("the previewed leg has native bounds");
    [lo, hi]
}
fn click_node(h: &mut Harness, document: &Document, node: EntityId) {
    let frame = model::read_frame(document, the_frame(document)).unwrap();
    let world = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&node];
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(world.map(|v| v as f32), viewport);
    h.click_at(egui::pos2(s[0], s[1]));
}
const LEG_THROUGH: &str = "Leg through, rails butt onto it";
const MITRE_ON_LEG: &str = "Rails mitred, leg below";
const MITRE_AROUND_LEG: &str = "Rails mitred, leg outside";

#[test]
fn a_leg_corner_dropdown_cycles_previews_and_applies_its_construction_in_one_step() {
    let (document, corners) = table_document();
    let mut h = Harness::new(document.clone());
    let leg = leg_part(&document, corners[0]);
    let before = h.app.current().session.document().clone();
    let revision = h.revision();
    reopen(&mut h);
    // A plain rectangle corner of the table is a leg corner: clicking it
    // opens the dropdown there with every construction, leg through first.
    click_node(&mut h, &document, corners[0]);
    let texts = h.texts();
    for label in ["Corner", LEG_THROUGH, MITRE_ON_LEG, MITRE_AROUND_LEG] {
        assert!(texts.iter().any(|t| t == label), "{label}: {texts:?}");
    }
    assert!(
        texts.iter().any(|t| t == &format!("Corner: {LEG_THROUGH}")),
        "{texts:?}"
    );
    // The highlighted entry previews in 3D: the leg runs to the rail tops.
    let [lo, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] - 20.).abs() < 1e-3, "{hi:?}");
    assert!(lo[0].abs() < 1e-3 && lo[1].abs() < 1e-3, "{lo:?}");

    // Down: rails mitred, leg below; the leg stops under the rails.
    h.key(egui::Key::ArrowDown);
    assert!(
        h.texts()
            .iter()
            .any(|t| t == &format!("Corner: {MITRE_ON_LEG}"))
    );
    let [_, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] + 20.).abs() < 1e-3, "{hi:?}");
    // Down: rails mitred, leg outside; the leg is centred on the node.
    h.key(egui::Key::ArrowDown);
    let [lo, hi] = previewed_bounds(&mut h, leg);
    assert!(
        (lo[0] + 20.).abs() < 1e-3 && (lo[1] + 20.).abs() < 1e-3,
        "{lo:?}"
    );
    assert!((hi[2] - 20.).abs() < 1e-3, "{hi:?}");
    // Down wraps to the first entry; Up comes back to the last.
    h.key(egui::Key::ArrowDown);
    let [_, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] - 20.).abs() < 1e-3, "{hi:?}");
    h.key(egui::Key::ArrowUp);
    h.key(egui::Key::ArrowUp);
    assert!(
        h.texts()
            .iter()
            .any(|t| t == &format!("Corner: {MITRE_ON_LEG}"))
    );
    previewed_bounds(&mut h, leg);

    // Enter applies the highlighted construction as the node's override.
    h.key(egui::Key::Enter);
    h.until("the applied corner", |app| {
        app.current().session.revision() > revision
    });
    assert_eq!(h.revision(), revision + 1, "one transaction");
    let after = h.app.current().session.document().clone();
    let stored = model::read_frame(&after, the_frame(&after)).unwrap();
    assert_eq!(
        stored.joint(corners[0]).and_then(|j| j.corner),
        Some(model::FrameCorner::MitreOnLeg)
    );
    assert!(stored.joints.iter().all(|j| j.node == corners[0]));
    let list = cut_list(&after);
    let legs: Vec<f64> = list
        .iter()
        .filter(|r| r.name.starts_with("Leg"))
        .map(|r| r.length_mm.round())
        .collect();
    assert_eq!(legs.iter().filter(|l| **l == 680.).count(), 1, "{legs:?}");
    assert_eq!(legs.iter().filter(|l| **l == 720.).count(), 3, "{legs:?}");
    // One Undo step restores the table exactly.
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &before);
}

#[test]
fn esc_closes_the_corner_dropdown_and_restores_the_joint() {
    let (document, corners) = table_document();
    let mut h = Harness::new(document.clone());
    let leg = leg_part(&document, corners[0]);
    let revision = h.revision();
    reopen(&mut h);
    click_node(&mut h, &document, corners[0]);
    h.key(egui::Key::ArrowDown);
    let [_, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] + 20.).abs() < 1e-3, "{hi:?}");
    h.key(egui::Key::Escape);
    let texts = h.texts();
    assert!(!texts.iter().any(|t| t == MITRE_ON_LEG), "{texts:?}");
    assert!(h.app.current().sketch.model_active(), "the tool stays open");
    // The preview is back to the automatic corner and nothing was written.
    let [_, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] - 20.).abs() < 1e-3, "{hi:?}");
    assert_eq!(h.revision(), revision);
    // Choosing a joint kind in the editor replaces a corner construction.
    click_node(&mut h, &document, corners[0]);
    h.key(egui::Key::ArrowDown);
    h.click_label("Automatic");
    assert!(!h.texts().iter().any(|t| t == MITRE_ON_LEG));
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    let stored = model::read_frame(&after, the_frame(&after)).unwrap();
    assert!(
        stored.joint(corners[0]).is_none_or(|j| j.corner.is_none()),
        "{:?}",
        stored.joints
    );
}

// --- CAD-441: drawing in 3D, T and X, split and merge, member order -------

const RISE: &str = "Rise";
const Z_LOCK: &str = "Z lock (draw along the plane normal)";

/// Fit the view to every node of the frame and `extra` points, as Fit view
/// does, and wait for it to settle.
fn fit_frame(h: &mut Harness, extra: &[[f64; 3]]) {
    let document = h.app.current().session.document().clone();
    let frame = model::read_frame(&document, the_frame(&document)).unwrap();
    let mut points: Vec<[f32; 3]> = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes
        .values()
        .chain(extra)
        .map(|p| p.map(|v| v as f32))
        .collect();
    points.push([0.; 3]);
    let rect = h.app.current().sketch.viewport_rect.unwrap();
    h.app.current_mut().sketch.camera.fit(&points, rect);
    settle_view(h);
}
fn screen_of(h: &Harness, world: [f64; 3]) -> egui::Pos2 {
    let viewport = h.app.current().sketch.viewport_rect.unwrap();
    let s = h
        .app
        .current()
        .sketch
        .camera
        .project(world.map(|v| v as f32), viewport);
    egui::pos2(s[0], s[1])
}
fn node_world(document: &Document, h: &Harness, node: EntityId) -> [f64; 3] {
    model::read_frame(document, the_frame(document))
        .unwrap()
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes[&node]
}

#[test]
fn z_lock_and_typed_rises_draw_four_legs_into_the_table_frame() {
    let mut h = Harness::new(document());
    typed_rectangle(&mut h);
    apply(&mut h);
    let rectangle = h.app.current().session.document().clone();
    let frame_id = the_frame(&rectangle);
    let corners: Vec<EntityId> = model::read_frame(&rectangle, frame_id)
        .unwrap()
        .members
        .iter()
        .map(|m| m.start)
        .collect();
    let revision = h.revision();
    reopen(&mut h);
    fit_frame(&mut h, &[[0., 0., -700.], [1000., 600., -700.]]);
    h.click_label(Z_LOCK);
    h.click_label("Draw in viewport");
    for corner in &corners {
        let at = screen_of(&h, node_world(&rectangle, &h, *corner));
        h.click_at(at);
        h.type_into_field_and_enter(RISE, "-700");
    }
    assert!(
        h.texts().iter().any(|t| t == "8 members · 8 nodes"),
        "{:?}",
        h.texts()
    );
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1, "one transaction");
    let after = h.app.current().session.document().clone();
    let list = cut_list(&after);
    assert_eq!(list.len(), 8, "eight separate Parts");
    let legs: Vec<_> = list
        .iter()
        .filter(|r| r.length_mm.round() == 720.)
        .collect();
    assert_eq!(
        legs.len(),
        4,
        "{:?}",
        list.iter().map(|r| r.length_mm).collect::<Vec<_>>()
    );
    for leg in &legs {
        assert!(leg.issues.is_empty(), "{:?}", leg.issues);
        assert!(
            leg.ends.iter().all(|e| e.angle_deg.abs() < 1e-9),
            "square ends"
        );
    }
    let mut rails: Vec<f64> = list
        .iter()
        .filter(|r| r.length_mm.round() != 720.)
        .map(|r| r.length_mm.round())
        .collect();
    rails.sort_by(f64::total_cmp);
    assert_eq!(rails, [520., 520., 920., 920.], "rails butt onto the legs");
    let (lo, hi) = outside(&after);
    near(lo[0], 0.);
    near(lo[1], 0.);
    near(hi[0], 1000.);
    near(hi[1], 600.);
}

#[test]
fn a_brace_drawn_on_a_temporary_plane_through_two_members_joins_at_both_nodes() {
    let (document, corners) = table_document();
    let mut h = Harness::new(document.clone());
    let frame_id = the_frame(&document);
    let foot = {
        let frame = model::read_frame(&document, frame_id).unwrap();
        let nodes = frame
            .evaluate(h.app.current().session.parameters())
            .unwrap()
            .nodes;
        frame
            .members
            .iter()
            .filter(|m| m.start == corners[1])
            .map(|m| m.end)
            .find(|n| (nodes[n][2] + 700.).abs() < 1e-9)
            .unwrap()
    };
    let revision = h.revision();
    reopen(&mut h);
    fit_frame(&mut h, &[]);
    h.click_at(screen_of(&h, node_world(&document, &h, corners[0])));
    open_frame_details(&mut h, "Node actions");
    h.click_label("Draw on the plane of Front and Leg 1");
    assert!(
        h.texts()
            .iter()
            .any(|t| t == "Drawing on the plane of Front and Leg 1"),
        "{:?}",
        h.texts()
    );
    h.click_at(screen_of(&h, node_world(&document, &h, corners[0])));
    h.click_at(screen_of(&h, node_world(&document, &h, foot)));
    h.key(egui::Key::Enter);
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1);
    let after = h.app.current().session.document().clone();
    let frame = model::read_frame(&after, frame_id).unwrap();
    assert_eq!(frame.members.len(), 9);
    let brace = frame
        .members
        .iter()
        .find(|m| m.start == corners[0] && m.end == foot)
        .expect("a brace from the corner to the foot of leg 2");
    let feature = model::frame_member_features(&after, frame_id)
        .into_iter()
        .find(|(m, _)| *m == brace.id)
        .unwrap()
        .1;
    let part = model::read_member(&after, feature).unwrap().output.body;
    let list = cut_list(&after);
    let r = list.iter().find(|r| r.part == part).unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert!(
        r.ends.iter().all(|e| e.kind.is_some()),
        "joined at both nodes: {:?}",
        r.ends
    );
    // The brace lies in the front face: y = 0 along its line.
    let nodes = frame
        .evaluate(h.app.current().session.parameters())
        .unwrap()
        .nodes;
    near(nodes[&brace.start][1], 0.);
    near(nodes[&brace.end][1], 0.);
}

#[test]
fn clicks_on_a_member_make_t_and_x_joints_and_straight_runs_stay_one_member() {
    let mut h = Harness::new(document());
    open_tool(&mut h);
    h.click_label("Draw in viewport");
    // Points on the Top plane, where they show in the view.
    let at = |h: &Harness, u: f64, v: f64| screen_of(h, [u, v, 0.]);
    // Straight on through a middle point: one member.
    for u in [-150., 0., 150.] {
        let p = at(&h, u, 0.);
        h.click_at(p);
    }
    h.key(egui::Key::Enter);
    let count = |h: &mut Harness| {
        h.texts()
            .into_iter()
            .find(|t| t.ends_with(" nodes"))
            .unwrap_or_default()
    };
    assert_eq!(
        count(&mut h),
        "1 members · 2 nodes",
        "straight run is one member"
    );
    // A T: start on the member's midpoint.
    h.click_label("Draw in viewport");
    for (u, v) in [(0., 0.), (0., 120.)] {
        let p = at(&h, u, v);
        h.click_at(p);
    }
    h.key(egui::Key::Enter);
    // An X: cross the member at a station.
    h.click_label("Draw in viewport");
    for (u, v) in [(-75., -100.), (-75., 0.), (-75., 100.)] {
        let p = at(&h, u, v);
        h.click_at(p);
    }
    h.key(egui::Key::Enter);
    // Rail ends, the T station and branch end, the X start, station and end.
    assert_eq!(count(&mut h), "4 members · 7 nodes", "{:?}", h.texts());
    apply(&mut h);
    let after = h.app.current().session.document().clone();
    let frame = model::read_frame(&after, the_frame(&after)).unwrap();
    let rail = frame.members[0].id;
    let stations: Vec<EntityId> = frame
        .nodes
        .iter()
        .filter(|n| matches!(n.position, NodePosition::Along { member, .. } if member == rail))
        .map(|n| n.id)
        .collect();
    assert_eq!(stations.len(), 2, "a T and an X station on the rail");
    // The T station is at the midpoint.
    let t = frame
        .nodes
        .iter()
        .find_map(|n| match &n.position {
            NodePosition::Along { distance, .. } => Some(distance.clone()),
            _ => None,
        })
        .unwrap();
    let parameters = h.app.current().session.parameters().clone();
    let nodes = frame.evaluate(&parameters).unwrap().nodes;
    let rail_m = frame.member(rail).unwrap();
    let rail_length = {
        let (a, b) = (nodes[&rail_m.start], nodes[&rail_m.end]);
        ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt()
    };
    near(
        t.value_in(
            multicad_core::parameters::Unit::Millimeter,
            Some(&parameters),
        )
        .unwrap(),
        (rail_length / 2.).round(),
    );
    let list = cut_list(&after);
    assert_eq!(list.len(), 4);
    let rail_record = list
        .iter()
        .find(|r| (r.length_mm - rail_length).abs() < 1e-6)
        .expect("the rail runs through at full length");
    assert!(rail_record.ends.iter().all(|e| e.kind.is_none()));
    let butted = list
        .iter()
        .flat_map(|r| r.ends.clone())
        .filter(|e| e.kind == Some(ConnectionKind::Butt) && e.terminates)
        .count();
    assert_eq!(
        butted, 3,
        "the T branch and both X halves butt onto the rail"
    );
}

#[test]
fn splitting_at_a_station_and_merging_back_keep_part_ids_with_undo_and_redo() {
    let mut h = Harness::new(document());
    open_tool(&mut h);
    h.click_label("Draw in viewport");
    let c = h.app.current().sketch.viewport_rect.unwrap().center();
    h.click_at(c + egui::vec2(-150., 0.));
    h.click_at(c + egui::vec2(150., 0.));
    h.key(egui::Key::Enter);
    // A station on its midpoint, with nothing drawn from it.
    h.click_label("Draw in viewport");
    h.click_at(c);
    h.key(egui::Key::Enter);
    apply(&mut h);
    let first = h.app.current().session.document().clone();
    let frame_id = the_frame(&first);
    let parts = |d: &Document| -> Vec<(EntityId, EntityId)> {
        model::frame_member_features(d, frame_id)
            .into_iter()
            .map(|(m, f)| (m, model::read_member(d, f).unwrap().output.body))
            .collect()
    };
    let original = parts(&first);
    assert_eq!(original.len(), 1);
    let station = model::read_frame(&first, frame_id)
        .unwrap()
        .nodes
        .iter()
        .find(|n| matches!(n.position, NodePosition::Along { .. }))
        .unwrap()
        .id;
    reopen(&mut h);
    h.click_at(screen_of(&h, node_world(&first, &h, station)));
    open_frame_details(&mut h, "Node actions");
    let split = h
        .texts()
        .into_iter()
        .find(|t| t.starts_with("Split ") && t.ends_with(" here"))
        .expect("a split action on the station");
    h.click_label(&split);
    apply(&mut h);
    let split_doc = h.app.current().session.document().clone();
    let after = parts(&split_doc);
    assert_eq!(after.len(), 2);
    assert!(
        after.contains(&original[0]),
        "the split member keeps its Part"
    );
    // Undo and Redo restore exactly.
    h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &first);
    h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
    assert_eq!(h.app.current().session.document(), &split_doc);
    // Merge them back at the node: the first keeps its Part.
    let node = model::read_frame(&split_doc, frame_id).unwrap().members[0].end;
    reopen(&mut h);
    h.click_at(screen_of(&h, node_world(&split_doc, &h, node)));
    if !h.texts().iter().any(|label| label.starts_with("Merge ")) {
        open_frame_details(&mut h, "Node actions");
    }
    let merge = h
        .texts()
        .into_iter()
        .find(|t| t.starts_with("Merge "))
        .expect("a merge action on the node");
    h.click_label(&merge);
    apply(&mut h);
    let merged = h.app.current().session.document().clone();
    assert_eq!(parts(&merged), original);
    let list = cut_list(&merged);
    assert_eq!(list.len(), 1);
}

#[test]
fn the_joint_editor_reorders_a_three_member_node_with_preview() {
    let (document, corners) = table_document();
    let mut h = Harness::new(document.clone());
    let leg = leg_part(&document, corners[0]);
    let revision = h.revision();
    reopen(&mut h);
    h.click_at(screen_of(&h, node_world(&document, &h, corners[0])));
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "1. Leg 1 (through)"), "{texts:?}");
    h.click_label("Move Front up");
    assert!(h.texts().iter().any(|t| t == "1. Front (through)"));
    // The preview shows the leg stopping under the rails.
    let [_, hi] = previewed_bounds(&mut h, leg);
    assert!((hi[2] + 20.).abs() < 1e-3, "{hi:?}");
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1);
    let after = h.app.current().session.document().clone();
    let stored = model::read_frame(&after, the_frame(&after)).unwrap();
    let order = stored
        .joint(corners[0])
        .and_then(|j| j.order.clone())
        .unwrap();
    assert_eq!(order[0], stored.members[0].id, "Front runs through");
    let list = cut_list(&after);
    assert_eq!(
        list.iter().filter(|r| r.length_mm.round() == 680.).count(),
        1,
        "leg 1 stops under the rails"
    );
}

fn joint_members<const N: usize>(
    session: &mut Session,
    stock: EntityId,
    paths: [(&str, [f64; 3], [f64; 3]); N],
) -> [EntityId; N] {
    let members = paths.map(|(name, start, end)| {
        model::MemberRequest::new(
            name,
            model::MemberDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                stock,
                path: model::MemberPath::Points {
                    start: start.map(model::length),
                    end: end.map(model::length),
                },
                anchor: Default::default(),
                rotation: None,
                extend_start: None,
                extend_end: None,
            },
        )
    });
    let prepared = model::prepare_members(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &members,
        None,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    members.map(|member| member.body)
}

fn click_joint_menu_option(h: &mut Harness, caption: &str) {
    let out = h.render(vec![]);
    let position = out
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == caption => {
                let position = text.pos + text.galley.size() * 0.5;
                clipped.clip_rect.contains(position).then_some(position)
            }
            _ => None,
        })
        .max_by(|a, b| a.x.total_cmp(&b.x));
    out.drop_without_applying_deltas();
    h.click_at(position.unwrap_or_else(|| panic!("missing menu option {caption}")));
}

#[test]
fn metal_joint_uses_displayed_axes_for_preview_apply_and_cut_list() {
    let mut source = Session::new(document()).unwrap();
    let stock = source
        .document()
        .entities()
        .find(|e| e.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let parts = joint_members(
        &mut source,
        stock,
        [
            ("Long rail", [0., 0., 0.], [520., 0., 0.]),
            ("Cross rail", [0., 0., 0.], [420., 0., 0.]),
        ],
    );
    let open = |session: &Session, selection| {
        let mut h = Harness::new(session.document().clone());
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.click_label("Metal");
        h.app
            .current_mut()
            .sketch
            .set_tree_selection_for_tests(selection);
        h.click_label("Joint");
        h
    };
    let mut parallel = open(&source, parts.into());
    assert!(
        parallel
            .app
            .invoke(Command::Preview, &[], Channel::Ui)
            .unwrap_err()
            .contains("parallel")
    );
    drop(parallel);
    let request = model::TransformRequest::new(
        model::BodyInput {
            body: parts[1],
            producer: model::member_feature(source.document(), parts[1]).unwrap(),
        },
        model::NumericTransform {
            translation: [500., -20., 0.].map(model::length),
            angle: multicad_core::constraint_sketch::Dimension::Literal {
                value: 90.,
                unit: "deg".into(),
            },
            ..Default::default()
        },
    );
    let prepared = model::prepare_transform(
        &source,
        source.revision(),
        Actor::local(Channel::Ui),
        &request,
    )
    .unwrap();
    source.commit(prepared.prepared).unwrap();
    let mut h = open(&source, [parts[0]].into());
    h.click_label("Choose a member");
    click_joint_menu_option(&mut h, "Cross rail");
    apply(&mut h);
    let records = cut_list(h.app.current().session.document());
    for (part, length) in parts.into_iter().zip([520., 420.]) {
        let member = records.iter().find(|r| r.part == part).unwrap();
        assert!((member.length_mm - length).abs() < 1e-5, "{member:?}");
        assert!(
            member
                .ends
                .iter()
                .any(|e| e.kind == Some(model::ConnectionKind::Miter))
        );
        assert!(member.issues.is_empty(), "{:?}", member.issues);
    }
}

#[test]
fn metal_joint_explains_both_stock_extensions_and_blocks_preview_and_apply() {
    let mut source = Session::new(document()).unwrap();
    let stock = source
        .document()
        .entities()
        .find(|entity| entity.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let parts = joint_members(
        &mut source,
        stock,
        [
            ("Long rail", [0., 0., 0.], [500., 0., 0.]),
            ("Cross rail", [500., 0., 0.], [500., 400., 0.]),
        ],
    );
    let before = source.document();
    let mut h = Harness::new(before.clone());
    h.click_label("Metal");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(parts.into());
    h.click_label("Joint");
    let text = h.texts().join("\n");
    assert!(
        text.contains("Extend end") && text.contains("Extend start"),
        "{text}"
    );
    assert_eq!(text.matches("20.00 mm more stock").count(), 2);
    let error = h
        .app
        .invoke(Command::Preview, &[], Channel::Ui)
        .unwrap_err();
    assert!(error.contains("fit the complete mitre"), "{error}");
    let text = h.texts().join("\n");
    assert_eq!(text.matches("20.00 mm more stock").count(), 2, "{text}");
    let project = h.app.current();
    assert!(
        !project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    );
    assert_eq!(project.session.document(), before);
    assert_eq!(h.revision(), 0);
}

#[test]
fn metal_joint_places_a_joining_plate_and_native_hardware_on_picked_grooves() {
    let mut source = Session::new(document()).unwrap();
    let stock = add_line8_stock(&mut source);
    let parts = joint_members(
        &mut source,
        stock,
        [
            ("First slot profile", [0., 0., 0.], [100., 0., 0.]),
            ("Second slot profile", [0., 40., 0.], [100., 40., 0.]),
        ],
    );
    let mut h = Harness::with_size(source.document().clone(), egui::vec2(1440., 1050.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Metal");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(parts.into());
    h.click_label("Joint");
    h.click_label("Add weld");
    assert_eq!(h.app.current().sketch.model_label(), "Member joint");
    h.click_label("Joining block");
    assert_eq!(h.app.current().sketch.model_label(), "Joining block");
    h.click_label("Angle bracket");
    click_joint_menu_option(&mut h, "Joining plate");

    let mut occurrences = [(parts[0], 0.), (parts[1], 40.)];
    occurrences.sort_by_key(|&(part, _)| part);
    for (index, &(_, y)) in occurrences.iter().enumerate() {
        let out = h.render(vec![]);
        let mut pick_buttons: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text)
                    if text.galley.text() == "Pick groove and station in viewport" =>
                {
                    let position = text.pos + text.galley.size() * 0.5;
                    clipped.clip_rect.contains(position).then_some(position)
                }
                _ => None,
            })
            .collect();
        out.drop_without_applying_deltas();
        pick_buttons.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(pick_buttons.len(), 2);
        h.click_at(pick_buttons[index]);
        settle_view(&mut h);
        let camera = &mut h.app.current_mut().sketch.camera;
        *camera = Camera {
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            roll: 0.,
            target: [50., y as f32, 0.],
            scale: 4.,
            perspective: false,
        };
        h.frame(vec![]);
        h.click_at(screen_of(&h, [40., y, 20.]));
        assert!(
            h.texts().iter().any(|label| label.starts_with("Groove ")),
            "the viewport floor pick did not capture a T-slot"
        );
    }

    let revision = h.revision();
    h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    h.until("the checked joining plate preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert_eq!(h.revision(), revision);
    h.click_label("Apply");
    h.until("the applied joining block and hardware", |app| {
        let project = app.current();
        project.session.revision() == revision + 1
            && project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
    });

    let project = h.app.current();
    let doc = project.session.document();
    let connection = doc
        .entities()
        .find_map(|entity| model::read_profile_connection_request(doc, entity.id).ok())
        .unwrap();
    assert_eq!(connection.kind, model::ProfileConnectionKind::JoiningPlate);
    for (attachment, (part, _)) in [connection.first, connection.second]
        .into_iter()
        .zip(occurrences)
    {
        assert_eq!(attachment.member.body, part);
        let model::ProfileConnectorAnchor::Groove { station, .. } = attachment.anchor else {
            panic!("expected a groove attachment");
        };
        let station_mm = station
            .value_in(multicad_core::parameters::Unit::Millimeter, None)
            .unwrap();
        assert!((station_mm - 40.).abs() < 0.01, "station {station_mm}");
    }
    let scene = project.scene.visible().unwrap();
    let hardware: Vec<_> = doc
        .entities()
        .filter_map(|entity| model::read_profile_connection_output(doc, entity.id).ok())
        .filter(|output| output.connection == connection.connection)
        .collect();
    assert_eq!(hardware.len(), 5, "plate, two screws and two slot nuts");
    for output in hardware {
        assert!(scene.instance_bounds(output.output.body).is_some());
    }
}

#[test]
fn metal_joint_adds_a_weld_to_the_selected_saved_joint_and_schedule() {
    let mut source = Session::new(document()).unwrap();
    let stock = source
        .document()
        .entities()
        .find(|entity| entity.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let [a, b, c] = joint_members(
        &mut source,
        stock,
        [
            ("First steel rail", [0., 0., 0.], [500., 0., 0.]),
            ("Middle steel rail", [500., 0., 0.], [500., 400., 0.]),
            ("Last steel rail", [500., 400., 0.], [1000., 400., 0.]),
        ],
    );
    let definitions = [
        (
            "First saved joint".into(),
            model::ConnectionDefinition {
                trim_to_stock: false,
                members: [a, b],
                kind: ConnectionKind::Miter,
                gap: None,
            },
        ),
        (
            "Second saved joint".into(),
            model::ConnectionDefinition {
                trim_to_stock: false,
                members: [c, b],
                kind: ConnectionKind::Butt,
                gap: Some(model::length(0.)),
            },
        ),
    ];
    let prepared = model::prepare_connections(
        &source,
        source.revision(),
        Actor::local(Channel::Ui),
        &definitions,
    )
    .unwrap();
    source.commit(prepared).unwrap();
    let before = source.document();
    let second = model::connections(before)
        .find(|entity| entity.name == "Second saved joint")
        .unwrap()
        .id;
    let mut h = Harness::new(before.clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Metal");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests([b, c].into());
    h.click_label("Joint");
    assert!(
        h.texts()
            .iter()
            .any(|text| text
                == "Joining blocks require two compatible Line 8 aluminum slot profiles.")
    );
    h.click_label("Joining block");
    assert_eq!(h.app.current().sketch.model_label(), "Member joint");
    h.click_label("Cancel");
    h.app
        .current_mut()
        .sketch
        .set_tree_selection_for_tests(Default::default());
    h.click_label("Joint");
    h.click_label("Edit a saved joint");
    click_joint_menu_option(&mut h, "Second saved joint");
    h.type_into_field("Gap", "2 mm");
    assert!(
        h.texts()
            .iter()
            .any(|text| text == "Apply the joint changes before adding a weld.")
    );
    h.click_label("Add weld");
    assert_eq!(h.app.current().sketch.model_label(), "Member joint");
    h.type_into_field("Gap", "0 mm");
    h.click_label("Add weld");
    assert_eq!(h.app.current().sketch.model_label(), "Weld joint");
    assert!(h.texts().iter().any(|text| text == "Second saved joint"));
    apply(&mut h);
    settle_view(&mut h);

    let project = h.app.current();
    let doc = project.session.document();
    assert_eq!(model::connections(doc).count(), 2);
    assert_eq!(
        model::read_connection(doc, second).unwrap(),
        definitions[1].1
    );
    let weld = model::welds(doc).next().unwrap();
    assert_eq!(model::read_weld(doc, weld.id).unwrap().connection, second);
    let compiled = multicad_model::Compiler::default().compile(doc, 0).unwrap();
    let welds = compiled.weld_schedule(doc).unwrap();
    let [record] = welds.as_slice() else {
        panic!("one scheduled weld")
    };
    assert_eq!(record.connection, second);
    assert_eq!(record.members, [c, b]);
    let schedule = multicad_model::schedules::weld_schedule(doc, 0, &welds).unwrap();
    assert_eq!(
        &schedule.rows[0][1..4],
        &["W1", "butt", "Last steel rail / Middle steel rail"]
    );
    let scene = project.scene.visible().unwrap();
    let [marker] = scene.weld_markers() else {
        panic!("one native weld annotation")
    };
    assert_eq!(marker.mark, "W1");
    assert_eq!(marker.members, [c, b]);
    assert_eq!(marker.position, record.joint_plane.0);
    let [arrow_side] = marker.paths.as_slice() else {
        panic!("one outside path for the butt weld");
    };
    assert!(arrow_side.len() >= 2);
}

#[test]
fn a_saved_weld_shows_its_sides_can_be_picked_and_disappears_after_removal() {
    use crate::viewport::Scene;
    use multicad_core::{
        drawings::WeldSide,
        project_file::{self, FileLimits, ProjectFile},
    };

    let mut source = Session::new(document()).unwrap();
    let material = source
        .document()
        .entities()
        .find(|entity| matches!(entity.data, EntityData::Material { .. }))
        .unwrap()
        .id;
    let stock = LibraryDefinition::Stock(Stock {
        material,
        paneling: None,
        specification: StockKind::Profile {
            designation: "SHS 30×30×2".into(),
            length_mm: 6000.,
            width_mm: 30.,
            height_mm: 30.,
            wall_mm: Some(2.),
            shape: ProfileShape::Rectangular,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "SHS 30×30×2")
    .unwrap();
    let stock_id = stock.id;
    let actor = Actor::local(Channel::Ui);
    let edit = prepare_library(&source, source.revision(), actor.clone(), &[stock]).unwrap();
    source.commit(edit).unwrap();

    let members @ [front_a, front_b, rear_a, rear_b] = joint_members(
        &mut source,
        stock_id,
        [
            ("Front rail", [0., 0., 0.], [180., 0., 0.]),
            ("Front return", [180., 0., 0.], [180., 140., 0.]),
            ("Rear rail", [0., 260., 0.], [180., 260., 0.]),
            ("Rear return", [180., 260., 0.], [180., 400., 0.]),
        ],
    );
    let connections = [
        ("Front saved mitre".into(), [front_a, front_b]),
        ("Rear saved mitre".into(), [rear_a, rear_b]),
    ]
    .map(|(name, members)| {
        (
            name,
            model::ConnectionDefinition {
                trim_to_stock: false,
                members,
                kind: ConnectionKind::Miter,
                gap: None,
            },
        )
    });
    let edit = model::prepare_connections(&source, source.revision(), actor, &connections).unwrap();
    source.commit(edit).unwrap();
    let before = source.document().clone();
    let front_joint = model::connections(&before)
        .find(|joint| joint.name == "Front saved mitre")
        .unwrap()
        .id;

    let geometry = |scene: &Scene| {
        assert_eq!(scene.instances().len(), members.len());
        members.map(|part| {
            (
                scene.source_producer(part).unwrap(),
                scene.native_instance_bounds(part).unwrap(),
            )
        })
    };
    let marker = |scene: &Scene| {
        let [weld] = scene.weld_markers() else {
            panic!(
                "expected one weld on the two joints, got {:?}",
                scene.weld_markers()
            );
        };
        assert_eq!(weld.mark, "W1");
        assert_eq!(weld.members, [front_a, front_b]);
        assert_eq!(weld.size_mm, Some(4.));
        assert!(
            weld.paths
                .iter()
                .flatten()
                .all(|point| point[1].abs() < 30.)
        );
        weld.clone()
    };
    let preview = |h: &mut Harness| {
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        h.until("the checked native weld preview", |app| {
            let p = app.current();
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        let p = h.app.current();
        p.sketch
            .model_for_tests()
            .display_scene(&p.session, &p.resources)
            .unwrap()
    };
    let apply_preview = |h: &mut Harness| {
        let revision = h.revision();
        h.app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
        h.until("the applied weld transaction", |app| {
            app.current().session.revision() == revision + 1 && !app.current().sketch.model_active()
        });
        settle_view(h);
        h.app.current().scene.visible().unwrap().clone()
    };
    let midpoint = |path: &[[f64; 3]]| {
        assert_eq!(path.len(), 2);
        std::array::from_fn(|i| (path[0][i] + path[1][i]) * 0.5)
    };
    let project = |h: &mut Harness, camera: Camera, point: [f64; 3]| {
        h.app.current_mut().sketch.camera = camera;
        h.frame(vec![]);
        let sketch = &h.app.current().sketch;
        let rect = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project(point.map(|n| n as f32), rect);
        let at = egui::pos2(x, y);
        assert!(
            rect.shrink(80.).contains(at),
            "weld at {at:?} out of {rect:?}"
        );
        at
    };
    let top = Camera {
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [140., 130., 0.],
        scale: 1.4,
        ..Default::default()
    };
    let tilted = Camera {
        yaw: Camera::PLAN_YAW + 0.3,
        pitch: 1.15,
        scale: 1.9,
        ..top
    };

    let mut h = Harness::new(before.clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    settle_view(&mut h);
    let initial = h.app.current().scene.visible().unwrap();
    assert!(initial.weld_markers().is_empty());
    let original_geometry = geometry(initial);
    h.click_label("Metal");
    h.click_label("Joint");
    h.click_label("Edit a saved joint");
    click_joint_menu_option(&mut h, "Front saved mitre");
    h.click_label("Add weld");

    let initial_revision = h.revision();
    let candidate = preview(&mut h);
    let arrow = marker(&candidate);
    assert_eq!(arrow.paths.len(), 1);
    let at = midpoint(&arrow.paths[0]);
    let length = |path: &[[f64; 3]]| {
        path.windows(2)
            .map(|p| {
                (0..3)
                    .map(|i| (p[1][i] - p[0][i]).powi(2))
                    .sum::<f64>()
                    .sqrt()
            })
            .sum::<f64>()
    };
    let diagonal = 30. * 2.0_f64.sqrt();
    assert!((length(&arrow.paths[0]) - diagonal).abs() < 1e-4);
    assert_eq!(geometry(&candidate), original_geometry);
    assert_eq!(h.revision(), initial_revision);
    assert_eq!(h.app.current().session.document(), &before);
    let committed = apply_preview(&mut h);
    assert_eq!(marker(&committed), arrow);
    assert_eq!(geometry(&committed), original_geometry);
    let document = h.app.current().session.document();
    let saved = model::read_weld(document, arrow.id).unwrap();
    assert_eq!(saved.connection, front_joint);
    assert_eq!(saved.side, WeldSide::Arrow);

    // The corresponding point on the identical rear joint selects no weld.
    let [x, y, z] = at;
    let rear = project(&mut h, top, [x, y + 260., z]);
    assert!(
        committed
            .pick_face(
                top.ray(rear, h.app.current().sketch.viewport_rect.unwrap())
                    .unwrap()
            )
            .is_some()
    );
    h.click_at(rear);
    assert!(!h.texts().iter().any(|label| label == "Edit weld"));
    let pick = |h: &mut Harness, camera: Camera| {
        let at = project(h, camera, at);
        h.click_at(at);
        let labels = h.texts();
        assert!(labels.iter().any(|label| label == "Weld W1"), "{labels:?}");
        assert!(
            labels.iter().any(|label| label == "Edit weld"),
            "{labels:?}"
        );
    };
    pick(&mut h, tilted);
    h.click_label("Edit weld");
    h.click_label("Both");
    let before_both = h.app.current().session.document().clone();
    let candidate = preview(&mut h);
    let both = marker(&candidate);
    assert_eq!(both.id, arrow.id);
    assert_eq!(both.paths.len(), 2);
    assert!(both.paths.contains(&arrow.paths[0]));
    for side in &both.paths {
        assert!((length(side) - diagonal).abs() < 1e-4);
    }
    let z = both
        .paths
        .iter()
        .map(|side| midpoint(side)[2])
        .collect::<Vec<_>>();
    assert!(((z[0] - z[1]).abs() - 30.).abs() < 1e-4);
    assert_eq!(h.app.current().session.document(), &before_both);
    assert_eq!(geometry(&candidate), original_geometry);
    let committed = apply_preview(&mut h);
    assert_eq!(marker(&committed), both);
    assert_eq!(geometry(&committed), original_geometry);
    assert_eq!(
        model::read_weld(h.app.current().session.document(), arrow.id)
            .unwrap()
            .side,
        WeldSide::Both
    );

    pick(&mut h, top);
    h.click_label("Edit weld");
    h.click_label("All around");
    let before_closed = h.app.current().session.document().clone();
    let candidate = preview(&mut h);
    let closed = marker(&candidate);
    assert_eq!(closed.id, arrow.id);
    let [contour] = closed.paths.as_slice() else {
        panic!("one all-around outer loop, got {:?}", closed.paths);
    };
    assert_eq!(contour.first(), contour.last());
    assert!((length(contour) - 2. * (diagonal + 30.)).abs() < 1e-4);
    assert_eq!(h.app.current().session.document(), &before_closed);
    assert_eq!(geometry(&candidate), original_geometry);
    let committed = apply_preview(&mut h);
    assert_eq!(marker(&committed), closed);
    assert_eq!(geometry(&committed), original_geometry);
    let document = h.app.current().session.document();
    assert!(model::read_weld(document, closed.id).unwrap().all_around);

    let mut bytes = std::io::Cursor::new(Vec::new());
    project_file::write(
        &ProjectFile::new(document.clone()).unwrap(),
        &mut bytes,
        FileLimits::default(),
    )
    .unwrap();
    bytes.set_position(0);
    let reopened_document = project_file::read(
        &mut bytes,
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&reopened_document, document);
    let mut reopened = Harness::new(reopened_document);
    settle_view(&mut reopened);
    let scene = reopened.app.current().scene.visible().unwrap();
    assert_eq!(marker(scene), closed);
    assert_eq!(geometry(scene), original_geometry);
    pick(&mut reopened, tilted);
    let revision = reopened.revision();
    reopened.click_label("Remove weld");
    reopened.until("the removal of the selected weld", |app| {
        app.current().session.revision() == revision + 1
    });
    settle_view(&mut reopened);
    let project = reopened.app.current();
    assert_eq!(project.session.document(), &before);
    let scene = project.scene.visible().unwrap();
    assert!(scene.weld_markers().is_empty());
    assert_eq!(geometry(scene), original_geometry);
}

#[test]
fn weld_schedule_drag_saves_weld_identity_and_marks_a_new_row() {
    use multicad_core::{
        drawings::{WeldSide, WeldSymbol},
        project_file::{self, FileLimits, ProjectFile},
    };

    let mut source = Session::new(document()).unwrap();
    let stock = source
        .document()
        .entities()
        .find(|entity| entity.name == "SHS 40×40×2")
        .unwrap()
        .id;
    let [a, b, c, d, e, f, g, i] = joint_members(
        &mut source,
        stock,
        [
            ("Left rail", [0., 0., 0.], [180., 0., 0.]),
            ("Left return", [180., 0., 0.], [180., 140., 0.]),
            ("Middle rail", [280., 0., 0.], [400., 0., 0.]),
            ("Middle return", [400., 0., 0.], [400., 140., 0.]),
            ("Right rail", [520., 0., 0.], [640., 0., 0.]),
            ("Right return", [640., 0., 0.], [640., 140., 0.]),
            ("End rail", [780., 0., 0.], [900., 0., 0.]),
            ("End return", [900., 0., 0.], [900., 140., 0.]),
        ],
    );
    let connection_names = ["Left joint", "Middle joint", "Right joint", "End joint"];
    let connections = connection_names
        .into_iter()
        .zip([[a, b], [c, d], [e, f], [g, i]])
        .map(|(name, members)| {
            (
                name.into(),
                model::ConnectionDefinition {
                    members,
                    kind: ConnectionKind::Miter,
                    gap: None,
                    trim_to_stock: false,
                },
            )
        })
        .collect::<Vec<_>>();
    let actor = Actor::local(Channel::Ui);
    let edit = model::prepare_connections(&source, source.revision(), actor.clone(), &connections)
        .unwrap();
    source.commit(edit).unwrap();
    let [left, middle, right, end] = connection_names.map(|name| {
        model::connections(source.document())
            .find(|joint| joint.name == name)
            .unwrap()
            .id
    });
    let add_weld = |session: &mut Session, joint, mark: &str, notes: &str| {
        let (weld, edit) = model::prepare_weld(
            session,
            session.revision(),
            actor.clone(),
            &model::WeldDefinition {
                connection: joint,
                mark: mark.into(),
                symbol: WeldSymbol::Fillet,
                side: WeldSide::Arrow,
                size: Some(model::length(4.)),
                length: None,
                all_around: false,
                field: false,
                process: String::new(),
                notes: notes.into(),
                frame_joint: None,
            },
        )
        .unwrap();
        session.commit(edit).unwrap();
        weld
    };
    let w10 = add_weld(&mut source, right, "W10", "Clamp the right return");
    let w20 = add_weld(&mut source, end, "W20", "Reach from the end");
    let w30 = add_weld(&mut source, left, "W30", "Start with a clean edge");

    let open_schedule = |document: Document| {
        let mut h = Harness::new(document);
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        settle_view(&mut h);
        h.click_label("Metal");
        h.click_label("Weld schedule");
        h.frame(vec![]);
        h
    };
    let check_rows = |h: &mut Harness, expected: &[&str]| {
        let texts = h.texts();
        for (index, mark) in expected.iter().enumerate() {
            let label = format!("{}. {mark}", index + 1);
            assert!(texts.contains(&label), "missing {label} in {texts:?}");
        }
        assert!(texts.iter().any(|label| label == "Clamp the right return"));
    };
    let mut h = open_schedule(source.document().clone());
    assert!(h.texts().iter().any(|label| label == "Suggested order"));
    check_rows(&mut h, &["W30", "W10", "W20"]);
    assert_eq!(h.app.current().session.document(), source.document());
    let out = h.render(vec![]);
    let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
    let [from, to] = ["Reorder W20", "Reorder W30"].map(|label| {
        let bounds = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("missing drag handle {label}"));
        egui::pos2(
            ((bounds.x0 + bounds.x1) * 0.5) as f32,
            ((bounds.y0 + bounds.y1) * 0.5) as f32,
        )
    });
    out.drop_without_applying_deltas();
    drag_member_handle(&mut h, from, to - egui::vec2(0., 2.));
    check_rows(&mut h, &["W20", "W30", "W10"]);
    assert!(!h.texts().iter().any(|label| label == "Suggested order"));
    let revision = h.revision();
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1);
    let saved = h.app.current().session.document();
    assert_eq!(
        model::weld_schedule_order(saved).unwrap(),
        Some(vec![w20, w30, w10])
    );
    let mut bytes = std::io::Cursor::new(Vec::new());
    project_file::write(
        &ProjectFile::new(saved.clone()).unwrap(),
        &mut bytes,
        FileLimits::default(),
    )
    .unwrap();
    bytes.set_position(0);
    let reopened = project_file::read(
        &mut bytes,
        FileLimits::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(&reopened, saved);
    let mut fresh = open_schedule(reopened.clone());
    check_rows(&mut fresh, &["W20", "W30", "W10"]);
    assert!(!fresh.texts().iter().any(|label| label == "New"));

    let mut amended = Session::new(reopened).unwrap();
    let w40 = add_weld(&mut amended, middle, "W40", "Check the middle fit");
    let mut amended = open_schedule(amended.document().clone());
    check_rows(&mut amended, &["W20", "W30", "W40", "W10"]);
    assert!(amended.texts().iter().any(|label| label == "New"));
    apply(&mut amended);
    assert_eq!(
        model::weld_schedule_order(amended.app.current().session.document()).unwrap(),
        Some(vec![w20, w30, w40, w10])
    );
}

fn add_line8_stock(session: &mut Session) -> EntityId {
    let material = Entity::new(
        "6063 aluminium",
        EntityData::Material {
            density_kg_m3: Some(2700.),
            color_rgba: [166, 170, 179, 255],
            section_hatch: None,
        },
    );
    let line8 = LibraryDefinition::Stock(Stock {
        material: material.id,
        paneling: None,
        specification: StockKind::Profile {
            designation: "item 0.0.026.03".into(),
            length_mm: 6000.,
            width_mm: 40.,
            height_mm: 40.,
            wall_mm: None,
            shape: ProfileShape::ItemLine8_40x40,
            section: None,
            corner_radius_mm: None,
            web_mm: None,
            standard_size: None,
            saw_kerf_mm: None,
        },
    })
    .entity(EntityId::new(), "Line 8 40×40")
    .unwrap();
    let stock = line8.id;
    let prepared = prepare_library(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        &[material, line8],
    )
    .unwrap();
    session.commit(prepared).unwrap();
    stock
}

/// The CAD-440 document with item Line 8 40×40 stock instead of steel.
fn line8_document() -> Document {
    let mut session = Session::new(document()).unwrap();
    let shs = session
        .document()
        .entities()
        .filter(|e| e.name == "SHS 40×40×2")
        .map(|e| Mutation::Remove(e.id))
        .collect();
    add_line8_stock(&mut session);
    let p = session
        .prepare(multicad_core::commands::Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Line 8 stock".into(),
            edits: shs,
        })
        .unwrap();
    session.commit(p).unwrap();
    session.document().clone()
}

#[test]
fn a_line_8_rectangle_shows_fastener_badges_and_the_joint_editor_removes_one() {
    let mut h = Harness::new(line8_document());
    typed_rectangle(&mut h);
    apply(&mut h);
    let document = h.app.current().session.document().clone();
    let frame_id = the_frame(&document);
    assert_eq!(
        model::frame_fastener_connections(&document, frame_id).len(),
        4
    );
    let lengths: Vec<f64> = cut_list(&document)
        .iter()
        .map(|r| r.length_mm.round())
        .collect();
    // Drawn inner: the long members run through to the corners and the
    // short ones butt between them, 1000 × 600 outside.
    assert_eq!(
        lengths.iter().filter(|l| **l == 1000.).count(),
        2,
        "{lengths:?}"
    );
    assert_eq!(
        lengths.iter().filter(|l| **l == 520.).count(),
        2,
        "{lengths:?}"
    );
    // Publishing the native fastener geometry can take longer on a busy runner.
    h.until_with_timeout(
        "the applied Line 8 frame scene",
        std::time::Duration::from_secs(90),
        |app| {
            let project = app.current();
            project
                .scene
                .is_current(project.session.document().id(), project.session.revision())
        },
    );
    reopen(&mut h);
    let texts = h.texts();
    assert_eq!(texts.iter().filter(|t| *t == "F").count(), 4, "{texts:?}");
    let frame = model::read_frame(&document, frame_id).unwrap();
    let corner = frame.members[0].start;
    h.click_at(screen_of(&h, node_world(&document, &h, corner)));
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "Fastener"), "{texts:?}");
    assert!(
        !texts.iter().any(|t| t.starts_with("Weld gap")),
        "{texts:?}"
    );
    h.click_label("Automatic (universal end, else angle bracket)");
    h.click_label("No fastener");
    let texts = h.texts();
    assert!(texts.iter().any(|t| t == "B→*"), "{texts:?}");
    assert_eq!(texts.iter().filter(|t| *t == "F").count(), 3, "{texts:?}");
    let revision = h.revision();
    apply(&mut h);
    assert_eq!(h.revision(), revision + 1, "one transaction");
    let after = h.app.current().session.document().clone();
    let stored = model::read_frame(&after, frame_id).unwrap();
    assert_eq!(
        stored.joint(corner).and_then(|j| j.fastener),
        Some(model::FrameFastener::None)
    );
    let connections = model::frame_fastener_connections(&after, frame_id);
    assert_eq!(connections.len(), 3);
    assert!(!connections.keys().any(|(node, _)| *node == corner));
    assert_eq!(model::welds(&after).count(), 0, "no weld records");
}

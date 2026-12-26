use super::*;
use crate::{architecture_navigation::Category, modeling::ModelingTool};

fn stair_wall_fixture() -> (Session, EntityId, multicad_core::model::WallRequest) {
    use multicad_core::model;
    let actor = || Actor::local(Channel::Ui);
    let mut session =
        Session::new(Document::new("Stair placement beside a wall").unwrap()).unwrap();
    let (level, prepared) = model::prepare_level(
        &session,
        0,
        actor(),
        "Ground",
        &model::LevelDefinition {
            elevation: model::length(0.),
            height: model::length(3000.),
            slab_thickness: model::length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let wall_type = model::NewType::new(
        "Wall 200",
        model::NewTypeKind::Wall(model::WallTypeDefinition {
            thickness: model::length(200.),
            height: model::length(2500.),
            justification: model::Justification::Center,
            material: None,
        }),
    );
    let wall = model::WallRequest::new(
        "Clearance wall",
        model::WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            layer_placement: None,
            output: model::BodyOutput {
                body: EntityId::new(),
            },
            wall_type: wall_type.id,
            path: [[0., 0.], [8000., 0.]]
                .map(|at| at.map(model::length))
                .to_vec(),
            closed: false,
            level: Some(level),
            base_z: model::length(0.),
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
        &[wall_type],
        &model::WallChange::Create(&wall),
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    (session, level, wall)
}

#[test]
fn stair_viewport_snaps_angles_and_wall_clearance_and_applies_its_drawn_footprint() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{model, parameters::Unit, sketch::Datum};
    use multicad_model::Compiler;
    use multicad_precision::PortableMath as _;

    let (mut session, level, wall) = stair_wall_fixture();
    let actor = || Actor::local(Channel::Ui);
    let source = session.document().clone();
    let size = egui::vec2(1360., 860.);
    let open = |document: &Document| {
        let mut h = Harness::with_size(document.clone(), size);
        h.click_label("Architecture");
        h.click_label("3D");
        assert!(h.app.current().sketch.architecture_recall().plan);
        h.click_label("Stairs");
        h.app.current_mut().sketch.camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [3600., 2200., 0.],
            scale: 0.075,
            perspective: false,
        };
        h.frame(vec![]);
        h
    };
    let point = |h: &mut Harness, [x, y]: [f32; 2], shift, clicked| {
        let project = h.app.current();
        let rect = project.sketch.viewport_rect.unwrap();
        let [x, y, _] = project.sketch.camera.project([x, y, 0.], rect);
        let pos = egui::pos2(x, y);
        assert!(rect.contains(pos), "stair pointer {pos:?} outside {rect:?}");
        let modifiers = if shift {
            egui::Modifiers::SHIFT
        } else {
            egui::Modifiers::NONE
        };
        if clicked {
            for pressed in [true, false] {
                let mut events = vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers,
                    },
                ];
                if shift && !pressed {
                    // Shift was held on mouse release, even though it is up
                    // when the same frame's event batch finishes.
                    events.push(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
                }
                paint(&mut h.app, &h.ctx, size, events).drop_without_applying_deltas();
            }
        }
        let live_modifiers = if clicked {
            egui::Modifiers::NONE
        } else {
            modifiers
        };
        paint(
            &mut h.app,
            &h.ctx,
            size,
            vec![
                egui::Event::ModifiersChanged(live_modifiers),
                egui::Event::PointerMoved(pos),
            ],
        )
    };
    let length = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).portable_hypot(a[1] - b[1]);
    let outline = |h: &Harness, output: egui::FullOutput| {
        let project = h.app.current();
        let camera = project.sketch.camera;
        let rect = project.sketch.viewport_rect.unwrap();
        let footprint = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Path(path)
                    if path.points.len() == 5 && path.points.first() == path.points.last() =>
                {
                    Some(std::array::from_fn::<_, 4, _>(|index| {
                        camera
                            .on_plane(path.points[index], rect, Datum::Xy.frame())
                            .unwrap()
                    }))
                }
                _ => None,
            })
            .find(|points| {
                (length(points[0], points[1]) - 4320.).abs() < 0.02
                    && (length(points[1], points[2]) - 1000.).abs() < 0.02
            })
            .expect("the drawn 4320 × 1000 mm stair footprint");
        output.drop_without_applying_deltas();
        footprint
    };
    let close = |actual: f64, expected: f64| {
        assert!(
            (actual - expected).abs() < 0.02,
            "{actual}, expected {expected}"
        );
    };
    let position = |footprint: [[f64; 2]; 4], at: [f64; 2], degrees: f64| {
        for axis in 0..2 {
            close((footprint[0][axis] + footprint[3][axis]) * 0.5, at[axis]);
        }
        let [a, b, _, _] = footprint;
        close(
            (b[1] - a[1]).portable_atan2(b[0] - a[0]).to_degrees(),
            degrees,
        );
    };
    let apply = |h: &mut Harness,
                 before: &Document,
                 footprint: [[f64; 2]; 4],
                 at: [f64; 2],
                 degrees: f64| {
        h.until("an applicable stair preview", |app| {
            let p = app.current();
            assert_eq!(p.sketch.model_for_tests().error(), None, "stair preview");
            p.sketch.model_can_apply(&p.session, &p.resources)
        });
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), before);
        h.click_label("Apply");
        h.until("the applied stair", |app| {
            app.current().session.revision() == 1
        });
        let document = h.app.current().session.document();
        let feature = document
            .entities()
            .find(|entity| {
                matches!(&entity.data, EntityData::Feature { definition, .. }
                if definition.type_id == model::STAIR_TYPE)
            })
            .unwrap()
            .id;
        let stair = model::read_stair(document, feature).unwrap();
        assert_eq!(stair.level, level);
        close(stair.direction_deg, degrees);
        for (coordinate, expected) in stair.start.iter().zip(at) {
            close(
                coordinate.value_in(Unit::Millimeter, None).unwrap(),
                expected,
            );
        }
        let compiled = Compiler::default().compile(document, h.revision()).unwrap();
        assert_eq!(compiled.snapshot().bodies[&stair.output.body], feature);
        let shape = &compiled.snapshot().shapes[&feature];
        assert_eq!(shape.solid_count, 1);
        for axis in 0..2 {
            let coords = footprint.iter().map(|point| point[axis]);
            close(
                shape.bounds.min[axis],
                coords.clone().fold(f64::INFINITY, f64::min),
            );
            close(
                shape.bounds.max[axis],
                coords.fold(f64::NEG_INFINITY, f64::max),
            );
        }
        close(shape.bounds.min[2], 0.);
        close(shape.bounds.max[2], 3000.);
        // Each tread contributes its triangular rise plus the slab.
        // The toe clips the first 216 mm of the ramp at ground level.
        assert_eq!(stair.slab_thickness, Some(model::length(150.)));
        let expected = 1000. * (4320. * (150. + 187.5 / 2.) - 216. * 150. / 2.);
        assert!((shape.volume_mm3 - expected).abs() < 1e-2);
    };

    let mut h = open(&source);
    for y in [640., 420.] {
        let output = point(&mut h, [1500., y], false, false);
        let footprint = outline(&h, output);
        position(footprint, [1500., 600.], 0.);
        close(footprint[0][1], 100.);
    }
    let output = point(&mut h, [1534., 423.], true, false);
    position(outline(&h, output), [1534., 423.], 0.);
    let picking_direction = |h: &mut Harness| {
        h.texts()
            .iter()
            .any(|text| text.contains("Click to set the walking direction"))
    };
    point(&mut h, [1500., 420.], false, true).drop_without_applying_deltas();
    point(&mut h, [1500., 420.], false, true).drop_without_applying_deltas();
    assert!(
        picking_direction(&mut h),
        "clicking the same pointer after the first riser snaps does not set a direction"
    );
    let blocked = point(&mut h, [1500., -1000.], false, true);
    assert!(blocked.shapes.iter().any(|entry| matches!(&entry.shape,
        egui::Shape::Text(text) if text.galley.text().contains("Stair footprint overlaps a wall")
    )));
    blocked.drop_without_applying_deltas();
    assert!(picking_direction(&mut h));
    let output = point(&mut h, [2500., 637.], false, false);
    let footprint = outline(&h, output);
    position(footprint, [1500., 600.], 0.);
    point(&mut h, [2500., 637.], false, true).drop_without_applying_deltas();
    apply(&mut h, &source, footprint, [1500., 600.], 0.);

    for (first, at, aim, shift, degrees) in [
        ([2003., 2004.], [2000., 2000.], [3000., 2540.], false, 45.),
        ([2003., 2004.], [2000., 2000.], [2140., 3000.], false, 90.),
        (
            [2033., 2237.],
            [2033., 2237.],
            [3033., 2737.],
            true,
            500_f64.portable_atan2(1000.).to_degrees(),
        ),
    ] {
        let mut h = open(&source);
        point(&mut h, first, shift, true).drop_without_applying_deltas();
        let output = point(&mut h, aim, shift, false);
        let footprint = outline(&h, output);
        position(footprint, at, degrees);
        point(&mut h, aim, shift, true).drop_without_applying_deltas();
        apply(&mut h, &source, footprint, at, degrees);
    }

    let mut placed = Session::new(source.clone()).unwrap();
    let translate_y = |y| model::NumericTransform {
        translation: [0., y, 0.].map(model::length),
        ..Default::default()
    };
    let move_wall = model::TransformRequest::new(
        model::BodyInput {
            body: wall.body,
            producer: wall.feature,
        },
        translate_y(1500.),
    );
    let prepared =
        model::prepare_transform(&placed, placed.revision(), actor(), &move_wall).unwrap();
    placed.commit(prepared.prepared).unwrap();
    let copy_wall = model::InstanceCopyRequest::new(
        model::InstanceCopySource::Part {
            source: model::BodyInput {
                body: wall.body,
                producer: move_wall.feature,
            },
        },
        translate_y(1800.),
    );
    let prepared =
        model::prepare_instance_copies(&placed, placed.revision(), actor(), &[copy_wall]).unwrap();
    placed.commit(prepared.prepared).unwrap();

    let mut h = open(placed.document());
    let old_path = point(&mut h, [1500., 640.], false, false);
    position(outline(&h, old_path), [1500., 640.], 0.);
    for (hover_y, expected_y, wall_face_y) in [(2140., 2100., 1600.), (3940., 3900., 3400.)] {
        let output = point(&mut h, [1500., hover_y], false, false);
        let footprint = outline(&h, output);
        position(footprint, [1500., expected_y], 0.);
        close(footprint[0][1], wall_face_y);
    }
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), placed.document());

    let mut boundary = model::read_wall(session.document(), wall.feature).unwrap();
    boundary.closed = true;
    boundary.path = [[2200., 0.], [4800., 0.], [4800., 6200.], [2200., 6200.]]
        .map(|at| at.map(model::length))
        .to_vec();
    let prepared = model::prepare_wall_edit(
        &session,
        session.revision(),
        actor(),
        wall.feature,
        &boundary,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    let narrow = session.document();
    let mut h = open(narrow);
    let output = point(&mut h, [3500., 1500.], true, false);
    let eastward = outline(&h, output);
    position(eastward, [3500., 1500.], 0.);
    assert!(
        eastward[1][0] > 4900.,
        "the default heading crosses the east wall"
    );
    let output = point(&mut h, [3500., 1500.], false, false);
    position(outline(&h, output), [3500., 1500.], 90.);
    point(&mut h, [3500., 1500.], false, true).drop_without_applying_deltas();
    assert!(picking_direction(&mut h));
    let output = point(&mut h, [3500., 2500.], false, false);
    let footprint = outline(&h, output);
    position(footprint, [3500., 1500.], 90.);
    point(&mut h, [3500., 2500.], false, true).drop_without_applying_deltas();
    apply(&mut h, narrow, footprint, [3500., 1500.], 90.);
}

#[test]
fn quarter_turn_stair_previews_and_applies_against_both_finite_wall_faces() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{model, parameters, sketch::Datum};
    use multicad_model::Compiler;
    use multicad_precision::PortableMath as _;

    let assert_near = |actual: f64, expected: f64| {
        assert!((actual - expected).abs() < 0.02, "{actual} != {expected}");
    };
    for angle in [0_f64, 30.] {
        let (sine, cosine) = angle.to_radians().portable_sin_cos();
        let rotate = |[x, y]: [f64; 2]| [cosine * x - sine * y, sine * x + cosine * y];
        let unrotate = |[x, y]: [f64; 2]| [cosine * x + sine * y, -sine * x + cosine * y];
        let (mut session, level, mut wall) = stair_wall_fixture();
        wall.wall.path = [[0., 0.], [8000., 0.]]
            .map(|point| rotate(point).map(model::length))
            .to_vec();
        let actor = || Actor::local(Channel::Ui);
        let update = model::prepare_wall_change(
            &session,
            session.revision(),
            actor(),
            &[],
            &model::WallChange::Edit {
                feature: wall.feature,
                wall: &wall.wall,
            },
        )
        .unwrap();
        session.commit(update.prepared).unwrap();
        let mut return_wall = model::WallRequest::new("Return wall", wall.wall.clone());
        return_wall.wall.path = [[6000., 100.], [6000., 5000.]]
            .map(|point| rotate(point).map(model::length))
            .to_vec();
        let addition = model::prepare_wall_change(
            &session,
            session.revision(),
            actor(),
            &[],
            &model::WallChange::Create(&return_wall),
        )
        .unwrap();
        session.commit(addition.prepared).unwrap();

        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1360., 960.));
        h.click_label("Architecture");
        h.click_label("3D");
        h.click_label("Stairs");
        h.click_label("Quarter turn left");
        let target = rotate([3450., 1900.]).map(|value| value as f32);
        h.app.current_mut().sketch.camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [target[0], target[1], 0.],
            scale: 0.075,
            perspective: false,
        };
        h.frame(vec![]);
        let screen = |h: &Harness, point| {
            let sketch = &h.app.current().sketch;
            let rect = sketch.viewport_rect.unwrap();
            let [x, y] = rotate(point).map(|value| value as f32);
            let pixel = sketch.camera.project([x, y, 0.], rect);
            let pos = egui::pos2(pixel[0], pixel[1]);
            assert!(rect.contains(pos));
            pos
        };
        let hover = |h: &mut Harness, point, modifiers, snapped| {
            let out = h.render(vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(screen(h, point)),
            ]);
            let sketch = &h.app.current().sketch;
            let rect = sketch.viewport_rect.unwrap();
            let world = |pixel| {
                sketch
                    .camera
                    .on_plane(pixel, rect, Datum::Xy.frame())
                    .unwrap()
            };
            let mut first_riser = None;
            let mut wall_guides = 0;
            let mut corner_label = false;
            for entry in &out.shapes {
                match &entry.shape {
                    egui::Shape::LineSegment { stroke, .. }
                        if stroke.color == egui::Color32::LIGHT_BLUE && stroke.width == 3. =>
                    {
                        wall_guides += 1;
                    }
                    egui::Shape::Text(text) if text.galley.text() == "Wall corner" => {
                        corner_label = true;
                    }
                    egui::Shape::Path(path) if path.points.len() == 5 => {
                        let [a, b, _, d] = std::array::from_fn(|i| world(path.points[i]));
                        if ((b[0] - a[0]).portable_hypot(b[1] - a[1]) - 2890.).abs() < 0.02 {
                            first_riser = Some(std::array::from_fn(|i| (a[i] + d[i]) * 0.5));
                        }
                    }
                    _ => {}
                }
            }
            assert_eq!(
                corner_label, snapped,
                "wall corner label at {angle} degrees"
            );
            assert_eq!(wall_guides, if snapped { 2 } else { 0 });
            out.drop_without_applying_deltas();
            unrotate(first_riser.expect("the first flight and landing in the viewport"))
        };
        if angle == 0. {
            let [x, y] = hover(&mut h, [1500., 640.], egui::Modifiers::NONE, false);
            assert_near(x, 1500.);
            assert_near(y, 600.);
            let [x, y] = hover(&mut h, [2973., 643.], egui::Modifiers::SHIFT, false);
            assert_near(x, 2973.);
            assert_near(y, 643.);
        }
        let raw = [2970., 640.];
        let [x, y] = hover(&mut h, raw, egui::Modifiers::NONE, true);
        assert_near(x, 3010.);
        assert_near(y, 600.);
        let pos = screen(&h, raw);
        h.click_at(pos);
        assert!(
            h.texts()
                .iter()
                .any(|text| text.contains("Click to confirm the wall corner"))
        );
        assert_eq!(h.revision(), 0);
        let confirm = screen(&h, [3970., 900.]);
        h.click_at(confirm);
        h.until("a native stair preview ready to apply", |app| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
        });
        h.click_label("Apply");
        h.until("the corner stair is applied", |app| {
            app.current().session.revision() == 1
        });
        let document = h.app.current().session.document();
        let feature = document
            .entities()
            .find(|entity| {
                matches!(&entity.data, EntityData::Feature { definition, .. }
                    if definition.type_id == model::STAIR_TYPE)
            })
            .unwrap()
            .id;
        let stair = model::read_stair(document, feature).unwrap();
        assert_eq!(stair.level, level);
        assert_near(stair.direction_deg, angle);
        let resolved =
            model::resolve_stair(document, &parameters::evaluate(document).unwrap(), &stair)
                .unwrap();
        let points: Vec<_> = resolved
            .pieces
            .iter()
            .flat_map(|piece| piece.plan_corners().map(unrotate))
            .collect();
        assert_near(
            points
                .iter()
                .map(|p| p[0])
                .fold(f64::NEG_INFINITY, f64::max),
            5900.,
        );
        assert_near(
            points.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min),
            100.,
        );
        let compiled = Compiler::default().compile(document, h.revision()).unwrap();
        assert_eq!(compiled.snapshot().shapes[&feature].solid_count, 1);
    }
}

#[test]
fn enter_confirms_visible_half_turn_stair_heading_and_keeps_a_blocked_draft_editable() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{model, sketch::Datum};
    use multicad_model::Compiler;
    use multicad_precision::PortableMath as _;

    let (session, level, _) = stair_wall_fixture();
    let source = session.document();
    let start = [1500., 2000.];
    let open = || {
        let mut h = Harness::new(source.clone());
        h.click_label("Architecture");
        h.click_label("3D");
        assert!(h.app.current().sketch.architecture_recall().plan);
        h.click_label("Stairs");
        h.app.current_mut().sketch.camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [3600., 2200., 0.],
            scale: 0.075,
            perspective: false,
        };
        h.frame(vec![]);
        h
    };
    let screen = |h: &Harness, [x, y]: [f32; 2]| {
        let sketch = &h.app.current().sketch;
        let rect = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project([x, y, 0.], rect);
        let pos = egui::pos2(x, y);
        assert!(rect.contains(pos), "stair pointer {pos:?} outside {rect:?}");
        pos
    };
    let click = |h: &mut Harness, point| h.click_at(screen(h, point));
    let hover = |h: &mut Harness, point| h.frame(vec![egui::Event::PointerMoved(screen(h, point))]);
    let half_tile = |h: &mut Harness| {
        let out = h.render(vec![]);
        let result = out
            .platform_output
            .accesskit_update
            .as_ref()
            .and_then(|tree| {
                tree.nodes.iter().find_map(|(_, node)| {
                    if node.role() != egui::accesskit::Role::Button
                        || node.label() != Some("Half turn right")
                    {
                        return None;
                    }
                    let bounds = node.bounds()?;
                    Some((
                        egui::pos2(
                            ((bounds.x0 + bounds.x1) * 0.5) as f32,
                            ((bounds.y0 + bounds.y1) * 0.5) as f32,
                        ),
                        node.toggled(),
                    ))
                })
            });
        out.drop_without_applying_deltas();
        result.expect("the Half turn right choice in the stair inspector")
    };
    let pick_start = |h: &mut Harness| {
        let mut tile = half_tile(h);
        for _ in 0..8 {
            if (270. ..=585.).contains(&tile.0.y) {
                h.click_at(tile.0);
                tile = half_tile(h);
                if tile.1 == Some(egui::accesskit::Toggled::True) {
                    break;
                }
            }
            h.frame(vec![
                egui::Event::PointerMoved(egui::pos2(tile.0.x, 450.)),
                egui::Event::MouseWheel {
                    phase: egui::TouchPhase::Move,
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0., if tile.0.y < 270. { 130. } else { -130. }),
                    modifiers: egui::Modifiers::NONE,
                },
            ]);
            for _ in 0..8 {
                h.frame(vec![]);
            }
            tile = half_tile(h);
        }
        assert_eq!(
            tile.1,
            Some(egui::accesskit::Toggled::True),
            "Half turn right must be selected at {:?}",
            tile.0
        );
        click(h, start);
        assert!(
            h.texts()
                .iter()
                .any(|text| text.contains("Click to set the walking direction"))
        );
        assert_eq!(h.revision(), 0);
    };
    let painted_heading = |h: &mut Harness| {
        let camera = h.app.current().sketch.camera;
        let rect = h.app.current().sketch.viewport_rect.unwrap();
        let out = h.render(vec![]);
        let mut lengths = vec![];
        let heading = out.shapes.iter().find_map(|entry| {
            let egui::Shape::Path(path) = &entry.shape else {
                return None;
            };
            if path.points.len() != 5 || path.points.first() != path.points.last() {
                return None;
            }
            let [a, b] = [path.points[0], path.points[1]]
                .map(|p| camera.on_plane(p, rect, Datum::Xy.frame()).unwrap());
            let delta = [b[0] - a[0], b[1] - a[1]];
            let length = delta[0].portable_hypot(delta[1]);
            lengths.push(length);
            // The first flight includes the 1000 mm landing. Its edge is
            // seven 270 mm treads plus that landing, distinct from both other pieces.
            ((length - 2890.).abs() < 0.02).then(|| delta[1].portable_atan2(delta[0]).to_degrees())
        });
        out.drop_without_applying_deltas();
        heading.unwrap_or_else(|| {
            panic!("the painted first flight of the half-turn stair among {lengths:?}")
        })
    };
    let verify = |h: &mut Harness, expected: f64| {
        h.until("the applied half-turn stair", |app| {
            app.current().session.revision() == 1
        });
        assert!(!h.modeling());
        let document = h.app.current().session.document();
        let stairs: Vec<_> = document
            .entities()
            .filter(|entity| {
                matches!(&entity.data, EntityData::Feature { definition, .. }
                if definition.type_id == model::STAIR_TYPE)
            })
            .collect();
        assert_eq!(stairs.len(), 1);
        let feature = stairs[0].id;
        let stair = model::read_stair(document, feature).unwrap();
        assert_eq!(stair.level, level);
        assert_eq!(
            stair.form,
            model::StairForm::HalfTurn {
                turn: model::Turn::Right
            }
        );
        assert_eq!(
            stair.start,
            start.map(|value| model::length(f64::from(value)))
        );
        assert!(
            (stair.direction_deg - expected).abs() < 0.02,
            "{} instead of {expected}",
            stair.direction_deg
        );
        let compiled = Compiler::default().compile(document, h.revision()).unwrap();
        let snapshot = compiled.snapshot();
        assert_eq!(snapshot.bodies[&stair.output.body], feature);
        let solid = &snapshot.shapes[&feature];
        assert_eq!(solid.solid_count, 1);
        // Both flights plus the two landing halves, less the toe below grade.
        let expected = 1000. * (4320. * (150. + 187.5 / 2.) + (2000. - 270.) * 150. - 216. * 75.);
        assert!((solid.volume_mm3 - expected).abs() < 0.02);
    };

    let mut h = open();
    h.key(egui::Key::Enter);
    assert!(h.modeling());
    assert_eq!(h.app.current().session.document(), source);
    assert!(
        h.texts()
            .iter()
            .any(|text| text.contains("Click to place the first riser"))
    );
    pick_start(&mut h);
    let shown = painted_heading(&mut h);
    assert!(shown.abs() < 0.02);
    h.click_label("Measure");
    assert!(h.app.current().sketch.measurement.active());
    hover(&mut h, start);
    h.key(egui::Key::Enter);
    assert!(h.app.current().sketch.measurement.active());
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), source);
    h.click_label("Measure");
    assert!(!h.app.current().sketch.measurement.active());
    assert!(h.modeling());
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), source);
    assert!(
        h.texts()
            .iter()
            .any(|text| text.contains("Click to set the walking direction"))
    );
    hover(&mut h, start);
    h.key(egui::Key::Enter);
    verify(&mut h, shown);

    let mut h = open();
    pick_start(&mut h);
    hover(&mut h, [1500., 600.]);
    h.key(egui::Key::Enter);
    assert!(h.modeling());
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), source);
    assert!(
        h.texts()
            .iter()
            .any(|text| text.contains("Stair footprint overlaps a wall"))
    );

    hover(&mut h, [1500., 2900.]);
    assert!((painted_heading(&mut h) - 90.).abs() < 0.02);
    let northeast = screen(&h, [2400., 2900.]);
    let enter = |pressed, modifiers| egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    };
    h.frame(vec![
        egui::Event::PointerMoved(northeast),
        enter(true, egui::Modifiers::NONE),
    ]);
    h.frame(vec![enter(false, egui::Modifiers::NONE)]);
    verify(&mut h, 45.);

    let mut h = open();
    pick_start(&mut h);
    let free_heading = screen(&h, [2500., 2500.]);
    h.frame(vec![
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::PointerMoved(free_heading),
    ]);
    let shown = painted_heading(&mut h);
    assert!((shown - 500_f64.portable_atan2(1000.).to_degrees()).abs() < 0.02);
    h.frame(vec![enter(true, egui::Modifiers::SHIFT)]);
    h.frame(vec![
        enter(false, egui::Modifiers::SHIFT),
        egui::Event::ModifiersChanged(egui::Modifiers::NONE),
    ]);
    verify(&mut h, shown);

    let mut h = open();
    pick_start(&mut h);
    hover(&mut h, [1500., 2900.]);
    let shown = painted_heading(&mut h);
    assert!((shown - 90.).abs() < 0.02);
    click(&mut h, [1500., 2900.]);
    h.until("the second-click stair preview", |app| {
        let project = app.current();
        project
            .sketch
            .model_can_apply(&project.session, &project.resources)
    });
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    verify(&mut h, shown);
}

#[test]
fn new_levels_offer_only_the_closed_exterior_and_commit_it_with_the_stair() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{
        model,
        project_file::{self, FileLimits, ProjectFile},
    };
    use multicad_model::Compiler;

    let (mut session, ground, wall) = stair_wall_fixture();
    let actor = || Actor::local(Channel::Ui);
    for (name, points, closed) in [
        ("East wall", vec![[8000., 0.], [8000., 8000.]], false),
        ("North wall", vec![[8000., 8000.], [0., 8000.]], false),
        ("West wall", vec![[0., 8000.], [0., 0.]], false),
        ("Partition", vec![[5000., 0.], [5000., 8000.]], false),
        (
            "Interior enclosure",
            vec![
                [6000., 1000.],
                [7000., 1000.],
                [7000., 2000.],
                [6000., 2000.],
            ],
            true,
        ),
    ] {
        let mut request = model::WallRequest::new(name, wall.wall.clone());
        request.wall.path = points
            .into_iter()
            .map(|point| point.map(model::length))
            .collect();
        request.wall.closed = closed;
        let addition = model::prepare_wall_change(
            &session,
            session.revision(),
            actor(),
            &[],
            &model::WallChange::Create(&request),
        )
        .unwrap();
        session.commit(addition.prepared).unwrap();
    }

    let offer = "Copy exterior walls from Ground";
    for (stairs, existing, accept) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (false, false, true),
    ] {
        let mut draft = Session::new(session.document().clone()).unwrap();
        let existing_level = existing.then(|| {
            let (id, prepared) = model::prepare_level(
                &draft,
                draft.revision(),
                actor(),
                "Existing upper",
                &model::LevelDefinition {
                    elevation: model::length(3000.),
                    height: model::length(3000.),
                    slab_thickness: model::length(200.),
                },
            )
            .unwrap();
            draft.commit(prepared).unwrap();
            id
        });
        let before = draft.document().clone();
        let mut h = Harness::new(before.clone());
        h.click_label("Architecture");
        h.click_label("3D");
        if stairs {
            h.click_label("Stairs");
            h.app.current_mut().sketch.camera = Camera {
                roll: 0.,
                yaw: Camera::PLAN_YAW,
                pitch: std::f32::consts::FRAC_PI_2,
                target: [3000., 3000., 0.],
                scale: 0.075,
                perspective: false,
            };
            h.frame(vec![]);
        } else {
            h.click_label("Add Level");
            h.type_into_field("Elevation", "3000 mm");
        }
        assert_eq!(h.texts().iter().any(|label| label == offer), !existing);
        if accept {
            h.click_label(offer);
        }
        if stairs {
            for point in [[2000., 1500., 0.], [2000., 2500., 0.]] {
                let sketch = &h.app.current().sketch;
                let [x, y, _] = sketch.camera.project(point, sketch.viewport_rect.unwrap());
                h.click_at(egui::pos2(x, y));
            }
        }
        h.until("a native preview of the level transaction", |app| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
        });
        assert_eq!(h.app.current().session.document(), &before);
        h.click_label("Apply");
        h.until("one applied level transaction", |app| {
            app.current().session.revision() == 1
        });
        let committed = h.app.current().session.document();
        assert_eq!(model::levels(committed).count(), 2);
        let upper = model::levels(committed)
            .find(|level| level.id != ground)
            .unwrap()
            .id;
        assert!(existing_level.is_none_or(|id| id == upper));
        if stairs {
            let step = committed
                .entities()
                .find(|entity| {
                    matches!(&entity.data, EntityData::Feature { definition, .. }
                    if definition.type_id == model::STAIR_TYPE)
                })
                .unwrap();
            let stair = model::read_stair(committed, step.id).unwrap();
            assert_eq!(stair.level, ground);
            assert_eq!(stair.to_level, Some(upper));
        }
        let copies: Vec<_> = model::walls(committed)
            .filter_map(|entity| {
                let wall = model::read_wall(committed, entity.id).unwrap();
                (wall.level == Some(upper)).then_some((entity.id, wall))
            })
            .collect();
        assert_eq!(copies.len(), if accept { 4 } else { 0 });
        assert_eq!(model::walls(committed).count(), 6 + copies.len());
        if accept {
            let mut saved = Vec::new();
            project_file::write(
                &ProjectFile::new(committed.clone()).unwrap(),
                &mut saved,
                FileLimits::default(),
            )
            .unwrap();
            let reopened = project_file::read(
                &mut std::io::Cursor::new(saved),
                FileLimits::default(),
                &project_file::supported_capabilities(),
            )
            .unwrap()
            .project
            .document;
            assert_eq!(&reopened, committed);
            let compiled = Compiler::default().compile(&reopened, 0).unwrap();
            for (id, copy) in copies {
                let part = committed.get(copy.output.body).unwrap();
                assert!(!["Partition", "Interior enclosure"].contains(&part.name.as_str()));
                let original = model::walls(&before)
                    .find_map(|wall| {
                        let source = model::read_wall(&before, wall.id).unwrap();
                        (before.get(source.output.body).unwrap().name == part.name)
                            .then_some(source)
                    })
                    .unwrap();
                assert_ne!(original.output, copy.output);
                assert_eq!(original.path, copy.path);
                assert_eq!(original.wall_type, copy.wall_type);
                let shape = &compiled.snapshot().shapes[&id];
                assert_eq!(shape.solid_count, 1);
                assert!((shape.bounds.min[2] - 3000.).abs() < 1e-6);
            }
        }
        h.app.current_mut().session.undo(1, actor()).unwrap();
        assert_eq!(h.app.current().session.document(), &before);
    }
}

#[test]
fn applying_stairs_uses_the_next_floor_or_override_and_reopens_the_link() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::{
        model,
        project_file::{self, FileLimits, ProjectFile},
    };
    use multicad_model::Compiler;
    use std::fs::File;

    let add_level = |session: &mut Session, name, elevation, height| {
        let (id, prepared) = model::prepare_level(
            session,
            session.revision(),
            Actor::local(Channel::Ui),
            name,
            &model::LevelDefinition {
                elevation: model::length(elevation),
                height: model::length(height),
                slab_thickness: model::length(200.),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        id
    };

    for (existing, override_next, elevation) in [
        (false, false, 3600.),
        (true, false, 2200.),
        (true, true, 3600.),
    ] {
        let mut session =
            Session::new(Document::new("Stair destination fixture").unwrap()).unwrap();
        let base = add_level(&mut session, "Base", 500., 3100.);
        let upper = existing.then(|| {
            let next = add_level(&mut session, "Mezzanine", 2200., 2500.);
            let higher = add_level(&mut session, "Top floor", 3600., 2700.);
            if override_next { higher } else { next }
        });
        let before = session.document().clone();
        let mut h = Harness::new(before.clone());
        h.click_label("Architecture");
        h.click_label("3D");
        h.click_label("Base · 500 mm");
        assert_eq!(
            h.app.current().sketch.architecture_recall().level,
            Some(base)
        );
        h.click_label("Stairs");
        h.app.current_mut().sketch.camera = Camera {
            roll: 0.,
            yaw: Camera::PLAN_YAW,
            pitch: std::f32::consts::FRAC_PI_2,
            target: [3000., 2200., 500.],
            scale: 0.075,
            perspective: false,
        };
        h.frame(vec![]);
        let automatic = if existing {
            "Next floor: Mezzanine"
        } else {
            "Create next floor"
        };
        assert!(h.texts().iter().any(|label| label == automatic));
        if override_next {
            h.click_label(automatic);
            h.click_label("Top floor");
            assert!(h.texts().iter().any(|label| label == "Top floor"));
        }
        let rise = format!("Rise {:.0} mm", elevation - 500.);
        assert!(h.texts().iter().any(|label| label == &rise));
        for point in [[1500., 1800., 500.], [2500., 1800., 500.]] {
            let sketch = &h.app.current().sketch;
            let rect = sketch.viewport_rect.unwrap();
            let [x, y, _] = sketch.camera.project(point, rect);
            let pointer = egui::pos2(x, y);
            assert!(rect.contains(pointer));
            h.click_at(pointer);
        }
        h.until(
            "an applicable stair preview with the destination level",
            |app| {
                let project = app.current();
                project
                    .sketch
                    .model_can_apply(&project.session, &project.resources)
            },
        );
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), &before);
        h.click_label("Apply");
        h.until("one stair placement transaction", |app| {
            app.current().session.revision() == 1
        });
        let committed = h.app.current().session.document().clone();
        let step = committed
            .entities()
            .find(|entity| {
                matches!(&entity.data, EntityData::Feature { definition, .. }
                if definition.type_id == model::STAIR_TYPE)
            })
            .expect("the committed stair feature");
        let stair = model::read_stair(&committed, step.id).unwrap();
        let destination = stair
            .to_level
            .expect("the committed stair's destination level");
        assert_eq!(stair.level, base);
        assert!(stair.automatic_stairwell);
        assert!(
            step.references()
                .iter()
                .any(|link| link.target == destination && link.role == "to_level")
        );
        assert_eq!(
            model::levels(&committed).count(),
            if existing { 3 } else { 2 }
        );
        if let Some(upper) = upper {
            assert_eq!(destination, upper);
            assert_eq!(committed.get(upper), before.get(upper));
        } else {
            assert!(before.get(destination).is_none());
        }
        let resolved = model::resolve_level(
            &committed,
            h.app.current().session.parameters(),
            destination,
        )
        .unwrap();
        assert_eq!(resolved.elevation_mm, elevation);
        let label = format!(
            "{} · {elevation:.0} mm",
            committed.get(destination).unwrap().name
        );
        h.click_label(&label);
        assert_eq!(
            h.app.current().sketch.architecture_recall().level,
            Some(destination)
        );
        assert_eq!(h.app.current().sketch.camera.target[2], elevation as f32);
        assert_eq!(h.revision(), 1);

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("stairs.tcd");
        project_file::write(
            &ProjectFile::new(committed.clone()).unwrap(),
            &mut File::create(&path).unwrap(),
            FileLimits::default(),
        )
        .unwrap();
        let reopened = project_file::read(
            &mut File::open(&path).unwrap(),
            FileLimits::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap()
        .project;
        let mut loaded = Harness::new(reopened.document);
        let document = loaded.app.current().session.document();
        assert_eq!(document, &committed);
        assert_eq!(model::read_stair(document, step.id).unwrap(), stair);
        let result = Compiler::default()
            .compile(document, loaded.revision())
            .unwrap();
        let native = result.snapshot();
        let solid = &native.shapes[&step.id];
        assert_eq!(native.bodies[&stair.output.body], step.id);
        assert_eq!(solid.solid_count, 1);
        assert!((solid.bounds.min[2] - 500.).abs() < 1e-6);
        assert!((solid.bounds.max[2] - elevation).abs() < 1e-6);
        loaded.click_label("Architecture");
        loaded.click_label("3D");
        loaded.click_label(&label);
        assert_eq!(
            loaded.app.current().sketch.architecture_recall().level,
            Some(destination)
        );

        if !existing {
            h.app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
            let after_undo = h.app.current().session.document();
            assert_eq!(after_undo, &before);
            assert!(after_undo.get(step.id).is_none() && after_undo.get(destination).is_none());
            assert!(after_undo.get(base).is_some());

            h.app.invoke(Command::Redo, &[], Channel::Ui).unwrap();
            assert_eq!(h.app.current().session.document(), &committed);
        }
    }
}

#[test]
fn saved_architecture_views_restore_known_world_and_missing_levels_without_changing_source() {
    use crate::{architecture_view::Recall, recent_projects::RecentView};
    let (session, levels, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    for level in [Some(levels[1]), None, Some(EntityId::new())] {
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.current_mut()
            .sketch
            .restore_architecture_view(Recall { plan: true, level });
        app.tab = app
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
            .unwrap();
        app.current_mut().architecture_category = Some(Category::Electrical);
        app.remember_current_view();
        let saved = app.current().view.clone();
        assert_eq!(saved.architecture, Some(Recall { plan: true, level }));
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.current_mut().view = saved;
        app.restore_current_view();
        let ctx = context(1.);
        paint(&mut app, &ctx, egui::vec2(1360., 860.), vec![]);
        assert_eq!(
            app.current().sketch.architecture_recall(),
            Recall { plan: true, level }
        );
        assert_eq!(
            app.active_architecture_category(),
            Some(Category::Electrical)
        );
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.current_mut().view = RecentView {
        mode: Mode::Model,
        workspace: "Architecture".into(),
        ..Default::default()
    };
    app.restore_current_view();
    paint(&mut app, &context(1.), egui::vec2(1360., 860.), vec![]);
    assert_eq!(
        app.current().sketch.architecture_recall(),
        Recall {
            plan: false,
            level: Some(levels[0])
        }
    );
    assert_eq!(app.current().session.document(), &source);
}

#[test]
fn architecture_plan_and_level_buttons_are_source_neutral_at_compact_and_native_scales() {
    let selection_control = |output: &egui::FullOutput, value: Option<&str>| {
        output
            .platform_output
            .accesskit_update
            .as_ref()
            .expect("accessible native controls")
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::ComboBox
                    && node.value().is_some_and(|current| {
                        current.starts_with("Selection · ")
                            && value.is_none_or(|value| current == value)
                    }))
                .then(|| node.bounds())
                .flatten()
            })
            .map(|r| egui::pos2(((r.x0 + r.x1) * 0.5) as f32, ((r.y0 + r.y1) * 0.5) as f32))
    };
    let vertices = "Selection · Vertices (points)";
    let shows_plan_objects = |output: &egui::FullOutput| {
        output.shapes.iter().any(|entry| {
            matches!(&entry.shape, egui::Shape::Text(text)
                if text.galley.text() == "Selection · Plan objects"
                    && entry.clip_rect.contains_rect(text.visual_bounding_rect()))
        })
    };
    for (size, density) in [
        (egui::vec2(1100., 700.), 1.),
        (egui::vec2(1360., 860.), 1.),
        (egui::vec2(1360., 860.), 2.),
    ] {
        let (session, levels, bodies, _) = crate::architecture_view::tests::building();
        let mut app = app();
        *app.current_mut() = Project::new(session.document().clone()).unwrap();
        app.tab = app
            .registry
            .workspace(Mode::Model)
            .tabs
            .iter()
            .position(|tab| tab.title == "Architecture")
            .unwrap();
        let ctx = context(density);
        let before = app.current().session.document().clone();
        app.set_scene_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.current().scene.is_current(
            app.current().session.document().id(),
            app.current().session.revision(),
        ) {
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
            assert!(
                std::time::Instant::now() < deadline,
                "native level scene timed out"
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for _ in 0..3 {
            paint(&mut app, &ctx, size, vec![]);
        }
        let mut out = paint(&mut app, &ctx, size, vec![]);
        let auto = selection_control(&out, Some("Selection · Auto")).expect("3D selection menu");
        out = click(&mut app, &ctx, size, auto);
        let points = bounds(&out, "Vertices (points)").center();
        out = click(&mut app, &ctx, size, points);
        assert!(selection_control(&out, Some(vertices)).is_some());
        for _ in 0..3 {
            let position = bounds(&out, "3D").center();
            out = click(&mut app, &ctx, size, position);
            assert!(app.current().sketch.architecture_recall().plan);
            assert!(shows_plan_objects(&out));
            assert!(selection_control(&out, None).is_none());
            for option in [
                "Auto",
                "Vertices (points)",
                "Edges",
                "Faces (surfaces)",
                "Parts (whole bodies)",
            ] {
                assert!(
                    control_bounds(&out, option).is_none(),
                    "Plan shows {option}"
                );
            }
            let position = bounds(&out, "Upper · 3000 mm").center();
            out = click(&mut app, &ctx, size, position);
            assert_eq!(
                app.current().sketch.architecture_recall().level,
                Some(levels[1])
            );
            assert_eq!(app.current().sketch.camera.target[2], 3000.);
            assert!(!app.current().sketch.camera.perspective);
            out = click(
                &mut app,
                &ctx,
                size,
                bounds(&out, "Floor slab · Upper floor").center(),
            );
            assert_eq!(app.current().sketch.selected_solid(), Some(bodies[1]));
            let position = bounds(&out, "2D").center();
            out = click(&mut app, &ctx, size, position);
            assert!(!app.current().sketch.architecture_recall().plan);
            assert!(selection_control(&out, Some(vertices)).is_some());
            assert!(!shows_plan_objects(&out));
            assert_eq!(
                app.current().sketch.architecture_recall().level,
                Some(levels[1])
            );
            assert_eq!(app.current().sketch.selected_solid(), Some(bodies[1]));
        }
        for label in [
            "Relative level options",
            "Create level above",
            "Create level below",
        ] {
            assert!(
                control_bounds(&out, label).is_none(),
                "the Levels sidebar still exposes {label}",
            );
        }
        let add = bounds(&out, "Add Level").center();
        assert!(add.x < 225.);
        out = click(&mut app, &ctx, size, add);
        for label in ["Pick wall top", "Pick wall base"] {
            assert!(bounds(&out, label).is_positive());
        }
        assert!(out.shapes.iter().any(|entry| matches!(&entry.shape,
            egui::Shape::Text(text) if text.galley.text() == "Elevation"
        )));
        let cancel = bounds(&out, "Cancel").center();
        click(&mut app, &ctx, size, cancel).drop_without_applying_deltas();
        assert_eq!(app.current().session.document(), &before);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[test]
fn plan_reference_toggles_draw_other_floors_without_making_them_pickable() {
    use super::ui_harness::Harness;
    use crate::{camera::Camera, viewport::PlanReferenceSide};
    use multicad_core::{model, sketch::Datum};

    let mut session = Session::new(Document::new("Three plan levels").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let mut parts = Vec::new();
    for (name, elevation, x) in [
        ("Lower", 0., -600.),
        ("Main", 3000., 0.),
        ("Upper", 6000., 600.),
    ] {
        let (level, prepared) = model::prepare_level(
            &session,
            session.revision(),
            actor(),
            name,
            &model::LevelDefinition {
                elevation: model::length(elevation),
                height: model::length(3000.),
                slab_thickness: model::length(200.),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        let body = EntityId::new();
        let prepared = model::prepare_slab(
            &session,
            session.revision(),
            actor(),
            &format!("{name} slab"),
            &model::SlabDefinition {
                room_walls: vec![],
                pedestal: None,
                output: model::BodyOutput { body },
                level,
                kind: model::SlabKind::Slab,
                outline: [[x, 0.], [x + 1400., 0.], [x + 1400., 900.], [x, 900.]]
                    .map(|point| point.map(model::length))
                    .into(),
                thickness: None,
                holes: vec![],
            },
            None,
        )
        .unwrap();
        session.commit(prepared.prepared).unwrap();
        parts.push(body);
    }

    let before = session.document().clone();
    let mut h = Harness::new(before.clone());
    h.click_label("Architecture");
    h.click_label("3D");
    h.click_label("Main · 3000 mm");
    h.app.current_mut().sketch.camera = Camera {
        roll: 0.,
        yaw: Camera::PLAN_YAW,
        pitch: std::f32::consts::FRAC_PI_2,
        target: [700., 450., 3000.],
        scale: 0.18,
        perspective: false,
    };
    h.frame(vec![]);
    let camera = h.app.current().sketch.camera;
    let references = |h: &mut Harness, side: PlanReferenceSide| {
        let view = &h.app.current().sketch;
        let rect = view.viewport_rect.unwrap();
        let z = f64::from(view.camera.target[2]);
        let camera = view.camera;
        let mut frame = Datum::Xy.frame();
        frame.origin[2] = z;
        let out = h.render(vec![]);
        let segments: Vec<_> = out
            .shapes
            .iter()
            .filter_map(|entry| match entry.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == side.color() => {
                    Some(points.map(|point| camera.on_plane(point, rect, frame).unwrap()))
                }
                _ => None,
            })
            .collect();
        out.drop_without_applying_deltas();
        segments
    };
    use PlanReferenceSide::{Above, Below};
    assert!(references(&mut h, Above).is_empty());
    assert!(references(&mut h, Below).is_empty());
    h.click_label("Levels above");
    let above = references(&mut h, Above);
    assert!(above.len() > 10);
    assert!(
        above
            .iter()
            .flatten()
            .all(|p| p[0] >= 599.98 && p[0] <= 2000.02)
    );
    assert!(above.iter().any(|line| line[0][0] > 1700.));
    assert!(references(&mut h, Below).is_empty());
    h.click_label("Levels below");
    let below = references(&mut h, Below);
    assert!(below.len() > 10);
    assert!(
        below
            .iter()
            .flatten()
            .all(|p| p[0] >= -600.02 && p[0] <= 800.02)
    );
    assert!(below.iter().any(|line| line[0][0] < -500.));
    for (lines, dash_limit) in [(&above, 7.01), (&below, 3.01)] {
        assert!(lines.iter().all(|[a, b]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt() * f64::from(camera.scale)
                <= dash_limit
        }));
    }
    assert_eq!(h.app.current().sketch.camera.target, camera.target);
    assert_eq!(h.app.current().sketch.camera.scale, camera.scale);
    let click = |h: &mut Harness, point| {
        let view = &h.app.current().sketch;
        let p = view.camera.project(point, view.viewport_rect.unwrap());
        h.click_at(egui::pos2(p[0], p[1]));
    };
    click(&mut h, [1800., 450., 3000.]);
    assert_eq!(h.app.current().sketch.selected_solid(), None);
    click(&mut h, [700., 450., 3000.]);
    assert_eq!(h.app.current().sketch.selected_solid(), Some(parts[1]));
    h.click_label("Levels above");
    assert!(references(&mut h, Above).is_empty());
    assert_eq!(references(&mut h, Below), below);

    h.click_label("Upper · 6000 mm");
    let all_below = references(&mut h, Below);
    assert!(all_below.iter().any(|line| line[0][0] < -500.));
    assert!(all_below.iter().any(|line| line[0][0] > 1000.));
    assert!(references(&mut h, Above).is_empty());
    h.click_label("Levels below");
    assert!(references(&mut h, Below).is_empty());
    h.click_label("Levels above");
    assert!(references(&mut h, Above).is_empty());
    h.click_label("2D");
    assert!(
        !h.texts()
            .iter()
            .any(|text| text == "Levels above" || text == "Levels below")
    );
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), &before);
}

#[test]
fn architecture_elevation_outline_locates_grade_independently_of_the_floors() {
    use super::ui_harness::Harness;
    use multicad_core::model;
    let mut session = Session::new(Document::new("Site and floors").unwrap()).unwrap();
    for (name, z) in [("Cellar", -2000.), ("Entrance", 1000.)] {
        let (_, action) = model::prepare_level(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            name,
            &model::LevelDefinition {
                elevation: model::length(z),
                height: model::length(2700.),
                slab_thickness: model::length(300.),
            },
        )
        .unwrap();
        session.commit(action).unwrap();
    }
    for grade in [None, Some(0.), Some(1000.), Some(-2500.)] {
        if let Some(elevation_mm) = grade {
            let action = model::prepare_ground(
                &session,
                session.revision(),
                Actor::local(Channel::Ui),
                Some(&model::GroundDefinition {
                    elevation_mm,
                    ..Default::default()
                }),
            )
            .unwrap();
            session.commit(action).unwrap();
        }
        let mut h = Harness::with_size(session.document().clone(), egui::vec2(1024., 600.));
        h.click_label("Architecture");
        h.frame(vec![]);
        let out = h.render(vec![]);
        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let mut ticks = vec![];
        let mut ground = None;
        let mut labels = vec![];
        for entry in &out.shapes {
            match &entry.shape {
                egui::Shape::LineSegment { points: [a, b], .. }
                    if a.y == b.y && viewport.contains(*a) =>
                {
                    if (a.x - viewport.left() - 23.).abs() < 1. && (b.x - a.x - 8.).abs() < 0.1 {
                        ticks.push(a.y);
                    }
                    if (a.x - viewport.left() - 20.).abs() < 1. && (b.x - a.x - 13.).abs() < 0.1 {
                        ground = Some(a.y);
                    }
                }
                egui::Shape::Text(t)
                    if viewport.contains(t.pos)
                        && t.pos.x < viewport.left() + 140.
                        && t.pos.y > viewport.top() + 58. =>
                {
                    labels.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
                }
                _ => {}
            }
        }
        ticks.sort_by(f32::total_cmp);
        assert_eq!(ticks.len(), 4);
        assert_eq!(
            labels.iter().any(|(t, _)| t == "Site ground"),
            grade.is_some()
        );
        if let Some(z) = grade {
            let expected = ticks[0] + (ticks[2] - ticks[0]) * (1000. - z) as f32 / 3000.;
            assert!((ground.unwrap() - expected).abs() < 0.2);
            let name = labels.iter().find(|(t, _)| t == "Site ground").unwrap().1;
            assert!(labels.iter().any(|(t, r)| t == &format!("{z} mm")
                && (r.center().y - name.center().y - 13.).abs() < 2.));
            for (text, rect) in &labels {
                if text != "Site ground" {
                    assert!(!rect.shrink(1.).intersects(name.shrink(1.)), "{labels:?}");
                }
            }
        } else {
            assert!(ground.is_none());
        }
    }
}

#[test]
fn architecture_elevation_outline_uses_real_spacing_and_tracks_the_active_level() {
    use super::ui_harness::Harness;
    use multicad_core::model;

    let definition = |z, thickness| model::LevelDefinition {
        elevation: model::length(z),
        height: model::length(2800.),
        slab_thickness: model::length(thickness),
    };
    let actor = || Actor::local(Channel::Ui);
    let mut session =
        Session::new(Document::new("Architecture elevation outline").unwrap()).unwrap();
    let ids = [
        ("Basement", -1000., 180.),
        ("Mezzanine", 1000., 212.5),
        ("Roof", 5000., 250.),
    ]
    .map(|(name, z, thickness)| {
        let (id, prepared) = model::prepare_level(
            &session,
            session.revision(),
            actor(),
            name,
            &definition(z, thickness),
        )
        .unwrap();
        session.commit(prepared).unwrap();
        id
    });
    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let mut h = Harness::with_size(session.document().clone(), size);
        let outline = |h: &mut Harness| {
            let viewport = h.app.current().sketch.viewport_rect.unwrap();
            let output = h.render(vec![]);
            let mut ticks: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| {
                    let egui::Shape::LineSegment {
                        points: [a, b],
                        stroke,
                    } = &shape.shape
                    else {
                        return None;
                    };
                    (a.y == b.y
                        && (b.x - a.x - 8.).abs() < 0.1
                        && (a.x - viewport.left() - 23.).abs() < 1.
                        && viewport.contains(*a)
                        && viewport.contains(*b))
                    .then_some((a.y, stroke.width == 2.))
                })
                .collect();
            // The new lower face has the same width as the elevation tick.
            ticks.retain(|(y,_)| !output.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Rect(r) if (r.rect.width()-8.).abs()<0.1 && (r.rect.bottom()-y).abs()<0.1
            )));
            ticks.sort_by(|a, b| a.0.total_cmp(&b.0));
            for &(y, _) in &ticks {
                let slab = output
                    .shapes
                    .iter()
                    .find_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if (r.rect.top() - y).abs() < 0.1
                                && (r.rect.width() - 8.).abs() < 0.1 =>
                        {
                            Some(r)
                        }
                        _ => None,
                    })
                    .expect("slab band below the level");
                assert_eq!(slab.fill.a(), 51);
                assert!(slab.stroke.is_empty());
                let band = slab.rect;
                assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::LineSegment {points, ..}
                    if points == &[band.left_bottom(), band.right_bottom()]
                )));
                assert!(!output.shapes.iter().any(|s| matches!(&s.shape,
                    egui::Shape::LineSegment {points: [a, b], ..}
                    if a.x == b.x && (a.x == band.left() || a.x == band.right())
                       && a.y.min(b.y) < band.center().y && a.y.max(b.y) > band.center().y
                )));
            }
            let labels: Vec<_> = output
                .platform_output
                .accesskit_update
                .as_ref()
                .unwrap()
                .nodes
                .iter()
                .filter_map(|(_, node)| node.label())
                .filter(|label| label.starts_with("Level "))
                .map(str::to_owned)
                .collect();
            let plot_width = output.shapes.iter().find_map(|shape| {
                let egui::Shape::Rect(rect) = &shape.shape else {
                    return None;
                };
                (rect
                    .rect
                    .min
                    .distance(viewport.left_top() + egui::vec2(12., 44.))
                    < 1.)
                    .then_some(rect.rect.width())
            });
            let inside_plot = |label: &str| {
                // All floors share a nominal wall height. Select the lowest label.
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        let egui::Shape::Text(text) = &shape.shape else {
                            return None;
                        };
                        (text.galley.text() == label && viewport.contains(text.pos))
                            .then_some(text.pos)
                    })
                    .max_by(|a, b| a.y.total_cmp(&b.y))
            };
            assert!(inside_plot("Slab 180 mm").is_none());
            let basement = ["Basement", "-1000 mm", "Wall 2800 mm"].map(inside_plot);
            if let Some((tick, _)) = ticks.first() {
                let center = |label: &str| {
                    output
                        .shapes
                        .iter()
                        .filter_map(|s| match &s.shape {
                            egui::Shape::Text(t)
                                if t.galley.text() == label && viewport.contains(t.pos) =>
                            {
                                Some(t.visual_bounding_rect().center().y)
                            }
                            _ => None,
                        })
                        .min_by(f32::total_cmp)
                };
                let top = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::LineSegment { points: [a, b], .. }
                            if a.y == b.y
                                && (b.x - a.x - 12.).abs() < 0.1
                                && (a.x - viewport.left() - 21.).abs() < 1. =>
                        {
                            Some(a.y)
                        }
                        _ => None,
                    })
                    .min_by(f32::total_cmp);
                let slab = output.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if (r.rect.top() - tick).abs() < 0.1
                            && (r.rect.width() - 8.).abs() < 0.1 =>
                    {
                        Some(r.rect.center().y)
                    }
                    _ => None,
                });
                let name = center("Roof").expect("upper floor label");
                let z = center("5000 mm").expect("upper floor elevation");
                let wall = center("Wall 2800 mm").expect("upper wall height");
                let slab = slab.expect("upper slab");
                let top = top.expect("wall top");
                assert!(
                    ((name + z) * 0.5 - slab).abs() < 1.5,
                    "floor {name} {z} around {slab}"
                );
                assert!((wall - top).abs() < 1.5, "wall {wall} at {top}");
            }
            output.drop_without_applying_deltas();
            (ticks, labels, plot_width, basement)
        };
        assert!(outline(&mut h).0.is_empty());
        h.click_label("Architecture");
        let (ticks, labels, width, basement) = outline(&mut h);
        assert_eq!(ticks.len(), 3, "{ticks:?}");
        assert!(
            labels.contains(
                &"Level Basement · -1000 mm · Slab thickness 180 mm · Active level".into()
            ),
            "{labels:?}"
        );
        assert!(labels.contains(&"Level Mezzanine · 1000 mm · Slab thickness 212.5 mm".into()));
        assert!(labels.contains(&"Level Roof · 5000 mm · Slab thickness 250 mm".into()));
        assert!(width.is_some_and(|width| (112. ..=132.).contains(&width)));
        let [name, elevation, wall] = basement.map(Option::unwrap);
        assert!(wall.y < name.y && name.y < elevation.y);
        assert!((name.x - elevation.x).abs() < 1. && (elevation.x - wall.x).abs() < 1.);
        assert_eq!(
            ticks.iter().map(|tick| tick.1).collect::<Vec<_>>(),
            [false, false, true]
        );
        let upper_gap = ticks[1].0 - ticks[0].0;
        let lower_gap = ticks[2].0 - ticks[1].0;
        assert!((upper_gap - 2. * lower_gap).abs() < 0.05, "{ticks:?}");

        h.app.current_mut().sketch.camera.yaw += 1.2;
        h.frame(vec![]);
        assert_eq!(
            outline(&mut h).0,
            ticks,
            "the rail stays fixed while orbiting"
        );
        h.click_label("Roof · 5000 mm");
        assert_eq!(
            h.app.current().sketch.architecture_recall().level,
            Some(ids[2])
        );

        let active = &mut h.app.current_mut().session;
        let updated = model::prepare_level_edit(
            active,
            active.revision(),
            actor(),
            ids[1],
            &definition(2000., 240.75),
        )
        .unwrap();
        active.commit(updated).unwrap();
        h.frame(vec![]);
        let (updated, labels, _, _) = outline(&mut h);
        assert_eq!(updated.len(), 3);
        assert_eq!(
            updated.iter().map(|tick| tick.1).collect::<Vec<_>>(),
            [true, false, false]
        );
        assert!(
            labels.contains(&"Level Mezzanine · 2000 mm · Slab thickness 240.75 mm".into()),
            "{labels:?}"
        );
        assert!(
            labels.contains(&"Level Roof · 5000 mm · Slab thickness 250 mm · Active level".into())
        );
        assert!((updated[1].0 - (updated[0].0 + updated[2].0) * 0.5).abs() < 0.05);
        h.click_label("3D");
        assert!(outline(&mut h).0.is_empty());
        h.click_label("2D");
        assert_eq!(outline(&mut h).0.len(), 3);
        h.click_label("Common");
        assert!(outline(&mut h).0.is_empty());
    }
}

#[test]
fn architecture_level_icons_create_and_reorder_by_elevation_without_changing_active_identity() {
    use super::ui_harness::Harness;
    use multicad_core::model;

    for size in [egui::vec2(1024., 600.), egui::vec2(1360., 860.)] {
        let mut h = Harness::with_size(Document::new("Architecture level ordering").unwrap(), size);
        h.click_label("Architecture");
        h.click_label("3D");
        assert!(h.app.current().sketch.architecture_recall().plan);

        let left_controls = |h: &mut Harness, labels: &[&str]| {
            let left = h.app.current().sketch.viewport_rect.unwrap().left();
            let out = h.render(vec![]);
            let controls = labels
                .iter()
                .map(|&label| {
                    let tree = out.platform_output.accesskit_update.as_ref().unwrap();
                    let (node, bounds) = tree
                        .nodes
                        .iter()
                        .find_map(|(_, node)| {
                            let rect = node.bounds()?;
                            (node.label() == Some(label)
                                && node.role() == egui::accesskit::Role::Button
                                && rect.x1 <= f64::from(left))
                            .then_some((node, rect))
                        })
                        .unwrap_or_else(|| panic!("missing enabled {label} in Levels at {size:?}"));
                    assert!(!node.is_disabled(), "{label} should be available");
                    (
                        egui::Rect::from_min_max(
                            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                        ),
                        node.toggled(),
                    )
                })
                .collect::<Vec<_>>();
            out.drop_without_applying_deltas();
            controls
        };
        let apply = |h: &mut Harness, revision| {
            h.until("an applicable native level preview", |app| {
                let p = app.current();
                p.sketch.model_can_apply(&p.session, &p.resources)
            });
            assert_eq!(h.revision(), revision);
            h.click_label("Apply");
            h.until("one applied level transaction", |app| {
                app.current().session.revision() == revision + 1
            });
            h.frame(vec![]);
        };
        let level = |h: &Harness, name| {
            let session = &h.app.current().session;
            let item = model::levels(session.document())
                .find(|item| item.name == name)
                .unwrap_or_else(|| panic!("missing level {name}"));
            let elevation = model::resolve_level(session.document(), session.parameters(), item.id)
                .unwrap()
                .elevation_mm;
            (item.id, elevation)
        };
        let world = "World / unassigned · 0 mm";
        for (index, (name, elevation)) in [("Upper", 6000), ("Lower", -2000), ("Middle", 2000)]
            .into_iter()
            .enumerate()
        {
            let before = h.app.current().session.document().clone();
            let controls = left_controls(&mut h, &[world, "Add Level"]);
            let plus = controls[1].0;
            assert!(plus.bottom() <= controls[0].0.top());
            assert!((plus.width() - 24.).abs() <= 1. && (plus.height() - 24.).abs() <= 1.);
            h.click_at(plus.center());
            h.type_into_field("Name", name);
            h.type_into_field("Elevation", &format!("{elevation} mm"));
            assert_eq!(h.app.current().session.document(), &before);
            apply(&mut h, index as u64);
            assert_eq!(level(&h, name).1, f64::from(elevation));
        }

        let viewport = h.app.current().sketch.viewport_rect.unwrap();
        let out = h.render(vec![]);
        let heading = |label, left| {
            out.shapes
                .iter()
                .find_map(|painted| match &painted.shape {
                    egui::Shape::Text(text)
                        if text.galley.text() == label
                            && viewport.y_range().contains(text.pos.y)
                            && if left {
                                text.pos.x < viewport.left()
                            } else {
                                text.pos.x >= viewport.right()
                            }
                            && painted.clip_rect.intersects(text.visual_bounding_rect()) =>
                    {
                        Some(text)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label} heading"))
        };
        let levels = heading("Levels", true);
        let inspector = heading("Inspector", false);
        assert_eq!(
            levels.galley.job.sections[0].format,
            inspector.galley.job.sections[0].format
        );
        assert_eq!(levels.fallback_color, inspector.fallback_color);
        let separator = |heading: &egui::epaint::TextShape, left| {
            out.shapes
                .iter()
                .filter_map(|painted| match painted.shape {
                    egui::Shape::LineSegment {
                        points: [a, b],
                        stroke,
                    } if a.y > heading.pos.y
                        && (a.y - b.y).abs() < 0.1
                        && b.x - a.x > 80.
                        && if left {
                            b.x <= viewport.left()
                        } else {
                            a.x >= viewport.right()
                        } =>
                    {
                        Some((a.y - heading.pos.y, stroke))
                    }
                    _ => None,
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .expect("the divider just under the panel heading")
        };
        let (left_gap, left_stroke) = separator(levels, true);
        let (right_gap, right_stroke) = separator(inspector, false);
        assert_eq!(left_stroke, right_stroke);
        assert!((left_gap - right_gap).abs() <= 1.);
        let heading_rect = levels.visual_bounding_rect();
        out.drop_without_applying_deltas();
        let add = left_controls(&mut h, &["Add Level"])[0].0;
        assert!(add.left() > heading_rect.right());
        assert!(add.y_range().contains(heading_rect.center().y));

        let ordered = |rows: &[(egui::Rect, Option<egui::accesskit::Toggled>)]| {
            assert!(
                rows.windows(2)
                    .all(|pair| pair[0].0.center().y < pair[1].0.center().y)
            );
        };
        let lower_row = "Lower · -2000 mm";
        let upper_row = "Upper · 6000 mm";
        let middle_row = "Middle · 2000 mm";
        let initial = left_controls(&mut h, &[upper_row, middle_row, lower_row, world]);
        ordered(&initial);
        h.click_at(initial[2].0.center());
        let lower = level(&h, "Lower").0;
        assert_eq!(
            h.app.current().sketch.architecture_recall().level,
            Some(lower)
        );
        assert_eq!(h.app.current().sketch.camera.target[2], -2000.);
        let active = left_controls(&mut h, &[lower_row, middle_row, upper_row, "Edit level"]);
        assert_eq!(active[0].1, Some(egui::accesskit::Toggled::True));
        assert!(
            active[1..3]
                .iter()
                .all(|row| row.1 == Some(egui::accesskit::Toggled::False))
        );
        let edit = active[3].0;
        assert!(active[0].0.y_range().intersects(edit.y_range()));
        assert!((edit.width() - 24.).abs() <= 1. && (edit.height() - 24.).abs() <= 1.);
        let before = h.app.current().session.document().clone();
        h.click_at(edit.center());
        h.type_into_field("Elevation", "8000 mm");
        assert_eq!(h.app.current().session.document(), &before);
        apply(&mut h, 3);

        let reordered = left_controls(&mut h, &["Lower · 8000 mm", upper_row, middle_row, world]);
        ordered(&reordered);
        assert_eq!(reordered[0].1, Some(egui::accesskit::Toggled::True));
        assert!(
            reordered[1..3]
                .iter()
                .all(|row| row.1 == Some(egui::accesskit::Toggled::False))
        );
        assert_eq!(level(&h, "Lower"), (lower, 8000.));
        assert_eq!(
            h.app.current().sketch.architecture_recall().level,
            Some(lower)
        );
        assert_eq!(h.app.current().sketch.camera.target[2], 8000.);
        assert_eq!(model::levels(h.app.current().session.document()).count(), 3);
    }
}

#[test]
fn planting_entry_from_upper_plan_explicitly_selects_world_without_reassigning_source() {
    for (size, density, entry) in [
        (egui::vec2(1100., 700.), 1., 0),
        (egui::vec2(1360., 860.), 2., 0),
        (egui::vec2(1100., 700.), 1., 1),
        (egui::vec2(1360., 860.), 2., 1),
        (egui::vec2(1100., 700.), 1., 2),
    ] {
        let (session, levels, _, _) = crate::architecture_view::tests::building();
        let source = session.document().clone();
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        if entry == 0 {
            app.tab = app
                .registry
                .workspace(Mode::Model)
                .tabs
                .iter()
                .position(|tab| tab.title == "Architecture")
                .unwrap();
        }
        if entry != 2 {
            app.current_mut()
                .sketch
                .restore_architecture_view(crate::architecture_view::Recall {
                    plan: true,
                    level: Some(levels[1]),
                });
        }
        let ctx = context(density);
        if entry == 0 {
            let out = paint(&mut app, &ctx, size, vec![]);
            let out = click(&mut app, &ctx, size, bounds(&out, "Landscaping").center());
            click(&mut app, &ctx, size, bounds(&out, "Add Planting").center())
                .drop_without_applying_deltas();
        } else {
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
            assert_eq!(
                app.registry.workspace(Mode::Model).tabs[app.tab].title,
                "Common"
            );
            app.invoke(Command::Modeling(ModelingTool::Plant), &[], Channel::Ui)
                .unwrap();
            paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        }
        assert!(app.current().planting_catalog);
        assert!(!app.current().sketch.model_active());
        assert_eq!(app.current().session.document(), &source);
        let out = paint(&mut app, &ctx, size, vec![]);
        let tree = bounds(&out, "Generic tree").center();
        out.drop_without_applying_deltas();
        click(&mut app, &ctx, size, tree).drop_without_applying_deltas();
        assert_eq!(
            app.current().sketch.architecture_recall(),
            crate::architecture_view::Recall {
                plan: entry != 2,
                level: None
            }
        );
        if entry != 2 {
            assert_eq!(app.current().sketch.camera.target[2], 0.);
        }
        assert!(app.current().sketch.model_active());
        app.current_mut().sketch.cancel_model();
        assert_eq!(app.current().session.document(), &source);
    }
}
struct Memory;
#[test]
fn pending_model_keeps_its_level_when_the_user_views_another_floor() {
    let (session, levels, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: Some(levels[0]),
        });
    let ctx = context(1.);
    let size = egui::vec2(1100., 700.);
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    click(
        &mut app,
        &ctx,
        size,
        bounds(&out, "Upper · 3000 mm").center(),
    )
    .drop_without_applying_deltas();
    assert_eq!(
        app.current().sketch.architecture_recall().level,
        Some(levels[1])
    );
    assert_eq!(app.current().sketch.camera.target[2], 3000.);
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &source);
    // Wall is a drawing tool (CAD-427): click its two corners, then Enter.
    let viewport = app
        .current()
        .sketch
        .viewport_rect
        .expect("painted viewport");
    for at in [
        viewport.center() + egui::vec2(-150., 40.),
        viewport.center() + egui::vec2(150., 40.),
    ] {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    paint(
        &mut app,
        &ctx,
        size,
        vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    )
    .drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &source);
    app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !app
        .current()
        .sketch
        .model_can_apply(&app.current().session, &app.current().resources)
    {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        assert!(
            std::time::Instant::now() < deadline,
            "native wall preview timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(app.current().session.document(), &source);
    app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    let wall = multicad_core::model::walls(app.current().session.document())
        .next()
        .unwrap();
    assert_eq!(
        multicad_core::model::read_wall(app.current().session.document(), wall.id)
            .unwrap()
            .level,
        Some(levels[0])
    );
    app.invoke(Command::Undo, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &source);
}

#[test]
fn architecture_new_walls_and_pedestal_follow_the_active_level_after_saving_and_reopening() {
    use super::ui_harness::Harness;
    use crate::storage::{FileWorker, LoadedProject, SaveMode, SavedProject, StorageError};
    use multicad_core::{
        model,
        project_file::{self, ContentHash, FileLimits, ProjectFile},
    };
    use multicad_model::Compiler;
    use std::{fs, path::Path};

    // Use the application's ordinary file worker with the native byte codec.
    // Giving it a temporary path keeps the OS picker out of the test.
    struct LevelProjectDisk;
    fn file_stamp(bytes: &[u8]) -> FileStamp {
        FileStamp {
            manifest: ContentHash::of(bytes),
            length: bytes.len() as u64,
        }
    }
    impl DocumentStorage for LevelProjectDisk {
        fn save(&mut self, _: &Path, _: &Document) -> Result<(), String> {
            Err("expected native save".into())
        }
        fn load(&mut self, _: &Path) -> Result<Document, String> {
            Err("expected native open".into())
        }
        fn save_project(
            &mut self,
            path: &Path,
            project: &ProjectFile,
            mode: SaveMode,
        ) -> Result<SavedProject, StorageError> {
            assert_eq!(mode, SaveMode::Create);
            let mut bytes = vec![];
            project_file::write(project, &mut bytes, FileLimits::default())?;
            fs::write(path, &bytes)?;
            Ok(SavedProject {
                stamp: file_stamp(&bytes),
                warnings: vec![],
            })
        }
        fn open_project(&mut self, path: &Path) -> Result<LoadedProject, StorageError> {
            let bytes = fs::read(path)?;
            let file = project_file::read(
                &mut bytes.as_slice(),
                FileLimits::default(),
                &project_file::supported_capabilities(),
            )?
            .project;
            Ok(LoadedProject {
                file,
                stamp: Some(file_stamp(&bytes)),
                diagnostics: vec![],
            })
        }
    }

    let (session, [ground, upper], _, _) = crate::architecture_view::tests::building();
    let mut h = Harness::new(session.document().clone());
    h.app.storage = FileWorker::new(Box::new(LevelProjectDisk)).unwrap();
    h.click_label("Architecture");
    h.click_label("3D");
    assert!(h.app.current().sketch.architecture_recall().plan);

    let preview_and_apply = |h: &mut Harness| {
        let revision = h.revision();
        let source = h.app.current().session.document().clone();
        h.until("an applicable native Architecture preview", |app| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
        });
        assert_eq!(h.revision(), revision);
        assert_eq!(h.app.current().session.document(), &source);
        h.click_label("Apply");
        h.until(
            "the applied Architecture transaction and its native scene",
            |app| {
                let project = app.current();
                project.session.revision() == revision + 1
                    && project
                        .scene
                        .is_current(project.session.document().id(), revision + 1)
            },
        );
        h.frame(vec![]);
    };
    let select_level = |h: &mut Harness, name, id, elevation: f32| {
        let source = h.app.current().session.document().clone();
        let revision = h.revision();
        h.click_label(name);
        assert_eq!(h.app.current().sketch.architecture_recall().level, Some(id));
        assert_eq!(h.app.current().sketch.camera.target[2], elevation);
        assert_eq!(h.app.current().session.document(), &source);
        assert_eq!(h.revision(), revision);
    };
    let draw_wall = |h: &mut Harness, z: f32, y: f32| {
        h.click_label("Wall");
        let camera = &mut h.app.current_mut().sketch.camera;
        camera.target = [3000., 2000., z];
        camera.scale = 0.075;
        h.frame(vec![]);
        for x in [1500., 4500.] {
            let sketch = &h.app.current().sketch;
            let rect = sketch.viewport_rect.unwrap();
            let [x, y, _] = sketch.camera.project([x, y, z], rect);
            let screen = egui::pos2(x, y);
            assert!(
                rect.contains(screen),
                "Wall cursor {screen:?} is outside the plan"
            );
            h.click_at(screen);
        }
        h.key(egui::Key::Enter);
        preview_and_apply(h);
    };
    let find_wall = |h: &Harness, level| {
        let document = h.app.current().session.document();
        model::walls(document)
            .find_map(|entity| {
                let wall = model::read_wall(document, entity.id).unwrap();
                (wall.level == Some(level)).then_some((entity.id, wall))
            })
            .expect("a created wall on the selected level")
    };

    select_level(&mut h, "Upper · 3000 mm", upper, 3000.);
    h.click_label("Edit level");
    h.type_into_field("Elevation", "4200 mm");
    preview_and_apply(&mut h);
    assert_eq!(
        h.app.current().sketch.architecture_recall().level,
        Some(upper)
    );
    assert_eq!(h.app.current().sketch.camera.target[2], 4200.);
    draw_wall(&mut h, 4200., 1400.);
    let (upper_wall, upper_source) = find_wall(&h, upper);
    let first = Compiler::default()
        .compile(h.app.current().session.document(), h.revision())
        .unwrap();
    let upper_bounds = first.snapshot().shapes[&upper_wall].bounds;
    assert!((upper_bounds.min[2] - 4200.).abs() < 1e-6);

    select_level(&mut h, "Ground · 0 mm", ground, 0.);
    draw_wall(&mut h, 0., 2400.);
    let (ground_wall, ground_source) = find_wall(&h, ground);
    assert_ne!(upper_wall, ground_wall);
    assert_eq!(find_wall(&h, upper), (upper_wall, upper_source.clone()));

    select_level(&mut h, "Upper · 4200 mm", upper, 4200.);
    h.click_label("Structure");
    h.click_label("Pedestal");
    preview_and_apply(&mut h);
    let saved_document = h.app.current().session.document().clone();
    let (pedestal, pedestal_source) = model::slabs(&saved_document)
        .find_map(|item| {
            let slab = model::read_slab(&saved_document, item.id).unwrap();
            (slab.kind == model::SlabKind::Pedestal).then_some((item.id, slab))
        })
        .expect("the new pedestal");
    assert_eq!(pedestal_source.level, upper);
    assert_eq!(model::walls(&saved_document).count(), 2);

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("active-levels.tcd");
    h.app.save_to(path.clone()).unwrap();
    h.until("the saved native project", |app| {
        app.current().path.as_deref() == Some(path.as_path()) && !app.current().dirty()
    });
    assert!(path.is_file());
    let mut reopened = Harness::new(Document::new("Reopen destination").unwrap());
    reopened.app.storage = FileWorker::new(Box::new(LevelProjectDisk)).unwrap();
    reopened.app.load_path(path.clone()).unwrap();
    reopened.until("the reopened native level scene", |app| {
        let p = app.current();
        p.path.as_deref() == Some(path.as_path())
            && p.scene
                .is_current(p.session.document().id(), p.session.revision())
    });
    let document = reopened.app.current().session.document();
    assert_eq!(document, &saved_document);
    assert_eq!(
        find_wall(&reopened, upper),
        (upper_wall, upper_source.clone())
    );
    assert_eq!(
        find_wall(&reopened, ground),
        (ground_wall, ground_source.clone())
    );
    assert_eq!(
        model::read_slab(document, pedestal).unwrap(),
        pedestal_source
    );
    let result = Compiler::default()
        .compile(document, reopened.revision())
        .unwrap();
    let native = result.snapshot();
    for (feature, body, elevation) in [
        (upper_wall, upper_source.output.body, 4200.),
        (ground_wall, ground_source.output.body, 0.),
        (pedestal, pedestal_source.output.body, 4200.),
    ] {
        assert_eq!(native.bodies[&body], feature);
        assert_eq!(native.shapes[&feature].solid_count, 1);
        assert!((native.shapes[&feature].bounds.min[2] - elevation).abs() < 1e-6);
    }
    assert_eq!(native.shapes[&upper_wall].bounds, upper_bounds);
    assert!((native.shapes[&pedestal].bounds.max[2] - 4400.).abs() < 1e-6);
}

impl DocumentStorage for Memory {
    fn save(&mut self, _: &std::path::Path, _: &Document) -> Result<(), String> {
        Err("read-only test".into())
    }
    fn load(&mut self, _: &std::path::Path) -> Result<Document, String> {
        Err("read-only test".into())
    }
}
fn app() -> Application {
    let mut app = Application::new(Box::new(Memory)).unwrap();
    app.mode = Mode::Model;
    app
}
fn context(density: f32) -> egui::Context {
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    crate::theme::configure(&ctx);
    ctx.data_mut(|data| data.insert_temp(egui::Id::new("architecture-test-density"), density));
    ctx
}
fn paint(
    app: &mut Application,
    ctx: &egui::Context,
    size: egui::Vec2,
    events: Vec<egui::Event>,
) -> egui::FullOutput {
    let density = ctx
        .data(|data| data.get_temp::<f32>(egui::Id::new("architecture-test-density")))
        .unwrap_or(1.);
    let mut input = egui::RawInput {
        focused: true,
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .native_pixels_per_point = Some(density);
    let mut output = ctx.run_ui(input, |ui| app.show(ui));
    assert_eq!(output.pixels_per_point, density);
    output.textures_delta.clear();
    output
}
fn control_bounds(out: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
    let tree = out
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("accessible native controls");
    tree.nodes
        .iter()
        .filter_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .map(|r| {
            egui::Rect::from_min_max(
                egui::pos2(r.x0 as f32, r.y0 as f32),
                egui::pos2(r.x1 as f32, r.y1 as f32),
            )
        })
        .max_by(|a, b| a.height().total_cmp(&b.height()))
}
fn bounds(out: &egui::FullOutput, label: &str) -> egui::Rect {
    control_bounds(out, label).unwrap_or_else(|| panic!("Missing accessible control {label}"))
}
fn click(
    app: &mut Application,
    ctx: &egui::Context,
    size: egui::Vec2,
    pos: egui::Pos2,
) -> egui::FullOutput {
    for pressed in [true, false] {
        paint(
            app,
            ctx,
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
    paint(app, ctx, size, vec![])
}
#[test]
fn category_tabs_replace_the_peer_row_and_keep_the_model_viewport_in_place() {
    for (size, density) in [
        (egui::vec2(1024., 600.), 1.),
        (egui::vec2(1360., 860.), 1.),
        (egui::vec2(1360., 860.), 2.),
    ] {
        let ctx = context(density);
        let mut app = app();
        let source = app.current().session.document().clone();
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        let common = paint(&mut app, &ctx, size, vec![]);
        let architecture = bounds(&common, "Architecture");
        let row_y = architecture.center().y;
        let root = click(&mut app, &ctx, size, architecture.center());
        let viewport_y = app.current().sketch.viewport_rect.unwrap().min.y;
        let root_tools = [
            "Wall", "Door", "Window", "Cutout", "Levels", "Stairs", "Ramp",
        ];
        for label in root_tools {
            let tool = bounds(&root, label);
            assert!(tool.min.y >= architecture.max.y && tool.max.y <= viewport_y);
        }
        let water = bounds(&root, "Water");
        assert!(water.min.y >= architecture.max.y);
        let mut nested = click(&mut app, &ctx, size, water.center());
        for (category, tool) in [
            (Category::Water, "Kitchen sink"),
            (Category::Electrical, "Switch"),
            (Category::Heating, "Radiator"),
            (Category::Furniture, "Add Cabinet"),
            (Category::Lifts, "Hydraulic lift"),
            (Category::Landscaping, "Add Planting"),
        ] {
            if category != Category::Water {
                let target = bounds(&nested, category.label()).center();
                nested = click(&mut app, &ctx, size, target);
            }
            assert_eq!(app.active_architecture_category(), Some(category));
            let parent = bounds(&nested, "Architecture");
            let mut right = parent.max.x;
            assert!((parent.center().y - row_y).abs() < 1.);
            for option in Category::ALL {
                let tab = bounds(&nested, option.label());
                assert!((tab.center().y - row_y).abs() < 1., "{option:?}");
                assert!(tab.min.x >= right && tab.max.x <= size.x, "{option:?}");
                right = tab.max.x;
            }
            for label in [
                "Common",
                "Wood",
                "Metal",
                "Mechanical",
                "Other",
                "Relations",
            ]
            .into_iter()
            .chain(root_tools)
            {
                assert!(control_bounds(&nested, label).is_none(), "{label}");
            }
            let tool = bounds(&nested, tool);
            assert!(tool.min.x >= 0. && tool.max.x <= size.x);
            assert!(tool.min.y >= parent.max.y && tool.max.y <= viewport_y);
            assert!((app.current().sketch.viewport_rect.unwrap().min.y - viewport_y).abs() < 1.);
            assert_eq!(app.current().session.document(), &source);
            assert!(!app.current().sketch.model_interaction_active());
        }
        let parent = bounds(&nested, "Architecture").center();
        let restored = click(&mut app, &ctx, size, parent);
        assert_eq!(app.active_architecture_category(), None);
        assert!((bounds(&restored, "Common").center().y - row_y).abs() < 1.);
        assert!((app.current().sketch.viewport_rect.unwrap().min.y - viewport_y).abs() < 1.);
        for label in root_tools {
            assert!(
                (bounds(&restored, label).center().y - bounds(&root, label).center().y).abs() < 1.
            );
        }
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[test]
fn ramp_grade_is_visible_before_scrolling_the_inspector() {
    let mut h = super::ui_harness::Harness::new(Document::new("Garage").unwrap());
    h.click_label("Architecture");
    h.click_label("Ramp");
    h.click_at(egui::pos2(535., 450.));
    h.click_at(egui::pos2(855., 450.));
    let mut out = h.render(vec![]);
    out.textures_delta.clear();
    assert!(
        out.shapes.iter().any(|entry| {
            matches!(&entry.shape, egui::Shape::Text(t)
            if t.galley.text().starts_with("Run ")
                && t.galley.text().contains("Grade +")
                && entry.clip_rect.contains_rect(t.visual_bounding_rect()))
        }),
        "{:?}",
        h.texts()
    );
}

#[test]
fn roof_inspector_previews_and_applies_every_hip_and_covering_in_one_edit() {
    use super::ui_harness::Harness;
    use multicad_core::{
        document::{Entity, EntityData},
        model,
    };

    let (session, _, _, _) = crate::architecture_view::tests::building();
    let mut doc = session.document().clone();
    let [base, cover] = ["Timber deck", "Slate tiles"].map(|name| {
        let material = Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [48, 65, 87, 255],
                section_hatch: None,
            },
        );
        let id = material.id;
        doc.insert(material).unwrap();
        id
    });
    let mut h = Harness::with_size(doc, egui::vec2(1360., 1520.));
    let before = h.revision();
    for label in [
        "Architecture",
        "Structure",
        "Roof",
        "Single slope",
        "Hip",
        "Unassigned",
        "Timber deck",
        "None",
        "Slate tiles",
    ] {
        h.click_label(label);
    }
    assert!(h.texts().iter().any(|label| label == "Covering thickness"));
    h.until("a layered roof preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    let p = h.app.current();
    let preview = p
        .sketch
        .model_preview_scene(&p.session, &p.resources)
        .unwrap();
    assert_eq!(h.revision(), before);
    h.click_label("Apply");
    h.until("one roof edit", |app| {
        app.current().session.revision() == before + 1
    });
    let doc = h.app.current().session.document();
    let mut counts = [0; 2];
    for roof in doc
        .entities()
        .filter_map(|e| model::read_roof(doc, e.id).ok())
    {
        assert!(preview.instances().iter().any(|i| i.id == roof.output.body));
        assert_eq!(roof.pitch, model::angle(30.));
        let EntityData::Part {
            material: Some(material),
            ..
        } = &doc.get(roof.output.body).unwrap().data
        else {
            panic!("missing roof material");
        };
        let index = [base, cover].iter().position(|m| m == material).unwrap();
        counts[index] += 1;
        assert_eq!(roof.thickness, model::length([200., 20.][index]));
    }
    assert_eq!(counts, [4, 4]);
}

#[test]
fn architecture_ribbon_opens_only_the_chosen_inspector() {
    let (session, _, _, _) = crate::architecture_view::tests::building();
    let source = session.document().clone();
    for (width, density) in [(1024., 1.), (1360., 2.)] {
        let mut app = app();
        *app.current_mut() = Project::new(source.clone()).unwrap();
        app.set_model_backends(std::sync::Arc::new(|| {
            Box::new(crate::modeling::native_fixture::NativeBackend::new())
        }));
        let ctx = context(density);
        let size = egui::vec2(width, 1520.);
        let out = paint(&mut app, &ctx, size, vec![]);
        click(&mut app, &ctx, size, bounds(&out, "Architecture").center())
            .drop_without_applying_deltas();

        for (tool, group, field) in [
            (ModelingTool::Level, None, "Floor-to-floor height"),
            (ModelingTool::Stair, None, "From level"),
            (ModelingTool::Ramp, None, "Start reference"),
            (ModelingTool::Slab, Some("Structure"), "Slab outline"),
            (
                ModelingTool::Ceiling,
                Some("Structure"),
                "Height above floor",
            ),
            (ModelingTool::Roof, Some("Structure"), "Roof pitch"),
            (
                ModelingTool::CurtainWall,
                Some("Structure"),
                "Pick the curtain wall start",
            ),
            (ModelingTool::Pedestal, Some("Structure"), "Pedestal height"),
            (ModelingTool::Beam, Some("Structure"), "Pick the beam start"),
            (
                ModelingTool::Column,
                Some("Structure"),
                "Pick the column center",
            ),
            (
                ModelingTool::DrawingGuide,
                Some("Guides & clearances"),
                "Cut height",
            ),
            (
                ModelingTool::ServiceEnvelope,
                Some("Guides & clearances"),
                "Target Part or Instance",
            ),
            (ModelingTool::Plant, Some("Landscaping"), "Crown diameter"),
        ] {
            let mut out = paint(&mut app, &ctx, size, vec![]);
            if let Some(group) = group {
                out = click(&mut app, &ctx, size, bounds(&out, group).center());
            }
            let action = bounds(&out, tool.label()).center();
            out = click(&mut app, &ctx, size, action);
            if tool == ModelingTool::Plant {
                assert!(app.current().planting_catalog);
                out.drop_without_applying_deltas();
                let catalog = paint(&mut app, &ctx, size, vec![]);
                let tree = bounds(&catalog, "Generic tree").center();
                catalog.drop_without_applying_deltas();
                click(&mut app, &ctx, size, tree).drop_without_applying_deltas();
                out = paint(&mut app, &ctx, size, vec![]);
            }
            assert!(app.tool_active(Command::Modeling(tool)), "{tool:?}");
            let viewport = app.current().sketch.viewport_rect.unwrap();
            let inspector_labels: Vec<_> = out
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.pos.x >= viewport.right() => {
                        Some(text.galley.text())
                    }
                    _ => None,
                })
                .collect();
            assert!(
                inspector_labels.contains(&field),
                "{tool:?}: {inspector_labels:?}"
            );
            for other in [
                ModelingTool::Slab,
                ModelingTool::Pedestal,
                ModelingTool::DrawingGuide,
                ModelingTool::ServiceEnvelope,
                ModelingTool::Plant,
                ModelingTool::Equipment,
            ] {
                if other != tool {
                    assert!(
                        !inspector_labels.contains(&other.label()),
                        "{tool:?}: {other:?}"
                    );
                }
            }
            out.drop_without_applying_deltas();
            app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
        }
        assert_eq!(app.current().session.document(), &source);
        assert_eq!(app.current().session.revision(), 0);
    }
}

#[test]
fn equipment_catalog_cards_wrap_and_activate_by_preview_or_keyboard() {
    use super::ui_harness::Harness;
    use crate::library::{LibraryEntry, LibraryOrigin};
    use multicad_core::{equipment::Kind, project_file};

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../library/equipment-washing-machine-v2.tcd");
    let entry = project_file::card(
        &mut std::fs::File::open(&path).unwrap(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    assert!(entry.info.preview.is_some());
    let washer = LibraryEntry {
        origin: LibraryOrigin::Bundled,
        id: entry.document,
        document: entry.document,
        path,
        name: entry.info.name,
        description: entry.info.description,
        preview: entry.info.preview,
        registered_unix_ms: 0,
        symbol_definitions: entry.symbol_definitions,
        tags: vec![],
        mechanical_parts: entry.mechanical_parts,
        problem: entry.info_error,
    };
    let (source, _, _, _) = crate::architecture_view::tests::building();
    let labels = [
        "Cooker / oven",
        "Cooktop",
        "Washing machine",
        "Dryer",
        "Refrigerator",
        "Dishwasher",
    ];
    let as_rect = |bounds: egui::accesskit::Rect| {
        egui::Rect::from_min_max(
            egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
            egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
        )
    };
    for (size, columns) in [(egui::vec2(1360., 860.), 4), (egui::vec2(1024., 600.), 3)] {
        let mut h = Harness::with_size(source.document().clone(), size);
        h.ctx.all_styles_mut(|style| style.animation_time = 0.);
        h.app.library.entries = std::sync::Arc::new(vec![washer.clone()]);
        h.click_label("Architecture");
        let tab = h.app.tab;
        h.click_label("Add Equipment");
        let out = h.render(vec![]);
        let tree = out.platform_output.accesskit_update.as_ref().unwrap();
        let cards: Vec<_> = labels
            .iter()
            .map(|label| {
                let matches: Vec<_> = tree
                    .nodes
                    .iter()
                    .filter(|(_, node)| {
                        node.role() == egui::accesskit::Role::Button && node.label() == Some(*label)
                    })
                    .collect();
                assert_eq!(matches.len(), 1, "{label}");
                as_rect(matches[0].1.bounds().unwrap())
            })
            .collect();
        assert!(cards.len() > columns);
        for row in cards.chunks(columns) {
            assert!(row.windows(2).all(|pair| {
                pair[1].left() > pair[0].right() && (pair[1].top() - pair[0].top()).abs() < 1.
            }));
            assert!(
                row.iter()
                    .all(|rect| rect.left() > 0. && rect.right() < size.x)
            );
        }
        assert!(cards[columns].top() > cards[0].bottom());
        assert!((cards[columns].left() - cards[0].left()).abs() < 1.);
        for (label, rect) in labels.iter().zip(&cards) {
            let full_label = out.shapes.iter().any(|entry| match &entry.shape {
                egui::Shape::Text(text) if text.galley.text() == *label => {
                    rect.expand(1.).contains_rect(text.visual_bounding_rect())
                        && entry.clip_rect.contains_rect(text.visual_bounding_rect())
                }
                _ => false,
            });
            assert!(full_label, "{label} is clipped at {size:?}");
        }
        let photo = tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::Image
                    && node.label() == Some("Washing machine"))
                .then(|| as_rect(node.bounds().unwrap()))
            })
            .expect("the real bundled washing machine preview");
        assert!(cards[2].contains_rect(photo));
        out.drop_without_applying_deltas();
        h.click_at(photo.center());
        assert!(
            h.app
                .tool_active(Command::EquipmentPreset(Kind::WashingMachine))
        );
        h.key(egui::Key::Escape);
        assert!(!h.modeling());

        h.click_label("Architecture");
        h.click_label("Add Equipment");
        let mut focused = false;
        for _ in 0..24 {
            h.key(egui::Key::Tab);
            let out = h.render(vec![]);
            let tree = out.platform_output.accesskit_update.as_ref().unwrap();
            focused = tree.nodes.iter().any(|(id, node)| {
                *id == tree.focus
                    && node.role() == egui::accesskit::Role::Button
                    && node.label() == Some("Dishwasher")
            });
            out.drop_without_applying_deltas();
            if focused {
                break;
            }
        }
        assert!(
            focused,
            "Tab reaches the wrapped Dishwasher card at {size:?}"
        );
        h.key(egui::Key::Enter);
        assert!(
            h.app
                .tool_active(Command::EquipmentPreset(Kind::Dishwasher))
        );
        h.key(egui::Key::Escape);
        assert!(!h.modeling());

        h.click_label("Architecture");
        h.click_label("Add Equipment");
        h.click_label("Cancel");
        assert!(h.app.current().equipment_catalog.is_none());
        assert!(!h.modeling());
        assert_eq!((h.app.mode, h.app.tab), (Mode::Model, tab));
        assert_eq!(h.revision(), 0);
        assert_eq!(h.app.current().session.document(), source.document());
    }
}

#[test]
fn equipment_catalog_places_and_moves_the_same_resized_appliance_in_plan_and_3d() {
    use super::ui_harness::Harness;
    use crate::camera::Camera;
    use multicad_core::equipment::{self, Kind};

    let (source, [_, upper], _, _) = crate::architecture_view::tests::building();
    let mut h = Harness::with_size(source.document().clone(), egui::vec2(1360., 960.));
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    h.click_label("Architecture");
    let architecture_tab = h.app.tab;
    h.click_label("3D");
    assert!(h.app.current().sketch.architecture_recall().plan);

    h.click_label("Add Equipment");
    assert!(h.texts().iter().any(|text| text == "Equipment catalog"));
    assert!(!h.app.current().sketch.model_active());
    assert_eq!((h.app.mode, h.app.tab), (Mode::Model, architecture_tab));
    h.key(egui::Key::Escape);
    h.frame(vec![]);
    assert!(h.app.current().equipment_catalog.is_none());
    assert_eq!((h.app.mode, h.app.tab), (Mode::Model, architecture_tab));
    assert_eq!(h.revision(), 0);
    assert_eq!(h.app.current().session.document(), source.document());

    h.click_label("Add Equipment");
    h.click_label("Washing machine");
    assert_eq!((h.app.mode, h.app.tab), (Mode::Model, architecture_tab));
    assert!(
        h.app
            .tool_active(Command::EquipmentPreset(Kind::WashingMachine))
    );
    let captions = h.texts();
    for label in ["Width", "Depth", "Height", "Floor", "Bottom above floor"] {
        assert!(
            captions.iter().any(|caption| caption == label),
            "{label}: {captions:?}"
        );
    }
    assert!(!captions.iter().any(|text| text == "Search equipment"));
    for (field, value) in [
        ("Width", "410"),
        ("Depth", "720"),
        ("Height", "930"),
        ("Bottom above floor", "80"),
    ] {
        h.type_into_field_and_enter(field, value);
    }
    h.click_label("Ground");
    h.click_label("Upper");
    assert_eq!(
        h.app.current().sketch.architecture_recall().level,
        Some(upper)
    );
    h.click_label("Placement settings");
    h.type_into_field_and_enter("Rotation", "30");

    let position = |h: &mut Harness, plan: bool, [x, y]: [f32; 2]| {
        h.app.current_mut().sketch.camera = Camera {
            yaw: Camera::PLAN_YAW + if plan { 0. } else { 0.45 },
            pitch: if plan {
                std::f32::consts::FRAC_PI_2
            } else {
                0.9
            },
            roll: 0.,
            target: [630., 390., 3000.],
            scale: 0.4,
            perspective: false,
        };
        h.frame(vec![]);
        let sketch = &h.app.current().sketch;
        let rect = sketch.viewport_rect.unwrap();
        let [x, y, _] = sketch.camera.project([x, y, 3000.], rect);
        let pos = egui::pos2(x, y);
        assert!(rect.contains(pos));
        h.click_at(pos);
        h.app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
        h.until("the checked equipment preview", |app| {
            let project = app.current();
            project
                .sketch
                .model_can_apply(&project.session, &project.resources)
        });
        let revision = h.revision();
        h.click_label("Apply");
        h.until("the applied hosted equipment scene", |app| {
            let project = app.current();
            project.session.revision() == revision + 1
                && !project.sketch.model_active()
                && project
                    .scene
                    .is_current(project.session.document().id(), project.session.revision())
        });
        assert_eq!((h.app.mode, h.app.tab), (Mode::Model, architecture_tab));
    };
    let check = |h: &Harness, [x, y]: [f64; 2]| {
        let project = h.app.current();
        let document = project.session.document();
        let parameters = project.session.parameters();
        let equipment: Vec<_> = document
            .entities()
            .filter(|entity| {
                matches!(&entity.data, EntityData::Extension { definition, .. }
                    if definition.type_id == multicad_core::symbols::INSTANCE_TYPE)
            })
            .filter_map(|entity| {
                equipment::resolve(document, parameters, entity.id).unwrap_or_else(|error| {
                    panic!("equipment record {} did not resolve: {error}", entity.name)
                })
            })
            .collect();
        let [placed] = equipment.as_slice() else {
            panic!(
                "expected one retained appliance, got {} at revision {} ({})",
                equipment.len(),
                project.session.revision(),
                h.app.status().0
            )
        };
        assert_eq!(placed.size_mm, [410., 720., 930.]);
        let (_, attachment) = placed.attachment.as_ref().unwrap();
        assert_eq!(attachment.floor, upper);
        let pose = attachment.resolve(document, parameters).unwrap().pose;
        assert_eq!(pose.point([0.; 3]), [x, y, 3080.]);
        let x_axis = pose.vector([1., 0., 0.]);
        assert!((x_axis[0] - 3_f64.sqrt() / 2.).abs() < 1e-8);
        assert!((x_axis[1] - 0.5).abs() < 1e-8);
        assert!(
            project
                .scene
                .visible()
                .unwrap()
                .instance_bounds(placed.instance)
                .is_some()
        );
        (placed.record, placed.instance)
    };

    position(&mut h, true, [300., 300.]);
    let identity = check(&h, [300., 300.]);
    let row = format!("Equipment · {}", Kind::WashingMachine.preset().name);
    h.click_label(&row);
    h.click_label("Move in view");
    position(&mut h, true, [600., 400.]);
    h.click_label("2D");
    assert!(!h.app.current().sketch.architecture_recall().plan);
    assert_eq!(check(&h, [600., 400.]), identity);
    h.click_label(&row);
    h.click_label("Move in view");
    position(&mut h, false, [1000., 500.]);
    h.click_label("3D");
    assert!(h.app.current().sketch.architecture_recall().plan);
    assert_eq!(check(&h, [1000., 500.]), identity);
}

#[test]
fn tab_cycles_architecture_categories_and_shift_tab_from_water_returns_to_root() {
    let mut app = app();
    let source = app.current().session.document().clone();
    let ctx = context(1.);
    let size = egui::vec2(1024., 600.);
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    for (modifiers, expected) in [
        (egui::Modifiers::NONE, Some(Category::Electrical)),
        (egui::Modifiers::SHIFT, Some(Category::Water)),
        (egui::Modifiers::SHIFT, None),
    ] {
        for pressed in [true, false] {
            paint(
                &mut app,
                &ctx,
                size,
                vec![egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }],
            )
            .drop_without_applying_deltas();
        }
        assert_eq!(app.active_architecture_category(), expected);
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    let architecture = bounds(&out, "Architecture");
    assert!((bounds(&out, "Common").center().y - architecture.center().y).abs() < 1.);
    assert!(bounds(&out, "Water").min.y >= architecture.max.y);
    assert!(!app.current().sketch.model_interaction_active());
    assert_eq!(app.current().session.document(), &source);
    assert_eq!(app.current().session.revision(), 0);
}

#[test]
fn category_context_is_per_project_and_saved_subpaths_restore_without_running_tools() {
    let mut app = app();
    let first = app.current().session.document().clone();
    app.invoke(
        Command::ArchitectureCategory(Category::Furniture),
        &[],
        Channel::CommandLine,
    )
    .unwrap();
    app.remember_current_view();
    assert_eq!(app.current().view.workspace, "Architecture / Furniture");
    app.projects
        .push(Project::new(Document::new("Second project").unwrap()).unwrap());
    app.activate_project(1);
    assert_eq!(app.current().architecture_category, None);
    app.mode = Mode::Model;
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    app.activate_project(0);
    assert_eq!(
        app.active_architecture_category(),
        Some(Category::Furniture)
    );
    assert_eq!(app.current().session.document(), &first);
    assert!(!app.current().sketch.model_interaction_active());
    for category in Category::ALL {
        app.current_mut().architecture_category = None;
        app.current_mut().view = crate::recent_projects::RecentView {
            mode: Mode::Model,
            workspace: category.workspace().into(),
            ..Default::default()
        };
        app.restore_current_view();
        assert_eq!(app.active_architecture_category(), Some(category));
        assert_eq!(app.current().session.document(), &first);
    }
    app.current_mut().view.workspace = "Architecture / future category".into();
    app.restore_current_view();
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Architecture"
    );
    assert!(
        app.invoke(
            Command::ArchitectureCategory(Category::Electrical),
            &["unexpected"],
            Channel::CommandLine
        )
        .is_err()
    );
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(app.current().session.document(), &first);
}
#[test]
fn preset_commands_open_the_chosen_native_form_and_navigation_preserves_it_until_cancel() {
    use crate::modeling::native_fixture::NativeBackend;
    use multicad_core::equipment::Kind;
    let mut app = app();
    let ctx = context(1.);
    let size = egui::vec2(1360., 860.);
    let before = app.current().session.document().clone();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let preset = app.registry.parse_line("junction-box").unwrap().0;
    assert_eq!(preset, Command::EquipmentPreset(Kind::JunctionBox));
    assert!(app.enabled(preset));
    app.invoke(preset, &[], Channel::CommandLine).unwrap();
    assert!(app.current().sketch.model_active());
    assert!(app.tool_active(preset));
    assert_eq!(
        app.active_architecture_category(),
        Some(Category::Electrical)
    );
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    let out = paint(&mut app, &ctx, size, vec![]);
    let settings = bounds(&out, "Placement settings").center();
    out.drop_without_applying_deltas();
    let out = click(&mut app, &ctx, size, settings);
    assert!(
        out.platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.value() == Some(Kind::JunctionBox.preset().name)),
        "The actual inspector name must use the chosen family"
    );
    let parent = bounds(&out, "Architecture").center();
    let root = click(&mut app, &ctx, size, parent);
    assert!(app.current().sketch.model_active());
    assert!(app.tool_active(preset));
    assert_eq!(app.current().session.document(), &before);
    let water = bounds(&root, "Water").center();
    click(&mut app, &ctx, size, water).drop_without_applying_deltas();
    assert!(app.current().sketch.model_active());
    assert_eq!(app.active_architecture_category(), Some(Category::Water));
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert!(!app.current().sketch.model_interaction_active());
    assert!(!app.tool_active(preset));
    assert_eq!(app.current().session.document(), &before);
    let stairs = app.registry.parse_line("stairs").unwrap().0;
    assert_eq!(stairs, Command::Modeling(ModelingTool::Stair));
    app.invoke(stairs, &[], Channel::CommandLine).unwrap();
    assert!(app.current().sketch.model_active());
    assert_eq!(app.active_architecture_category(), None);
    assert_eq!(
        app.registry.workspace(app.mode).tabs[app.tab].title,
        "Architecture"
    );
    assert_eq!(app.current().session.document(), &before);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
}

#[test]
fn saved_feature_edit_does_not_highlight_the_previous_creation_tool() {
    use crate::modeling::native_fixture::NativeBackend;
    let bytes = include_bytes!("../../../../examples/legacy/apartment.tcd");
    let project = multicad_core::project_file::read(
        &mut &bytes[..],
        multicad_core::project_file::FileLimits::default(),
        &multicad_core::project_file::supported_capabilities(),
    )
    .unwrap()
    .project;
    let before = project.document;
    let feature = multicad_core::model::walls(&before).next().unwrap().id;
    let mut app = app();
    *app.current_mut() = Project::new(before.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let ctx = context(1.);
    let size = egui::vec2(1100., 700.);
    let window = Command::Modeling(ModelingTool::Window);
    let wall = Command::Modeling(ModelingTool::Wall);
    app.invoke(window, &[], Channel::Ui).unwrap();
    assert!(app.tool_active(window));
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    let project = app.current_mut();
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
    assert_eq!(app.current().sketch.model_label(), "Feature edit");
    for _ in 0..3 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let output = paint(&mut app, &ctx, size, vec![]);
    let nodes = &output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes;
    for label in ["Window", "Wall"] {
        let selected = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.toggled())
                    .flatten()
            })
            .unwrap();
        assert_eq!(selected, egui::accesskit::Toggled::False, "{label}");
    }
    output.drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &before);
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(wall, &[], Channel::Ui).unwrap();
    assert!(app.tool_active(wall));
    assert!(!app.tool_active(window));
}

#[test]
fn library_browser_highlight_does_not_revive_a_cancelled_equipment_preset() {
    use crate::modeling::native_fixture::NativeBackend;
    use multicad_core::equipment::Kind;
    let mut app = app();
    app.set_model_backends(std::sync::Arc::new(|| Box::new(NativeBackend::new())));
    let ctx = context(1.);
    let size = egui::vec2(1360., 860.);
    let before = app.current().session.document().clone();
    let dishwasher = Command::EquipmentPreset(Kind::Dishwasher);
    let library = Command::Extension("library");
    let assert_selected = |out: &egui::FullOutput, label: &str, selected: bool| {
        let nodes = &out.platform_output.accesskit_update.as_ref().unwrap().nodes;
        let actual = nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.toggled())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing selectable ribbon control {label}"));
        assert_eq!(actual, egui::accesskit::Toggled::from(selected), "{label}");
    };
    app.invoke(dishwasher, &[], Channel::Ui).unwrap();
    for _ in 0..3 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", true);
    out.drop_without_applying_deltas();
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    app.invoke(library, &[], Channel::Ui).unwrap();
    for _ in 0..2 {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    }
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", false);
    assert_selected(&out, "Symbol library", true);
    out.drop_without_applying_deltas();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
    app.invoke(
        Command::ArchitectureCategory(Category::Water),
        &[],
        Channel::Ui,
    )
    .unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Symbol library", true);
    out.drop_without_applying_deltas();
    app.invoke(library, &[], Channel::Ui).unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Symbol library", false);
    out.drop_without_applying_deltas();
    assert!(!app.tool_active(dishwasher));
    assert!(!app.current().sketch.symbol_active());
    app.invoke(dishwasher, &[], Channel::Ui).unwrap();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert_selected(&out, "Dishwasher", true);
    assert_selected(&out, "Symbol library", false);
    out.drop_without_applying_deltas();
    app.invoke(Command::Discard, &[], Channel::Ui).unwrap();
    assert_eq!(app.current().session.document(), &before);
    assert_eq!(app.current().session.revision(), 0);
}
#[test]
fn the_wall_start_uses_coordinate_entry_before_model_shortcuts() {
    let mut app = app();
    *app.current_mut() = Project::new(Document::new("Wall keyboard start").unwrap()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: None,
        });
    let ctx = context(1.);
    let size = egui::vec2(1400., 2400.);
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    paint(
        &mut app,
        &ctx,
        size,
        vec![
            egui::Event::Text("100;200".into()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            },
        ],
    )
    .drop_without_applying_deltas();
    let out = paint(&mut app, &ctx, size, vec![]);
    assert!(app.current().sketch.model_active());
    assert!(control_bounds(&out, "Finish").is_some());
    let sketch = &app.current().sketch;
    let [x, y, _] = sketch
        .camera
        .project([100., 200., 0.], sketch.viewport_rect.unwrap());
    let corner = egui::pos2(x, y);
    assert!(
        out.shapes.iter().any(|entry| matches!(&entry.shape,
            egui::Shape::Rect(shape) if shape.rect.center().distance(corner) < 0.1
                && shape.rect.size() == egui::vec2(8., 8.)
                && shape.stroke.color == egui::Color32::from_rgb(64, 196, 255)
        )),
        "the viewport must mark the exact typed corner"
    );
    out.drop_without_applying_deltas();
    assert_eq!(app.current().session.revision(), 0);
}

#[test]
fn enter_and_escape_finish_or_cancel_the_wall_path_before_they_apply_or_discard_the_form() {
    let source = Document::new("Wall path keys").unwrap();
    let mut app = app();
    *app.current_mut() = Project::new(source.clone()).unwrap();
    app.set_model_backends(std::sync::Arc::new(|| {
        Box::new(crate::modeling::native_fixture::NativeBackend::new())
    }));
    app.tab = app
        .registry
        .workspace(Mode::Model)
        .tabs
        .iter()
        .position(|tab| tab.title == "Architecture")
        .unwrap();
    app.current_mut()
        .sketch
        .restore_architecture_view(crate::architecture_view::Recall {
            plan: true,
            level: None,
        });
    let ctx = context(1.);
    let size = egui::vec2(1400., 2400.);
    let key = |app: &mut Application, key: egui::Key| {
        paint(
            app,
            &ctx,
            size,
            vec![egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        )
        .drop_without_applying_deltas();
        paint(app, &ctx, size, vec![])
    };
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    // Wall starts drawing at once (CAD-427): no seeded wall, the path's
    // Finish control is shown before any click.
    let out = paint(&mut app, &ctx, size, vec![]);
    assert!(control_bounds(&out, "Finish").is_some());
    out.drop_without_applying_deltas();
    // Two viewport clicks place the corners of a new path.
    let viewport = app
        .current()
        .sketch
        .viewport_rect
        .expect("painted viewport");
    let points = [
        viewport.center() + egui::vec2(-150., 40.),
        viewport.center() + egui::vec2(150., 40.),
    ];
    for at in points {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    // Enter finishes the path; the form stays open and nothing is applied.
    let out = key(&mut app, egui::Key::Enter);
    assert!(app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &source);
    assert!(control_bounds(&out, "Draw in viewport").is_some());
    assert!(control_bounds(&out, "Finish").is_none());
    out.drop_without_applying_deltas();
    app.invoke(Command::Preview, &[], Channel::Ui).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while !app
        .current()
        .sketch
        .model_can_apply(&app.current().session, &app.current().resources)
    {
        paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
        assert!(
            std::time::Instant::now() < deadline,
            "native wall preview timed out"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    app.invoke(Command::Apply, &[], Channel::Ui).unwrap();
    let document = app.current().session.document().clone();
    let wall = multicad_core::model::walls(&document).next().unwrap();
    let path = multicad_core::model::read_wall(&document, wall.id)
        .unwrap()
        .path;
    assert_eq!(path.len(), 2);
    assert_ne!(
        path,
        vec![
            [
                multicad_core::model::length(0.),
                multicad_core::model::length(0.)
            ],
            [
                multicad_core::model::length(4000.),
                multicad_core::model::length(0.)
            ]
        ],
        "the clicked corners replaced the seeded path"
    );
    // Escape while drawing ends the chain (CAD-427): the placed segment is
    // kept, the form stays open and nothing is applied.
    app.invoke(Command::Modeling(ModelingTool::Wall), &[], Channel::Ui)
        .unwrap();
    paint(&mut app, &ctx, size, vec![]).drop_without_applying_deltas();
    for at in points {
        click(&mut app, &ctx, size, at).drop_without_applying_deltas();
    }
    let out = key(&mut app, egui::Key::Escape);
    assert!(
        app.current().sketch.model_active(),
        "the wall form stays open"
    );
    assert!(control_bounds(&out, "Draw in viewport").is_some());
    out.drop_without_applying_deltas();
    let Some(crate::modeling::ModelRequest::Wall(kept)) = app
        .current()
        .sketch
        .model_for_tests()
        .request_for_tests(&app.current().session)
    else {
        panic!("wall request")
    };
    // Applying the first wall refits the view, so compare corner counts:
    // both clicked corners of the new chain are kept.
    assert_eq!(kept.wall.path.len(), 2, "Escape kept the placed segment");
    assert_ne!(kept.wall.path[0], kept.wall.path[1]);
    assert_eq!(app.current().session.document(), &document);
    // Idle, Escape is no longer the path's; the form's own cancel then
    // discards the open form without touching the document.
    assert_eq!(
        app.current_mut()
            .sketch
            .model_outline_key(crate::modeling::OutlineKey::Cancel),
        None
    );
    app.current_mut().sketch.cancel();
    assert!(!app.current().sketch.model_active());
    assert_eq!(app.current().session.document(), &document);
}

#[test]
fn equipment_catalog_and_inspector_change_furniture_and_lift_variants_before_apply() {
    use super::ui_harness::Harness;
    use multicad_core::equipment::{self, Kind};
    let (source, _, _, _) = crate::architecture_view::tests::building();
    let mut h = Harness::new(source.document().clone());
    h.ctx.all_styles_mut(|style| style.animation_time = 0.);
    for label in ["Architecture", "Add Equipment", "Bath & kitchen"] {
        h.click_label(label);
    }
    let fixtures = h.texts();
    for label in ["Kitchen sink", "Bathtub", "Shower"] {
        assert!(
            fixtures.iter().any(|text| text == label),
            "{label}: {fixtures:?}"
        );
    }
    h.click_label("Cancel");
    for label in ["Furniture", "Bed", "Wide · 1800 mm"] {
        h.click_label(label);
    }
    assert!(h.app.tool_active(Command::EquipmentPreset(Kind::Bed)));
    h.key(egui::Key::Escape);
    for label in ["Table for 2", "6"] {
        h.click_label(label);
    }
    assert!(
        h.app
            .tool_active(Command::EquipmentPreset(Kind::DiningTableSix))
    );
    h.key(egui::Key::Escape);
    for label in [
        "Lifts",
        "Hydraulic lift",
        "Side counterweight",
        "Front and rear",
    ] {
        h.click_label(label);
    }
    assert!(
        h.app
            .tool_active(Command::EquipmentPreset(Kind::LiftCounterweightThrough))
    );
    h.type_into_field_and_enter("Depth", "1900");
    h.app.submit_line("at 1000 2000".into());
    assert!(!h.app.message_error);
    h.until("through lift preview", |app| {
        let p = app.current();
        p.sketch.model_can_apply(&p.session, &p.resources)
    });
    assert_eq!(h.revision(), 0);
    h.click_label("Apply");
    h.until("lift placement", |app| {
        app.current().session.revision() == 1
    });
    let s = &h.app.current().session;
    let placed = s
        .document()
        .entities()
        .find_map(|e| {
            equipment::resolve(s.document(), s.parameters(), e.id)
                .ok()
                .flatten()
        })
        .expect("placed lift");
    assert_eq!(placed.template.kind, Kind::LiftCounterweightThrough);
    assert_eq!(placed.size_mm, [1950., 1900., 2400.]);
}

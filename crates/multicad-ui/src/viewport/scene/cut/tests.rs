use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Definition, Entity, Mutation},
    model::{
        self, BodyOutput, LayeredWallTypeDefinition, NewType, NewTypeKind, PrimitiveParameters,
        PrimitiveRequest, WallChange, WallDefinition, WallLayer, WallLayerKind, WallLayerReference,
        WallLayerStack, WallRequest, length,
    },
};

pub(in crate::viewport) fn room() -> (Session, Arc<Scene>, [EntityId; 4]) {
    let material = |name, pattern, ink| {
        Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [180, 180, 180, 255],
                section_hatch: Some(Definition {
                    type_id: "materials.hatch.inline".into(),
                    schema_version: 1,
                    data: serde_json::to_value(HatchStyle {
                        pattern,
                        color_rgb: Some(ink),
                        ..Default::default()
                    })
                    .unwrap(),
                }),
            },
        )
    };
    let brick = material("Brick", HatchPattern::Brick, [150, 50, 30]);
    let lining = material("Lining", HatchPattern::Cross, [30, 60, 150]);
    let doc = Document::new("Living room")
        .unwrap()
        .edited(&[
            Mutation::Insert(brick.clone()),
            Mutation::Insert(lining.clone()),
        ])
        .unwrap();
    let mut session = Session::new(doc).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let ty = NewType::new(
        "Exterior",
        NewTypeKind::LayeredWall(LayeredWallTypeDefinition {
            layers: WallLayerStack {
                layers: [(brick.id, 140.), (lining.id, 60.)]
                    .into_iter()
                    .map(|(material, width)| WallLayer {
                        id: EntityId::new(),
                        name: "Layer".into(),
                        role: None,
                        construction: WallLayerKind::Solid {
                            material,
                            thickness: length(width),
                        },
                    })
                    .collect(),
            },
            height: length(2500.),
            reference: WallLayerReference::Center,
        }),
    );
    let wall = WallRequest::new(
        "Living room walls",
        WallDefinition {
            route: None,
            tilt_deg: 0.,
            stair_cut: None,
            automatic_slab: false,
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type: ty.id,
            layer_placement: Some(Default::default()),
            path: [[0., 0.], [4000., 0.], [4000., 3000.], [0., 3000.]]
                .map(|p| p.map(length))
                .into(),
            closed: true,
            level: None,
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let p = model::prepare_wall_change(&session, 0, actor(), &[ty], &WallChange::Create(&wall))
        .unwrap();
    session.commit(p.prepared).unwrap();
    let [floor, ceiling, cabinet] = [
        ("Floor", [0., 0., -50.], [4000., 3000., 50.]),
        ("Ceiling", [0., 0., 2500.], [4000., 3000., 100.]),
        ("Bookcase", [500., 500., 0.], [800., 350., 2100.]),
    ]
    .map(|(name, origin, size)| {
        let r = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: size.map(length),
                frame: model::PrimitiveFrame {
                    origin: origin.map(length),
                    ..Default::default()
                },
            },
        );
        let p = model::prepare_primitive(&session, session.revision(), actor(), &r).unwrap();
        session.commit(p.prepared).unwrap();
        r.body
    });
    let model = multicad_model::Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap();
    let mut scene =
        crate::modeling::native_fixture::scene(session.document(), model.snapshot(), 1).unwrap();
    // The test backend gives every instance the same blue. Give the bookcase
    // and floor distinct display colors so a GPU readback can detect both.
    for i in Arc::make_mut(&mut Arc::make_mut(&mut scene).instances) {
        if i.id == cabinet {
            i.color = [215, 164, 92, 255];
        }
        if i.id == floor {
            i.color = [193, 203, 202, 255];
        }
    }
    (session, scene, [wall.body, floor, ceiling, cabinet])
}

#[test]
fn living_room_keeps_tall_furniture_and_fills_each_layer_independently() {
    let (session, source, [walls, floor, ceiling, cabinet]) = room();
    let before = session.document().clone();
    let plane = SectionPlane::new([0., 0., -1.], -1200.).unwrap();
    let view = source
        .sectioned(&before, plane, Some(&[walls, ceiling].into()))
        .unwrap();
    assert_eq!(view.instances.len(), 3);
    assert!(!view.displays_instance(ceiling));
    for id in [floor, cabinet] {
        let i = source.instances.iter().find(|i| i.id == id).unwrap();
        assert!(Arc::ptr_eq(
            view.display_geometry(i),
            source.display_geometry(i)
        ));
    }
    let top = Ray::new([800., 600., 3000.], [0., 0., -1.]).unwrap();
    assert_eq!(source.pick_face(top).unwrap().instance, ceiling);
    let pick = view.pick_face(top).unwrap();
    assert_eq!(pick.instance, cabinet);
    assert!((pick.point_mm[2] - 2100.).abs() < 1e-6);
    let mesh = &view.cut_meshes[&walls];
    assert!(mesh.vertices.iter().all(|v| v[2] <= 1200.02));
    for color in [[150, 50, 30, 255], [30, 60, 150, 255], [28, 33, 40, 255]] {
        let count = mesh
            .triangle_faces
            .iter()
            .filter(|&&face| face >= CAP && mesh.face_color(face) == Some(color))
            .count();
        assert!(
            count > 10,
            "Missing strokes for {color:?} in {:?}",
            mesh.face_colors
        );
    }
    assert!(
        view.pick_face(Ray::new([800., 0., 3000.], [0., 0., -1.]).unwrap())
            .is_none(),
        "generated cap cannot be picked as a model face"
    );
    let all = source.sectioned(&before, plane, None).unwrap();
    assert!(all.cut_meshes.contains_key(&cabinet));
    assert!(!all.displays_instance(ceiling));
    let reverse = source
        .sectioned(
            &before,
            SectionPlane::new([0., 0., 1.], 1200.).unwrap(),
            None,
        )
        .unwrap();
    assert!(reverse.displays_instance(ceiling));
    assert!(!reverse.displays_instance(floor));
    assert_eq!(source.instances.len(), 4);
    assert!(source.cut_meshes.is_empty());
    assert_eq!(session.document(), &before);
}

#[test]
fn nested_assembly_cuts_only_the_selected_occurrence_and_retains_its_twin() {
    let mut s = Session::new(Document::new("Repeated cabinets").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let box_request = PrimitiveRequest::new(
        "Shelf",
        PrimitiveParameters::Box {
            size: [10., 10., 10.].map(length),
            frame: Default::default(),
        },
    );
    s.commit(
        model::prepare_primitive(&s, 0, actor(), &box_request)
            .unwrap()
            .prepared,
    )
    .unwrap();
    let place = |s: &mut Session, component, x, z| {
        let p = model::ComponentPlacementRequest::new(
            component,
            model::NumericTransform {
                translation: [x, 0., z].map(length),
                ..Default::default()
            },
        );
        s.commit(
            model::prepare_place_component(s, s.revision(), actor(), &p)
                .unwrap()
                .prepared,
        )
        .unwrap();
        p.instance
    };
    let assemble = |s: &mut Session, members: Vec<EntityId>, parts| {
        let r = model::AssemblyRequest::new("Set", members, parts);
        s.commit(
            model::prepare_assembly(s, s.revision(), actor(), &r)
                .unwrap()
                .prepared,
        )
        .unwrap();
        r.assembly
    };
    let first = place(&mut s, box_request.body, 0., 0.);
    let second = place(&mut s, box_request.body, 20., 0.);
    let pair = assemble(&mut s, vec![first, second], vec![box_request.body]);
    let low = place(&mut s, pair, 0., 0.);
    let high = place(&mut s, pair, 0., 15.);
    let root = assemble(&mut s, vec![low, high], vec![]);
    let placed = place(&mut s, root, 100., 0.);
    let model = multicad_model::Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    let source = crate::modeling::native_fixture::scene(s.document(), model.snapshot(), 1).unwrap();
    let ray = |x| Ray::new([x, 5., 50.], [0., 0., -1.]).unwrap();
    let view = |scope: BTreeSet<_>, height: f64| {
        source
            .sectioned(
                s.document(),
                SectionPlane::new([0., 0., -1.], -height).unwrap(),
                Some(&scope),
            )
            .unwrap()
    };
    let cut = view([high].into(), 20.);
    assert!(cut.cut_meshes.contains_key(&placed));
    for x in [105., 125.] {
        assert!(cut.pick_face(ray(x)).is_none());
        assert_eq!(
            view([low].into(), 5.).pick_face(ray(x)).unwrap().point_mm[2],
            25.
        );
        assert_eq!(
            view([high].into(), 15.).pick_face(ray(x)).unwrap().point_mm[2],
            10.
        );
    }
    let cut = view([first].into(), 20.);
    assert!(cut.pick_face(ray(105.)).is_none());
    assert_eq!(cut.pick_face(ray(125.)).unwrap().point_mm[2], 25.);
    for id in [root, placed, pair] {
        let cut = view([id].into(), 5.);
        assert!(cut.pick_face(ray(105.)).is_none());
        assert!(cut.pick_face(ray(125.)).is_none());
    }
}

#[test]
fn horizontal_patterns_keep_their_axis_and_dense_symbol_fills_stay_bounded() {
    let a = CutFrame::new([0., 0., 1.], 20.);
    let b = CutFrame::new([0., 0., -1.], -20.);
    assert_eq!(a.project([8., 9., 20.]), [8., 9.]);
    assert_eq!(b.project([8., 9., 20.]), [8., 9.]);
    let boundary = [
        [[0., 0.], [4000., 0.]],
        [[4000., 0.], [4000., 4000.]],
        [[4000., 4000.], [0., 4000.]],
        [[0., 4000.], [0., 0.]],
    ];
    let mut mesh = Geometry::new_deferred(
        EntityId::new(),
        vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]],
        vec![0, 1, 2],
        vec![0],
        Default::default(),
    )
    .unwrap();
    let mut budget = hatch::Budget::default();
    a.cap(
        &mut mesh,
        &boundary,
        Some(HatchStyle {
            pattern: HatchPattern::None,
            ..Default::default()
        }),
        32.,
        &mut budget,
    )
    .unwrap();
    assert!(
        !mesh.triangle_faces.contains(&(CAP + 1)),
        "Explicit No hatch should suppress the fallback"
    );
    for pattern in [
        HatchPattern::Grass,
        HatchPattern::Concrete,
        HatchPattern::SmallCrosses,
    ] {
        let count = mesh.indices.len();
        a.cap(
            &mut mesh,
            &boundary,
            Some(HatchStyle {
                pattern,
                ..Default::default()
            }),
            32.,
            &mut budget,
        )
        .unwrap();
        assert!(mesh.indices.len() - count > 3000);
    }
}

#[test]
fn linden_house_hatches_walls_and_slabs_without_filling_stairwell() {
    use multicad_core::project_file;
    let doc = project_file::read(
        &mut &include_bytes!("../../../../../../examples/house.tcd")[..],
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let model = multicad_model::Compiler::default()
        .compile(&doc, 0)
        .unwrap();
    let scene = crate::modeling::native_fixture::scene(&doc, model.snapshot(), 1).unwrap();
    let inspect = |body, axis: usize, coordinate: f64, sign: f64| {
        let mut normal = [0.; 3];
        normal[axis] = sign;
        let plane = SectionPlane::new(normal, coordinate * sign).unwrap();
        let view = scene.sectioned(&doc, plane, None).unwrap();
        let cut = &view.cut_meshes[&body];
        let mut lines = 0;
        let mut area = 0.;
        for (&face, tri) in cut
            .triangle_faces
            .iter()
            .zip(cut.indices.as_chunks::<3>().0)
        {
            if face < CAP {
                continue;
            }
            let [a, b, c] = tri.map(|i| cut.vertices[i as usize]);
            match cut.face_color(face) {
                Some([48, 54, 60, 255]) => {
                    lines += 1;
                    assert!((a[axis] - coordinate) * sign < 0.);
                }
                Some([238, 235, 223, 255]) => {
                    area += 0.5 * cross(sub(b, a), sub(c, a))[axis].abs();
                }
                _ => {}
            }
        }
        assert!(
            lines > if axis == 2 { 50 } else { 20 },
            "Missing section hatch along axis {axis} at {coordinate} mm"
        );
        area
    };
    let walls = model::walls(&doc)
        .map(|w| model::read_wall(&doc, w.id).unwrap())
        .find(|w| {
            w.closed
                && model::read_level(&doc, w.level.unwrap()).unwrap().elevation == length(4000.)
        })
        .unwrap();
    let slab = model::slabs(&doc)
        .map(|s| model::read_slab(&doc, s.id).unwrap())
        .find(|s| Some(s.level) == walls.level)
        .unwrap();
    let expected = model.solid(slab.output.body).unwrap().volume_mm3().unwrap() / 300.;
    for sign in [-1., 1.] {
        let area = inspect(slab.output.body, 2, 3850., sign);
        assert!((area - expected).abs() < 1., "Stair opening area mismatch");
        inspect(walls.output.body, 2, 5200., sign);
        // The narrow X cut passes through the stairwell. The Y cut spans the slab.
        for (axis, coordinate, width) in [(0, 6140., 5740.), (1, 4260., 12300.)] {
            let area = inspect(slab.output.body, axis, coordinate, sign);
            assert!((area - width * 300.).abs() < 1.);
        }
    }
}

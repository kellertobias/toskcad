use super::*;
use model::{CeilingDefinition, CeilingGrid, CeilingRecess};

#[test]
fn ceiling_tracks_room_floor_and_slab_and_sections_cut_tiles_and_recess() {
    let mut s = Session::new(Document::new("Ceiling").unwrap()).unwrap();
    let ground = level(&mut s, "Room", 100.);
    let (wall_type, p) = model::prepare_wall_type(
        &s,
        s.revision(),
        actor(),
        "Partition",
        &WallTypeDefinition {
            thickness: length(200.),
            height: length(2800.),
            justification: Justification::Center,
            material: None,
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let wall = commit(&mut s, |s| {
        model::prepare_wall(
            s,
            s.revision(),
            actor(),
            &WallRequest::new(
                "Studio",
                WallDefinition {
                    route: None,
                    tilt_deg: 0.,
                    stair_cut: None,
                    automatic_slab: false,
                    layer_placement: None,
                    output: BodyOutput {
                        body: EntityId::new(),
                    },
                    wall_type,
                    path: vec![
                        pt(0., 0.),
                        pt(3200., 0.),
                        pt(3200., 1400.),
                        pt(2000., 1400.),
                        pt(2000., 2600.),
                        pt(0., 2600.),
                    ],
                    closed: true,
                    level: Some(ground),
                    base_z: length(0.),
                    thickness: None,
                    height: None,
                    justification: None,
                    openings: vec![],
                    cutouts: vec![],
                },
            ),
        )
        .unwrap()
    });
    let body = EntityId::new();
    let mut c = CeilingDefinition {
        output: BodyOutput { body },
        level: ground,
        walls: vec![wall],
        distance: length(2350.),
        upper_slab: None,
        grid: None,
        recess: None,
    };
    let room = c.resolve(s.document(), s.parameters()).unwrap().room;
    assert_eq!(
        model::ceiling_upper_slab(s.document(), s.parameters(), ground, &room),
        None
    );
    let id = commit(&mut s, |s| {
        model::prepare_ceiling(s, s.revision(), actor(), None, "Finish", &c).unwrap()
    });
    let initial = compile(&s);
    let plain = &initial.snapshot().shapes[&id];
    near(plain.bounds.min[2], 2450., 1e-5);
    near(
        plain.volume_mm3,
        (3000. * 1200. + 1800. * 1200.) * 12.,
        1e-3,
    );
    let mut floor = model::read_level(s.document(), ground).unwrap();
    floor.elevation = length(150.);
    s.commit(model::prepare_level_edit(&s, s.revision(), actor(), ground, &floor).unwrap())
        .unwrap();
    near(
        compile(&s).snapshot().shapes[&id].bounds.min[2],
        2500.,
        1e-5,
    );
    let mut w = model::read_wall(s.document(), wall).unwrap();
    w.path[1] = pt(3400., 0.);
    w.path[2] = pt(3400., 1400.);
    s.commit(
        model::prepare_wall_edit(&s, s.revision(), actor(), wall, &w)
            .unwrap()
            .prepared,
    )
    .unwrap();
    near(
        compile(&s).snapshot().shapes[&id].bounds.max[0],
        3300.,
        1e-5,
    );
    // The two arms contain 16 × 6 and 9 × 6 full modules. A second
    // compound batch must preserve every tile's distinct source identity.
    c.grid = Some(CeilingGrid {
        size: pt(200., 200.),
        offset: pt(0., 0.),
    });
    commit(&mut s, |s| {
        model::prepare_ceiling(s, s.revision(), actor(), Some(id), "Dense grid", &c).unwrap()
    });
    let tiled = compile(&s);
    let shape = &tiled.snapshot().shapes[&id];
    assert_eq!(shape.solid_count, 150);
    near(shape.volume_mm3, 150. * 198. * 198. * 12., 1e-3);
    let topology = tiled.solid(id).unwrap().topology_snapshot(id, 0).unwrap();
    let members = topology
        .elements
        .iter()
        .flat_map(|e| &e.origins)
        .filter(|o| o.source == id)
        .filter_map(|o| o.role.strip_prefix("member/"))
        .map(|s| s.parse::<usize>().unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(members, (0..150).collect());
    let upper = level(&mut s, "Upper", 3150.);
    let slab_body = EntityId::new();
    let slab = commit(&mut s, |s| {
        model::prepare_slab(
            s,
            s.revision(),
            actor(),
            "Upper slab",
            &SlabDefinition {
                output: BodyOutput { body: slab_body },
                level: upper,
                kind: SlabKind::Slab,
                outline: vec![pt(0., 0.), pt(3500., 0.), pt(3500., 2700.), pt(0., 2700.)],
                room_walls: vec![],
                holes: vec![],
                thickness: None,
                pedestal: None,
            },
            None,
        )
        .unwrap()
    });
    c.upper_slab = model::ceiling_upper_slab(s.document(), s.parameters(), ground, &room);
    assert_eq!(c.upper_slab, Some(slab));
    c.distance = length(300.);
    c.grid = Some(CeilingGrid {
        size: pt(600., 600.),
        offset: pt(65., 35.),
    });
    let mut volume = 0.;
    for gap in [15., 120.] {
        c.recess = Some(CeilingRecess {
            width: length(gap),
            depth: length(70.),
        });
        let resolved = c.resolve(s.document(), s.parameters()).unwrap();
        assert!(resolved.field.contains(&[1900. - gap, 1300. - gap]));
        commit(&mut s, |s| {
            model::prepare_ceiling(s, s.revision(), actor(), Some(id), "Finish", &c).unwrap()
        });
        let model = compile(&s);
        let shape = &model.snapshot().shapes[&id];
        near(shape.bounds.min[2], 2650., 1e-5);
        near(shape.bounds.max[2], 2732., 1e-5);
        assert_ne!(volume, shape.volume_mm3);
        volume = shape.volume_mm3;
    }
    let mut upstairs = model::read_level(s.document(), upper).unwrap();
    upstairs.slab_thickness = length(250.);
    s.commit(model::prepare_level_edit(&s, s.revision(), actor(), upper, &upstairs).unwrap())
        .unwrap();
    c.grid = Some(CeilingGrid {
        size: pt(625., 500.),
        offset: pt(-25., 75.),
    });
    commit(&mut s, |s| {
        model::prepare_ceiling(s, s.revision(), actor(), Some(id), "Finish", &c).unwrap()
    });
    assert_ne!(volume, compile(&s).snapshot().shapes[&id].volume_mm3);
    let mut page = Page::new("A");
    let view = EntityId::new();
    page.views.push(DrawingView {
        id: view,
        name: "Service void".into(),
        source: ViewSource::Model {
            entities: vec![body, slab_body],
        },
        frame: ReferenceFrame {
            origin_mm: [0., 500., 0.],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        },
        kind: ViewKind::Section {
            offset_mm: 0.,
            range: SectionRange::SectionOnly,
            window: SectionWindow::default(),
        },
        position_mm: [30., 40.],
        scale: Scale {
            numerator: 1,
            denominator: 50,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    });
    let (_, p) = prepare_create(&s, s.revision(), actor(), "Ceiling section", Some(page)).unwrap();
    s.commit(p).unwrap();
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let doc = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(model::read_ceiling(&doc, id).unwrap(), c);
    let eval = Compiler::default()
        .compile(&doc, 0)
        .unwrap()
        .drawings(&doc, 0, &DrawingProviders::default())
        .unwrap();
    let ViewEvaluation::Ready { vectors, .. } = &eval.views[&view] else {
        panic!("{:?}", eval.views[&view])
    };
    for z in [2600., 2612., 2670., 2682., 2900.] {
        assert!(
            vectors
                .iter()
                .filter(|v| v.role == VectorRole::Section)
                .flat_map(|v| &v.preview_mm)
                .any(|p| (p[1] - z).abs() < 0.001),
            "missing section at {z}"
        );
    }
    c.recess = Some(CeilingRecess {
        width: length(1000.),
        depth: length(25.),
    });
    assert!(c.resolve(&doc, s.parameters()).is_err());
}

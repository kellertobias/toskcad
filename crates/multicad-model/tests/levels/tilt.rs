use super::*;
use multicad_precision::PortableMath as _;

#[test]
fn signed_wall_tilt_moves_only_the_top_and_survives_sections_and_reopen() {
    let mut s = Session::new(Document::new("Inclined walls").unwrap()).unwrap();
    let ground = level(&mut s, "First", 3000.);
    let (wall_type, p) = model::prepare_wall_type(
        &s,
        s.revision(),
        actor(),
        "Solid wall",
        &WallTypeDefinition {
            thickness: length(200.),
            height: length(2800.),
            justification: Justification::Center,
            material: None,
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let mut records = vec![];
    for (name, tilt_deg) in [("Vertical", 0.), ("Left", 15.), ("Right", -15.)] {
        let request = WallRequest::new(
            name,
            WallDefinition {
                tilt_deg,
                route: None,
                stair_cut: None,
                automatic_slab: false,
                layer_placement: None,
                output: BodyOutput {
                    body: EntityId::new(),
                },
                wall_type,
                path: vec![pt(0., 0.), pt(4000., 0.)],
                closed: false,
                level: Some(ground),
                base_z: length(40.),
                thickness: None,
                height: None,
                justification: None,
                openings: vec![],
                cutouts: vec![],
            },
        );
        let id = commit(&mut s, |s| {
            model::prepare_wall(s, s.revision(), actor(), &request).unwrap()
        });
        let source = model::read_wall(s.document(), id).unwrap();
        let data = serde_json::to_value(&source).unwrap();
        assert_eq!(data.get("tilt_deg").is_some(), tilt_deg != 0.);
        assert_eq!(
            serde_json::from_value::<WallDefinition>(data).unwrap(),
            source
        );
        let mut page = Page::new(name);
        let view = EntityId::new();
        page.views.push(DrawingView {
            id: view,
            name: name.into(),
            source: ViewSource::Model {
                entities: vec![request.body],
            },
            frame: ReferenceFrame {
                origin_mm: [2000., 0., 0.],
                u: [0., 1., 0.],
                v: [0., 0., 1.],
            },
            kind: ViewKind::Section {
                offset_mm: 0.,
                range: SectionRange::SectionOnly,
                window: SectionWindow::default(),
            },
            position_mm: [100., 40.],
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
        let (_, p) = prepare_create(&s, s.revision(), actor(), name, Some(page)).unwrap();
        s.commit(p).unwrap();
        records.push((id, source, view));
    }
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let file = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let mut s = Session::new(file.project.document).unwrap();
    let verify = |s: &Session, id: EntityId, wall: &WallDefinition, view: EntityId, height: f64| {
        assert_eq!(&model::read_wall(s.document(), id).unwrap(), wall);
        let m = compile(s);
        let snap = m.snapshot();
        let shape = &snap.shapes[&id];
        let shift = height * wall.tilt_deg.to_radians().portable_tan();
        near(shape.volume_mm3, 4000. * 200. * height, 0.01);
        near(shape.bounds.min[2], 3040., 1e-5);
        near(shape.bounds.max[2], 3040. + height, 1e-5);
        near(shape.bounds.min[1], -100. + shift.min(0.), 1e-5);
        near(shape.bounds.max[1], 100. + shift.max(0.), 1e-5);
        let eval = m
            .drawings(s.document(), s.revision(), &Default::default())
            .unwrap();
        let ViewEvaluation::Ready { vectors, .. } = &eval.views[&view] else {
            panic!("{:?}", eval.views[&view])
        };
        let ends: Vec<_> = vectors
            .iter()
            .filter(|v| v.source == wall.output.body && v.role == VectorRole::Section)
            .flat_map(|v| &v.preview_mm)
            .collect();
        for (z, offset) in [(3040., 0.), (3040. + height, shift)] {
            for side in [-100., 100.] {
                assert!(
                    ends.iter()
                        .any(|p| (p[0] - offset - side).abs() < 0.001 && (p[1] - z).abs() < 0.001),
                    "{ends:?}"
                );
            }
        }
    };
    for (id, source, view) in &records {
        verify(&s, *id, source, *view, 2800.)
    }
    let (id, mut wall, view) = records.pop().unwrap();
    wall.height = Some(length(3200.));
    for tilt in [22., 0.] {
        wall.tilt_deg = tilt;
        commit(&mut s, |s| {
            model::prepare_wall_edit(s, s.revision(), actor(), id, &wall).unwrap()
        });
        verify(&s, id, &wall, view, 3200.);
    }
    for tilt in [-90., 90., f64::NAN] {
        wall.tilt_deg = tilt;
        assert!(model::prepare_wall_edit(&s, s.revision(), actor(), id, &wall).is_err());
    }
    wall.tilt_deg = 10.;
    wall.path.push(pt(4000., 5000.));
    assert!(model::prepare_wall_edit(&s, s.revision(), actor(), id, &wall).is_err());
}

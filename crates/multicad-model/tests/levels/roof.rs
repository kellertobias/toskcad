use super::*;
use multicad_precision::PortableMath as _;

#[test]
fn roof_footprints_survive_pitch_drawings_reopen_and_edit() {
    let mut s = Session::new(Document::new("Roof examples").unwrap()).unwrap();
    let ground = level(&mut s, "Ground", 0.);
    let upper = level(&mut s, "Eaves", 3000.);
    let mut saved = vec![];
    let mut views = vec![];
    for (name, pitch) in [("Flat", 0.), ("Single slope", 30.)] {
        let body = EntityId::new();
        let roof = model::RoofDefinition {
            output: BodyOutput { body },
            level: upper,
            offset: length(120.),
            thickness: length(180.),
            pitch: model::angle(pitch),
            direction: model::angle(0.),
            outline: vec![
                pt(0., 0.),
                pt(4000., 0.),
                pt(4000., 1000.),
                pt(2000., 1000.),
                pt(2000., 3000.),
                pt(0., 3000.),
            ],
        };
        let id = commit(&mut s, |s| {
            model::prepare_roof(s, s.revision(), actor(), None, name, &roof).unwrap()
        });
        let rise = 4000. * pitch.to_radians().portable_tan();
        let m = compile(&s);
        let snap = m.snapshot();
        let shape = &snap.shapes[&id];
        near(shape.volume_mm3, 8e6 * 180., 0.01);
        near(shape.bounds.min[2], 3120., 1e-5);
        near(shape.bounds.max[2], 3300. + rise, 1e-5);
        near(shape.bounds.max[0], 4000., 1e-5);
        near(shape.bounds.max[1], 3000., 1e-5);
        saved.push((id, roof));
        for (i, kind) in [
            ViewKind::Projection,
            ViewKind::Projection,
            ViewKind::Section {
                offset_mm: 0.,
                range: SectionRange::SectionOnly,
                window: SectionWindow::default(),
            },
        ]
        .into_iter()
        .enumerate()
        {
            let view = EntityId::new();
            let mut page = Page::new(name);
            page.views.push(DrawingView {
                id: view,
                name: name.into(),
                source: ViewSource::Model {
                    entities: vec![body],
                },
                frame: ReferenceFrame {
                    origin_mm: if i == 2 { [0., 500., 0.] } else { [0.; 3] },
                    u: [1., 0., 0.],
                    v: if i == 0 { [0., 1., 0.] } else { [0., 0., 1.] },
                },
                kind,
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
            let (_, p) = prepare_create(
                &s,
                s.revision(),
                actor(),
                &format!("{name} {i}"),
                Some(page),
            )
            .unwrap();
            s.commit(p).unwrap();
            views.push((view, body, i, rise));
        }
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
    let m = compile(&s);
    let eval = m
        .drawings(s.document(), s.revision(), &Default::default())
        .unwrap();
    for (view, body, i, rise) in views {
        let ViewEvaluation::Ready { vectors, .. } = &eval.views[&view] else {
            panic!("{:?}", eval.views[&view])
        };
        let points: Vec<_> = vectors
            .iter()
            .filter(|v| {
                v.source == body
                    && v.role
                        == if i == 2 {
                            VectorRole::Section
                        } else {
                            VectorRole::Visible
                        }
            })
            .flat_map(|v| &v.preview_mm)
            .collect();
        let found = |x: f64, y: f64| {
            points
                .iter()
                .any(|p| (p[0] - x).abs() < 0.001 && (p[1] - y).abs() < 0.001)
        };
        if i == 0 {
            assert!(found(2000., 1000.) && found(4000., 0.), "{points:?}");
        } else {
            assert!(
                found(0., 3120.) && found(4000., 3300. + rise),
                "view {i} {points:?}"
            );
        }
    }
    for (id, mut roof) in saved {
        assert_eq!(model::read_roof(s.document(), id).unwrap(), roof);
        roof.level = ground;
        roof.outline = vec![pt(0., 0.), pt(0., 2000.), pt(3000., 2000.), pt(3000., 0.)];
        roof.thickness = length(250.);
        roof.direction = model::angle(90.);
        roof.pitch = model::angle(45.);
        assert_eq!(
            commit(&mut s, |s| model::prepare_roof(
                s,
                s.revision(),
                actor(),
                Some(id),
                "Roof",
                &roof
            )
            .unwrap()),
            id
        );
        let m = compile(&s);
        let snap = m.snapshot();
        near(snap.shapes[&id].bounds.max[2], 2370., 1e-5);
        near(snap.shapes[&id].volume_mm3, 1.5e9, 0.01);
        let reject = |r: &model::RoofDefinition| {
            assert!(model::prepare_roof(&s, s.revision(), actor(), Some(id), "Roof", r).is_err())
        };
        let mut bad = roof.clone();
        bad.pitch = model::angle(90.);
        reject(&bad);
        bad = roof.clone();
        bad.thickness = length(0.);
        reject(&bad);
        bad = roof.clone();
        bad.outline.swap(0, 1);
        reject(&bad);
        assert_eq!(model::read_roof(s.document(), id).unwrap(), roof);
    }
}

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

#[test]
fn pitched_roof_partitions_rectangles_and_keeps_covering_on_the_deck() {
    use model::RoofShape::*;
    use multicad_core::{
        document::{Entity, EntityData},
        parameters::BoundExpression,
    };
    let mut doc = Document::new("Roof assemblies").unwrap();
    let mut material = |name: &str| {
        let entity = Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: [170, 180, 185, 255],
                section_hatch: None,
            },
        );
        let id = entity.id;
        doc.insert(entity).unwrap();
        id
    };
    let deck = material("Deck");
    let metal = material("Metal");
    doc.insert(Entity::new(
        "deckDepth",
        EntityData::Parameter {
            expression: "26".into(),
            unit: "mm".into(),
            exposed: true,
            inputs: vec![],
        },
    ))
    .unwrap();
    let mut s = Session::new(doc).unwrap();
    let level = level(&mut s, "Loft", 7000.);
    for (shape, w, h, n) in [
        (Gable, 4000., 8000., 2),
        (Hip, 6000., 6000., 4),
        (Hip, 8000., 4000., 4),
        (Hip, 4000., 8000., 4),
    ] {
        let roof = model::RoofDefinition {
            output: BodyOutput {
                body: EntityId::new(),
            },
            level,
            offset: length(-100.),
            pitch: model::angle(30.),
            direction: model::angle(0.),
            thickness: Dimension::Expression {
                expression: BoundExpression::bind(s.document(), "=$deckDepth", "mm", None).unwrap(),
            },
            outline: vec![pt(w, h), pt(w, 0.), pt(0., 0.), pt(0., h)],
        };
        let build = model::RoofConstruction {
            shape,
            base_material: Some(deck),
            covering: Some((length(0.8), metal)),
        };
        let prep = |s: &Session, r: &model::RoofDefinition| {
            model::prepare_roof_construction(s, s.revision(), actor(), None, "House", r, &build)
        };
        let mut bad = roof.clone();
        bad.outline[0] = pt(w - 100., h);
        assert!(prep(&s, &bad).is_err());
        bad = roof.clone();
        bad.pitch = model::angle(0.);
        assert!(prep(&s, &bad).is_err());
        let plan = prep(&s, &roof).unwrap();
        assert_eq!(plan.outputs[0].body, roof.output.body);
        assert_eq!(plan.outputs.len(), n * 2);
        s.commit(plan.prepared).unwrap();
        let m = compile(&s);
        let mut total = [0., 0.];
        for (i, id) in plan.outputs.iter().enumerate() {
            let shape = &m.snapshot().shapes[&id.feature];
            let j = i % 2;
            let source = model::read_roof(s.document(), id.feature).unwrap();
            let part = s.document().get(id.body).unwrap();
            assert!(
                matches!(part.data,EntityData::Part{material:Some(mat),..} if mat==[deck,metal][j])
            );
            if j == 1 {
                assert!(source.offset.expression().is_some());
            }
            near(shape.bounds.min[2], [6900., 6926.][j], 1e-5);
            near(
                shape.bounds.max[2],
                [6926., 6926.8][j] + w.min(h) * 0.5 * 30_f64.to_radians().portable_tan(),
                1e-5,
            );
            total[j] += shape.volume_mm3;
        }
        near(total[0], w * h * 26., 0.01);
        near(total[1], w * h * 0.8, 0.01);
        s.undo(s.revision(), actor()).unwrap();
        assert!(
            plan.outputs
                .iter()
                .all(|o| s.document().get(o.body).is_none())
        );
    }
}

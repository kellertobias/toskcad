use super::*;
use multicad_core::{
    document::{Entity, EntityData},
    materials::{HatchPattern, HatchStyle},
    model::{ColumnTop, StructuralKind, StructuralMember},
};

#[test]
fn independent_columns_clip_only_wall_hatches_in_plan_section_and_pdf() {
    let mut doc = Document::new("Column intersections").unwrap();
    let concrete = Entity::new(
        "Concrete",
        EntityData::Material {
            density_kg_m3: Some(2400.),
            color_rgba: [185, 185, 185, 255],
            section_hatch: Some(multicad_core::document::Definition {
                type_id: "materials.hatch.inline".into(),
                schema_version: 1,
                data: serde_json::to_value(HatchStyle {
                    angle_deg: 45.,
                    spacing_mm: 1.,
                    ..Default::default()
                })
                .unwrap(),
            }),
        },
    );
    let material = Some(concrete.id);
    doc.insert(concrete).unwrap();
    let mut s = Session::new(doc).unwrap();
    let ground = level(&mut s, "Ground", 0.);
    let upper = level(&mut s, "Upper", 3000.);
    let (wall_type, p) = model::prepare_wall_type(
        &s,
        s.revision(),
        actor(),
        "Solid wall",
        &WallTypeDefinition {
            thickness: length(200.),
            height: length(2800.),
            justification: Justification::Center,
            material,
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let wall = WallRequest::new(
        "Wall",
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
            path: vec![pt(0., 0.), pt(4000., 0.)],
            closed: false,
            level: Some(ground),
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let wall_feature = commit(&mut s, |s| {
        model::prepare_wall(s, s.revision(), actor(), &wall).unwrap()
    });
    let mut ids = vec![wall.body];
    for (name, x, y) in [("Partial", 1000., 150.), ("Through", 2800., 0.)] {
        let mut member = StructuralMember {
            output: BodyOutput {
                body: EntityId::new(),
            },
            level: Some(ground),
            start: pt(x - 100., y),
            width: length(400.),
            depth: length(300.),
            offset: length(0.),
            kind: StructuralKind::Column {
                top: ColumnTop::Level(upper),
                hatch: HatchStyle {
                    pattern: HatchPattern::Cross,
                    angle_deg: 0.,
                    spacing_mm: 1.5,
                    ..Default::default()
                },
            },
        };
        let id = commit(&mut s, |s| {
            model::prepare_structural(s, s.revision(), actor(), None, name, &member, material)
                .unwrap()
        });
        member.start = pt(x, y);
        assert_eq!(
            commit(&mut s, |s| model::prepare_structural(
                s,
                s.revision(),
                actor(),
                Some(id),
                name,
                &member,
                material
            )
            .unwrap()),
            id
        );
        let m = compile(&s);
        let snapshot = m.snapshot();
        assert_eq!(snapshot.bodies[&member.output.body], id);
        assert_eq!(snapshot.bodies[&wall.body], wall_feature);
        near(snapshot.shapes[&id].bounds.min[0], x - 200., 1e-6);
        near(snapshot.shapes[&id].bounds.max[2], 3000., 1e-6);
        assert!(snapshot.references.all_resolved());
        ids.push(member.output.body);
    }
    let mut books = vec![];
    for kind in [
        ViewKind::Projection,
        ViewKind::Section {
            offset_mm: 1000.,
            range: SectionRange::SectionOnly,
            window: SectionWindow::default(),
        },
    ] {
        let mut page = Page::new("Structural section");
        page.settings.paper = PaperSize::Custom {
            width_mm: 400.,
            height_mm: 250.,
        };
        page.views.push(DrawingView {
            id: EntityId::new(),
            name: "Intersecting columns".into(),
            source: ViewSource::Model {
                entities: ids.clone(),
            },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u: [1., 0., 0.],
                v: [0., 1., 0.],
            },
            kind,
            position_mm: [40., 120.],
            scale: Scale {
                numerator: 1,
                denominator: 20,
            },
            hidden_lines: false,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        });
        let (book, p) =
            prepare_create(&s, s.revision(), actor(), "Structural drawings", Some(page)).unwrap();
        s.commit(p).unwrap();
        books.push(book);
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
    let s = Session::new(file.project.document).unwrap();
    let model = compile(&s);
    let eval = model
        .drawings(s.document(), s.revision(), &Default::default())
        .unwrap();
    for (i, book) in books.into_iter().enumerate() {
        let page = &multicad_core::drawings::read(s.document(), book)
            .unwrap()
            .pages[0];
        let ViewEvaluation::Ready { vectors, .. } = &eval.views[&page.views[0].id] else {
            panic!("{:?}", eval.views[&page.views[0].id])
        };
        let mut wall_count = 0;
        for v in vectors
            .iter()
            .filter(|v| v.role == VectorRole::Hatch && v.source == wall.body)
        {
            wall_count += 1;
            for pair in v.preview_mm.windows(2) {
                for t in 0..=20 {
                    let [x, y] = std::array::from_fn(|k| {
                        pair[0][k] + (pair[1][k] - pair[0][k]) * t as f64 / 20.
                    });
                    assert!(
                        !((x - 1000.).abs() < 199.999 && y > 1e-6) && (x - 2800.).abs() >= 199.999,
                        "wall hatch inside column {x},{y}"
                    );
                }
            }
        }
        assert!(wall_count > 10);
        let pdf = pdf::book_pdf(s.document(), s.revision(), &[(book, page.id)], &eval).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        if let Ok(dir) = std::env::var("MULTICAD_COLUMN_REVIEW") {
            std::fs::write(
                std::path::Path::new(&dir).join(format!("column-{i}.pdf")),
                &pdf,
            )
            .unwrap();
        }
        let text = String::from_utf8_lossy(&pdf);
        let paths: Vec<_> = text
            .lines()
            .filter(|l| l.ends_with(" S"))
            .flat_map(|line| {
                let tokens: Vec<_> = line.split_whitespace().collect();
                let points: Vec<[f64; 2]> = tokens
                    .iter()
                    .enumerate()
                    .filter(|(_, t)| matches!(**t, "m" | "l"))
                    .map(|(i, _)| {
                        [i - 2, i - 1].map(|j| tokens[j].parse::<f64>().unwrap() / pdf::PT_PER_MM)
                    })
                    .collect();
                points.windows(2).map(|p| [p[0], p[1]]).collect::<Vec<_>>()
            })
            .collect();
        for &id in &ids[1..] {
            for role in [VectorRole::Section, VectorRole::Hatch] {
                let mut count = 0;
                for v in vectors.iter().filter(|v| v.source == id && v.role == role) {
                    let VectorCurve::Line { a, b } = v.curve else {
                        continue;
                    };
                    if role == VectorRole::Hatch {
                        assert!((a[0] - b[0]).abs() < 1e-6 || (a[1] - b[1]).abs() < 1e-6);
                    }
                    // View placement is measured from the top of the 250 mm sheet.
                    let expected = [a, b].map(|point| {
                        let [x, y] = page.views[0].paper_point(point);
                        [x, 250. - y]
                    });
                    assert!(
                        paths.iter().any(|pair| pair
                            .iter()
                            .flatten()
                            .zip(expected.iter().flatten())
                            .all(|(p, q)| (p - q).abs() < 0.002)),
                        "missing {role:?} {expected:?} in PDF"
                    );
                    count += 1;
                }
                assert!(count >= 4, "column {id} lacks {role:?} geometry");
            }
        }
    }
}

#[test]
fn structural_member_edits_rebuild_the_same_aligned_solid_and_reject_degeneracy() {
    let mut s = Session::new(Document::new("Member placement").unwrap()).unwrap();
    let base = level(&mut s, "Platform", 500.);
    let body = EntityId::new();
    let mut member = StructuralMember {
        output: BodyOutput { body },
        level: Some(base),
        offset: length(2200.),
        start: pt(0., 0.),
        width: length(100.),
        depth: length(200.),
        kind: StructuralKind::Beam {
            end: pt(3000., 4000.),
        },
    };
    let apply = |s: &mut Session, edit, member: &StructuralMember| {
        commit(s, |s| {
            model::prepare_structural(s, s.revision(), actor(), edit, "Lintel", member, None)
                .unwrap()
        })
    };
    let feature = apply(&mut s, None, &member);
    let native = compile(&s);
    let shape = &native.snapshot().shapes[&feature];
    near(shape.volume_mm3, 5000. * 100. * 200., 0.001);
    near(shape.bounds.min[2], 2700., 1e-6);
    near(shape.bounds.max[2], 2900., 1e-6);
    member.kind = StructuralKind::Beam { end: pt(0., 1500.) };
    member.width = length(250.);
    assert_eq!(apply(&mut s, Some(feature), &member), feature);
    let native = compile(&s);
    let shape = &native.snapshot().shapes[&feature];
    near(shape.bounds.min[0], -125., 1e-6);
    near(shape.bounds.max[1], 1500., 1e-6);
    let before = s.document().clone();
    member.kind = StructuralKind::Beam {
        end: member.start.clone(),
    };
    assert!(
        model::prepare_structural(
            &s,
            s.revision(),
            actor(),
            Some(feature),
            "Lintel",
            &member,
            None
        )
        .is_err()
    );
    member.output.body = EntityId::new();
    member.kind = StructuralKind::Column {
        top: ColumnTop::Level(base),
        hatch: Default::default(),
    };
    assert!(
        model::prepare_structural(&s, s.revision(), actor(), None, "Column", &member, None)
            .is_err()
    );
    assert_eq!(s.document(), &before);
}

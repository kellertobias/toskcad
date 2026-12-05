//! Annotation source contracts: validation, wire form, rigid sheet transforms,
//! page-scale drafting values and scale-independent dimension layout.
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    drawings::*,
    project_file::ProjectFile,
    references::ReferenceFrame,
};

fn view(scale: u32) -> DrawingView {
    DrawingView {
        id: EntityId::new(),
        name: "Front".into(),
        source: ViewSource::Model {
            entities: vec![EntityId::new()],
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        },
        kind: ViewKind::Projection,
        position_mm: [100., 100.],
        scale: Scale {
            numerator: 1,
            denominator: scale,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    }
}
fn note(at: [f64; 2], text: &str) -> Annotation {
    Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Note {
            position_mm: at,
            text: text.into(),
        },
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

#[test]
fn dimension_values_are_model_values_at_any_view_or_page_scale() {
    for scale in [1, 2, 5] {
        let v = view(scale);
        let g = linear_dimension(
            &v,
            [10., 3., 0.],
            [50., 9., 0.],
            LinearDirection::Horizontal,
            8.,
            2,
            false,
        );
        near(g.value, 40.);
        assert_eq!(g.text, "40.00");
        // The paper spacing of the extension lines shrinks with scale.
        near(g.lines[2][1][0] - g.lines[2][0][0], 40. / scale as f64);
        let g = linear_dimension(
            &v,
            [0., 0., 0.],
            [30., 0., 40.],
            LinearDirection::Aligned,
            5.,
            1,
            true,
        );
        near(g.value, 50.);
        assert_eq!(g.text, "(50.0)", "reference dimensions are parenthesised");
        let g = linear_dimension(
            &v,
            [0., 0., 0.],
            [30., 0., 40.],
            LinearDirection::Vertical,
            5.,
            0,
            false,
        );
        near(g.value, 40.);
        let true_length = linear_dimension(
            &v,
            [0.; 3],
            [30., 40., 0.],
            LinearDirection::TrueLength,
            5.,
            1,
            false,
        );
        assert_eq!(true_length.text, "50.0");
        near(
            true_length.lines[2][1][0] - true_length.lines[2][0][0],
            30. / scale as f64,
        );
        let r = radial_dimension(&v, [0.; 3], [5., 0., 5.], 50f64.sqrt(), true, 6., 1, false);
        assert_eq!(r.text, format!("Ø{:.1}", 2. * 50f64.sqrt()));
        let a = angle_dimension(
            &v,
            ([0.; 3], [10., 0., 0.]),
            ([0.; 3], [0., 0., 10.]),
            90.,
            8.,
            0,
            false,
        );
        assert_eq!((a.text.as_str(), a.unit.as_str()), ("90°", "deg"));
        assert_eq!(a.arcs.len(), 1);
    }
}

#[test]
fn geometry_dimensions_keep_exact_supporting_witnesses_and_the_ordered_angle() {
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    assert_eq!(
        perpendicular_foot([14., 0., 5.], [0.; 3], [10., 0., 0.]),
        Some([14., 0., 0.]),
    );
    assert_eq!(perpendicular_foot([14., 5.], [0.; 2], [0.; 2]), None);

    let view = view(4);
    let radii = [5., 8.];
    for radius in radii {
        let rim = circular_rim(view.frame, radius, 0., FRAC_PI_2, PI);
        near(rim[0], 0.);
        near(rim[2], radius);
        let paper = view.paper_point(view_coordinates(&view, rim));
        let parameter = circular_parameter_at(&view, view.frame, 0., TAU, paper).unwrap();
        near(parameter, FRAC_PI_2);
    }

    let graphic = three_point_angle_dimension(
        &view,
        [10., 0., 0.],
        [0.; 3],
        [-5., 0., 75_f64.sqrt()],
        9.,
        1,
        false,
    )
    .unwrap();
    assert_eq!(graphic.text, "120.0°");
    near(graphic.arcs[0].3 - graphic.arcs[0].2, 2. * PI / 3.);
}

#[test]
fn paper_circle_and_angle_round_trip_and_export_in_native_sheet_units() {
    use multicad_core::{
        drawings::render::{Layer, render_page},
        project_file,
    };

    let mut session = Session::new(Document::new("Geometry dimensions").unwrap()).unwrap();
    let mut page = Page::new("1");
    page.settings.scale = Scale {
        numerator: 1,
        denominator: 5,
    };
    let radial = SheetDimensionMeasure::Radial {
        center_mm: [50., 50.],
        rim_mm: [55., 50.],
        diameter: true,
    };
    let angle = SheetDimensionMeasure::Angle {
        a_mm: [100., 90.],
        vertex_mm: [100., 100.],
        b_mm: [110., 100.],
    };
    page.annotations
        .extend([radial, angle].map(|measure| Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::SheetDimension {
                measure,
                offset_mm: 6.,
                precision: 1,
            },
        }));
    let (book, prepared) = prepare_create(
        &session,
        0,
        Actor::local(Channel::Ui),
        "Sheet",
        Some(page.clone()),
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let file = ProjectFile::new(session.document().clone()).unwrap();
    assert!(file.capabilities().contains(GEOMETRY_DIMENSION_CAPABILITY));
    let mut bytes = vec![];
    project_file::write(&file, &mut bytes, Default::default()).unwrap();
    let capabilities = project_file::supported_capabilities();
    let loaded = project_file::read(&mut bytes.as_slice(), Default::default(), &capabilities)
        .unwrap()
        .project
        .document;
    assert_eq!(
        read(&loaded, book).unwrap().pages[0].annotations,
        page.annotations
    );
    let mut older = capabilities;
    older.remove(GEOMETRY_DIMENSION_CAPABILITY);
    assert!(project_file::read(&mut bytes.as_slice(), Default::default(), &older).is_err());

    let revision = 0;
    let evaluation = DrawingEvaluation {
        stamp: DrawingStamp {
            document: loaded.id(),
            revision,
            source_hash: project_file::ContentHash::document(&loaded).unwrap(),
        },
        views: Default::default(),
        dimension_points: Default::default(),
        dimension_edges: Default::default(),
        annotations: Default::default(),
        model_weld_symbols: Default::default(),
    };
    let rendered = render_page(&loaded, revision, book, page.id, &evaluation).unwrap();
    for expected in ["Ø10.0", "90.0°"] {
        assert!(
            rendered
                .texts
                .iter()
                .any(|text| text.layer == Layer::Dimension && text.text == expected)
        );
    }
    assert!(
        rendered
            .arcs
            .iter()
            .any(|arc| arc.layer == Layer::Dimension)
    );
}

#[test]
fn sheet_transforms_are_rigid_and_drafting_dimensions_read_in_page_units() {
    let mut page = Page::new("1");
    page.settings.scale = Scale {
        numerator: 1,
        denominator: 2,
    };
    let mut line = AnnotationKind::Draft {
        geometry: DraftGeometry::Line {
            a: [40., 40.],
            b: [70., 80.],
        },
        line_width_mm: 0.35,
    };
    let mut dim = AnnotationKind::DraftDimension {
        a: [40., 40.],
        b: [70., 80.],
        offset_mm: 5.,
        precision: 1,
        paper_space: false,
    };
    let g = |kind: &AnnotationKind| match kind {
        AnnotationKind::DraftDimension {
            a,
            b,
            offset_mm,
            precision,
            ..
        } => draft_dimension(&page, *a, *b, *offset_mm, *precision),
        _ => unreachable!(),
    };
    // 50 mm on a 1:2 page reads 100.
    assert_eq!(g(&dim).text, "100.0");
    let legacy = serde_json::to_value(&dim).unwrap();
    assert!(legacy.get("paper_space").is_none());
    assert_eq!(
        serde_json::from_value::<AnnotationKind>(legacy).unwrap(),
        dim
    );
    let mut new_dimension = dim.clone();
    if let AnnotationKind::DraftDimension { paper_space, .. } = &mut new_dimension {
        *paper_space = true;
    }
    let new_dimension =
        serde_json::from_value::<AnnotationKind>(serde_json::to_value(new_dimension).unwrap())
            .unwrap();
    if let AnnotationKind::DraftDimension {
        a,
        b,
        offset_mm,
        precision,
        paper_space,
    } = new_dimension
    {
        assert!(paper_space);
        assert_eq!(
            sheet_dimension(&page, a, b, offset_mm, precision, paper_space).text,
            "50.0"
        );
    } else {
        panic!("paper dimension");
    }
    let t = SheetTransform {
        translate_mm: [12., -3.],
        rotate_deg: 33.,
        about_mm: [55., 60.],
    };
    transform(&mut line, t).unwrap();
    transform(&mut dim, t).unwrap();
    near(g(&dim).value, 100.);
    let AnnotationKind::Draft {
        geometry: DraftGeometry::Line { a, b },
        ..
    } = line
    else {
        panic!()
    };
    near(((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt(), 50.);
    let mut dimension = AnnotationKind::Dimension {
        view: EntityId::new(),
        measure: Box::new(DimensionMeasure::Radius {
            edge: multicad_core::inspection::GeometryReference {
                source: EntityId::new(),
                intent: multicad_core::references::GeometryIntent {
                    id: EntityId::new(),
                    kind: multicad_core::references::TopologyKind::Edge,
                    origins: Default::default(),
                    boundary: None,
                    attachment: None,
                },
            },
        }),
        offset_mm: 5.,
        precision: 1,
        reference: false,
    };
    assert!(
        transform(&mut dimension, t).is_err(),
        "model dimensions follow their view"
    );
}

#[test]
fn hatches_clip_to_their_boundary_and_tables_and_welds_lay_out() {
    let square = [[10., 10.], [30., 10.], [30., 30.], [10., 30.]];
    let lines = hatch_lines(&square, 0., 2.);
    assert_eq!(lines.len(), 9);
    for [a, b] in &lines {
        for p in [a, b] {
            assert!(
                (10. - 1e-9..=30. + 1e-9).contains(&p[0])
                    && (10. - 1e-9..=30. + 1e-9).contains(&p[1])
            );
        }
        near((b[0] - a[0]).abs(), 20.);
    }
    let table = Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Table {
            position_mm: [20., 20.],
            title: "Cut list".into(),
            columns: vec!["Part".into(), "Qty".into()],
            rows: vec![
                vec!["Side".into(), "2".into()],
                vec!["Top".into(), "1".into()],
            ],
            widths_mm: vec![30., 12.],
            row_height_mm: 5.,
            schedule: None,
        },
    };
    assert_eq!(table_bounds(&table), Some([20., 20., 62., 40.]));
    let g = sheet_graphic(&table);
    // Every cell is its own label, wholly inside its row and column.
    assert!(g.text.is_empty());
    let cell = |text: &str| {
        g.labels
            .iter()
            .find(|(_, t)| t == text)
            .unwrap_or_else(|| panic!("missing cell {text}: {:?}", g.labels))
            .0
    };
    for (text, [x0, x1], row) in [
        ("Cut list", [20., 62.], 0.),
        ("Part", [20., 50.], 1.),
        ("Qty", [50., 62.], 1.),
        ("Side", [20., 50.], 2.),
        ("2", [50., 62.], 2.),
        ("Top", [20., 50.], 3.),
        ("1", [50., 62.], 3.),
    ] {
        let [x, baseline] = cell(text);
        let (top, bottom) = (20. + row * 5., 25. + row * 5.);
        assert!(x > x0 && x < x1, "{text} x {x}");
        assert!(
            baseline - ANNOTATION_TEXT_MM > top && baseline < bottom,
            "{text} baseline {baseline} outside row {top}..{bottom}"
        );
    }
    assert_eq!(g.labels.len(), 7);
    let weld = Annotation {
        id: EntityId::new(),
        kind: AnnotationKind::Weld {
            points_mm: vec![[50., 60.], [60., 50.]],
            symbol: WeldSymbol::Fillet,
            side: WeldSide::Both,
            size: "a4".into(),
            length: "50".into(),
            all_around: true,
            field: true,
            tail: "ISO 2553".into(),
        },
    };
    let g = sheet_graphic(&weld);
    assert_eq!(g.text, "a4 50 · ISO 2553");
    assert_eq!(g.arrows[0].0, [50., 60.]);
    assert!(
        g.lines.len() >= 2 + 4 + 3 + 2,
        "leader, reference line, both glyphs, flag, tail"
    );
    assert_eq!(g.arcs.len(), 1, "all-around circle");
}

#[test]
fn annotations_validate_join_the_book_and_require_their_capability() {
    let mut session = Session::new(Document::new("Annotated").unwrap()).unwrap();
    let mut page = Page::new("1");
    page.annotations
        .push(note([30., 30.], "Break all sharp edges"));
    let actor = Actor::local(Channel::Ui);
    let (book, prepared) =
        prepare_create(&session, 0, actor.clone(), "Sheets", Some(page.clone())).unwrap();
    session.commit(prepared).unwrap();
    let project = ProjectFile::new(session.document().clone()).unwrap();
    assert!(project.capabilities().contains(ANNOTATION_CAPABILITY));
    let stored = read(session.document(), book).unwrap();
    assert_eq!(stored.pages[0].annotations, page.annotations);
    // Pages without annotations keep their previous wire form.
    let plain = serde_json::to_value(Page::new("2")).unwrap();
    assert!(plain.get("annotations").is_none());

    for bad in [
        note([-1., 30.], "off paper"),
        note([30., 30.], "\u{7}"),
        Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::Leader {
                points_mm: vec![[30., 30.]],
                text: "one point".into(),
            },
        },
        Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::Table {
                position_mm: [250., 180.],
                title: String::new(),
                columns: vec!["A".into()],
                rows: vec![vec!["1".into()]; 10],
                widths_mm: vec![100.],
                row_height_mm: 5.,
                schedule: None,
            },
        },
        Annotation {
            id: EntityId::new(),
            kind: AnnotationKind::Draft {
                geometry: DraftGeometry::Circle {
                    center: [50., 50.],
                    radius_mm: 0.,
                },
                line_width_mm: 0.25,
            },
        },
    ] {
        let mut candidate = stored.pages[0].clone();
        candidate.annotations.push(bad);
        assert!(
            prepare(
                &session,
                1,
                actor.clone(),
                book,
                PageAction::Replace(candidate)
            )
            .is_err()
        );
    }
    let mut duplicate = stored.pages[0].clone();
    duplicate.annotations.push(duplicate.annotations[0].clone());
    assert!(prepare(&session, 1, actor, book, PageAction::Replace(duplicate)).is_err());
}

#[test]
fn page_conflicts_report_title_block_overlaps_and_off_page_annotations() {
    let mut page = Page::new("1");
    let [w, h] = page.settings.dimensions();
    let evaluation = DrawingEvaluation {
        stamp: DrawingStamp {
            document: EntityId::new(),
            revision: 0,
            source_hash: multicad_core::project_file::ContentHash::document(
                &Document::new("x").unwrap(),
            )
            .unwrap(),
        },
        views: Default::default(),
        dimension_points: Default::default(),
        dimension_edges: Default::default(),
        annotations: Default::default(),
        model_weld_symbols: Default::default(),
    };
    page.annotations.push(note([30., 30.], "Clear"));
    assert!(page_conflicts(&page, 1, 1, &evaluation).unwrap().is_empty());
    page.annotations
        .push(note([w - 60., h - 20.], "Over the title block"));
    let problems = page_conflicts(&page, 1, 1, &evaluation).unwrap();
    assert!(
        problems.iter().any(|p| p.contains("title block")),
        "{problems:?}"
    );
    page.annotations.pop();
    page.annotations.push(note([32., 30.], "Overlapping"));
    let problems = page_conflicts(&page, 1, 1, &evaluation).unwrap();
    assert!(
        problems
            .iter()
            .any(|p| p.contains("overlaps the annotation")),
        "{problems:?}"
    );
}

#[test]
fn leader_and_weld_labels_can_point_into_a_view_but_still_report_real_conflicts() {
    for weld in [false, true] {
        let mut page = Page::new("1");
        let v = view(1);
        let doc = Document::new("Leader layout").unwrap();
        let evaluation = DrawingEvaluation {
            stamp: DrawingStamp {
                document: doc.id(),
                revision: 0,
                source_hash: multicad_core::project_file::ContentHash::document(&doc).unwrap(),
            },
            views: [(
                v.id,
                ViewEvaluation::Ready {
                    vectors: vec![DrawingVector {
                        source: EntityId::new(),
                        material_part: EntityId::new(),
                        role: VectorRole::Visible,
                        curve: VectorCurve::Line {
                            a: [-20., -20.],
                            b: [20., 20.],
                        },
                        preview_mm: vec![[-20., -20.], [20., 20.]],
                        line_width_mm: 0.25,
                        color_rgb: None,
                    }],
                    labels: vec![],
                    warnings: vec![],
                },
            )]
            .into(),
            dimension_points: Default::default(),
            dimension_edges: Default::default(),
            annotations: Default::default(),
            model_weld_symbols: Default::default(),
        };
        page.views.push(v);
        let callout = |target, label| Annotation {
            id: EntityId::new(),
            kind: if weld {
                AnnotationKind::Weld {
                    points_mm: vec![target, label],
                    symbol: WeldSymbol::Fillet,
                    side: WeldSide::Both,
                    size: "a3".into(),
                    length: String::new(),
                    all_around: false,
                    field: false,
                    tail: "W1".into(),
                }
            } else {
                AnnotationKind::Leader {
                    points_mm: vec![target, label],
                    text: "Part".into(),
                }
            },
        };
        page.annotations = vec![callout([100., 100.], [30., 50.])];
        let clear = page_conflicts(&page, 0, 1, &evaluation).unwrap();
        assert!(clear.is_empty(), "a leader must reach the model: {clear:?}");
        let g = sheet_graphic(&page.annotations[0]);
        page.annotations.push(note(g.text_mm, "Text"));
        assert!(
            page_conflicts(&page, 0, 1, &evaluation)
                .unwrap()
                .iter()
                .any(|s| s.contains("overlaps the annotation"))
        );
        page.annotations = vec![callout([100., 100.], [90., 90.])];
        assert!(
            page_conflicts(&page, 0, 1, &evaluation)
                .unwrap()
                .iter()
                .any(|s| s.contains("overlaps view"))
        );
        page.annotations = vec![callout([-2., 100.], [30., 50.])];
        assert!(
            page_conflicts(&page, 0, 1, &evaluation)
                .unwrap()
                .iter()
                .any(|s| s.contains("outside the printable area"))
        );
        let [w, h] = page.settings.dimensions();
        page.annotations = vec![callout([100., 100.], [w - 60., h - 20.])];
        assert!(
            page_conflicts(&page, 0, 1, &evaluation)
                .unwrap()
                .iter()
                .any(|s| s.contains("title block"))
        );
    }
}

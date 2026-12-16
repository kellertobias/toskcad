use super::*;
use model::{GradePatch, GroundDefinition, PathGrade, PavingDefinition, PavingKind};
use multicad_core::document::{Entity, EntityData};

#[test]
fn paved_routes_keep_width_surface_and_site_or_endpoint_heights() {
    let mut doc = Document::new("Site access").unwrap();
    let mut material = |name: &str| {
        let e = Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: Some(2400.),
                color_rgba: [134, 133, 132, 255],
                section_hatch: None,
            },
        );
        let id = e.id;
        doc.insert(e).unwrap();
        id
    };
    let stone = material("Stone");
    let asphalt = material("Asphalt");
    let mut s = Session::new(doc).unwrap();
    let mut ground = GroundDefinition {
        elevation_mm: 50.,
        patches: vec![GradePatch {
            center_mm: [3000., 0.],
            half_size_mm: [2000., 1600.],
            rise_mm: 350.,
        }],
    };
    s.commit(model::prepare_ground(&s, s.revision(), actor(), Some(&ground)).unwrap())
        .unwrap();
    let site = model::ground(s.document()).unwrap().unwrap().0;
    let body = EntityId::new();
    let mut path = PavingDefinition {
        output: BodyOutput { body },
        kind: PavingKind::Walkway,
        route: vec![pt(0., 0.), pt(6000., 0.), pt(6000., 3200.)],
        width: length(1200.),
        grade: PathGrade::Ground { site },
    };
    let feature = commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            None,
            "Garden walk",
            &path,
            Some(stone),
        )
        .unwrap()
    });
    let check = |s: &Session, high, low, area, material| {
        let m = compile(s);
        let shape = &m.snapshot().shapes[&feature];
        near(shape.bounds.max[2], high, 1e-4);
        near(shape.bounds.min[2], low - 80., 1e-4);
        near(shape.volume_mm3, area * 80., 0.1);
        assert!(
            matches!(s.document().get(body).unwrap().data,EntityData::Part{material:Some(id),..} if id==material)
        );
    };
    check(&s, 400., 50., 9200. * 1200., stone);
    ground.patches[0].rise_mm = 520.;
    s.commit(model::prepare_ground(&s, s.revision(), actor(), Some(&ground)).unwrap())
        .unwrap();
    check(&s, 570., 50., 9200. * 1200., stone);
    path.kind = PavingKind::Driveway;
    path.grade = PathGrade::Graded {
        start: length(100.),
        end: length(800.),
    };
    path.width = length(3500.);
    path.route = vec![pt(0., 0.), pt(6000., 0.), pt(6000., 4000.)];
    commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            Some(feature),
            "Driveway",
            &path,
            Some(asphalt),
        )
        .unwrap()
    });
    check(&s, 800., 100., 10000. * 3500., asphalt);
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
    assert_eq!(model::read_paving(&doc, feature).unwrap(), path);
    let mut s = Session::new(doc).unwrap();
    check(&s, 800., 100., 10000. * 3500., asphalt);
    path.route = vec![pt(0., 0.), pt(6000., 8000.)];
    path.grade = PathGrade::Graded {
        start: length(-200.),
        end: length(50.),
    };
    commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            Some(feature),
            "Garage",
            &path,
            Some(asphalt),
        )
        .unwrap()
    });
    check(&s, 50., -200., 10000. * 3500., asphalt);
    path.route.push(pt(0., 0.));
    assert!(path.resolve(s.document(), s.parameters()).is_err());
}

fn ramp(width: f64, ends: [model::RampDatum; 2]) -> PavingDefinition {
    PavingDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        kind: PavingKind::Ramp,
        route: vec![pt(0., 0.), pt(5000., 0.)],
        width: length(width),
        grade: PathGrade::Ramp {
            ends: Box::new(ends),
        },
    }
}
#[test]
fn ramp_tracks_landing_and_preserves_uphill_grade_in_plan_and_section() {
    use model::RampDatum::*;
    let mut s = Session::new(Document::new("Entrance").unwrap()).unwrap();
    let ground = level(&mut s, "Ground", 100.);
    let upper = level(&mut s, "Upper", 400.);
    let landing = commit(&mut s, |s| {
        model::prepare_slab(
            s,
            s.revision(),
            actor(),
            "Landing",
            &SlabDefinition {
                pedestal: None,
                room_walls: vec![],
                output: BodyOutput {
                    body: EntityId::new(),
                },
                level: upper,
                kind: SlabKind::Slab,
                outline: vec![
                    pt(5000., -800.),
                    pt(6800., -800.),
                    pt(6800., 800.),
                    pt(5000., 800.),
                ],
                thickness: None,
                holes: vec![],
            },
            None,
        )
        .unwrap()
    });
    let path = ramp(1200., [Level { id: ground }, Landing { id: landing }]);
    let body = path.output.body;
    let id = commit(&mut s, |s| {
        model::prepare_paving(s, s.revision(), actor(), None, "Entry", &path, None).unwrap()
    });
    near(
        compile(&s).snapshot().shapes[&id].bounds.max[2],
        400.,
        0.001,
    );
    let mut raised = model::read_level(s.document(), upper).unwrap();
    raised.elevation = length(600.);
    s.commit(model::prepare_level_edit(&s, s.revision(), actor(), upper, &raised).unwrap())
        .unwrap();
    let r = path.resolve(s.document(), s.parameters()).unwrap();
    assert_eq!(r.elevations, [100., 600.]);
    near(r.run_mm, 5000., 1e-6);
    near(r.grade_percent(), 10., 1e-6);
    let mut page = Page::new("Access");
    let plan = EntityId::new();
    let section = EntityId::new();
    for (view, name, v, y, kind) in [
        (plan, "Plan", [0., 1., 0.], 50., ViewKind::Projection),
        (
            section,
            "Section",
            [0., 0., 1.],
            110.,
            ViewKind::Section {
                offset_mm: 0.,
                range: SectionRange::SectionOnly,
                window: SectionWindow::default(),
            },
        ),
    ] {
        page.views.push(DrawingView {
            id: view,
            name: name.into(),
            source: ViewSource::Model {
                entities: vec![body],
            },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u: [1., 0., 0.],
                v,
            },
            kind,
            position_mm: [30., y],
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
    }
    let (_, p) = prepare_create(&s, s.revision(), actor(), "Ramp views", Some(page)).unwrap();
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

    assert_eq!(model::read_paving(&doc, id).unwrap(), path);
    let m = Compiler::default().compile(&doc, 0).unwrap();
    let shape = &m.snapshot().shapes[&id];
    near(shape.volume_mm3, 5000. * 1200. * 80., 0.01);
    near(shape.bounds.max[2], 600., 1e-4);
    let eval = m.drawings(&doc, 0, &DrawingProviders::default()).unwrap();
    for view in [plan, section] {
        let ViewEvaluation::Ready {
            vectors, labels, ..
        } = &eval.views[&view]
        else {
            panic!("{:?}", eval.views[&view])
        };
        assert!(
            labels
                .iter()
                .any(|label| label.source == body && label.text == "10.0%")
        );
        assert!(vectors.iter().any(|v| v.source == body
            && v.preview_mm[0][0] < 1000.
            && v.preview_mm.last().unwrap()[0] > 4000.
            && v.preview_mm.last().unwrap()[0] < 4800.));
        if view == section {
            for z in [100., 600.] {
                assert!(
                    vectors
                        .iter()
                        .filter(|v| v.role == VectorRole::Section)
                        .flat_map(|v| &v.preview_mm)
                        .any(|p| (p[1] - z).abs() < 0.001)
                );
            }
        }
    }
}

#[test]
fn ramp_follows_site_and_moved_driveway_endpoint() {
    use model::RampDatum::*;
    let mut s = Session::new(Document::new("Site access").unwrap()).unwrap();
    let site = GroundDefinition {
        elevation_mm: 50.,
        patches: vec![GradePatch {
            center_mm: [0., 0.],
            half_size_mm: [2000., 1600.],
            rise_mm: 350.,
        }],
    };
    s.commit(model::prepare_ground(&s, s.revision(), actor(), Some(&site)).unwrap())
        .unwrap();
    let ground = Ground {
        id: model::ground(s.document()).unwrap().unwrap().0,
    };
    let walk = ramp(1200., [ground.clone(), ground.clone()]);
    let id = commit(&mut s, |s| {
        model::prepare_paving(s, s.revision(), actor(), None, "Walk", &walk, None).unwrap()
    });
    near(compile(&s).snapshot().shapes[&id].bounds.max[2], 400., 1e-4);
    near(
        walk.resolve(s.document(), s.parameters())
            .unwrap()
            .grade_percent(),
        -7.,
        1e-6,
    );
    let mut drive = PavingDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        kind: PavingKind::Driveway,
        route: vec![pt(6500., 0.), pt(13000., 0.)],
        width: length(3500.),
        grade: PathGrade::Graded {
            start: length(100.),
            end: length(50.),
        },
    };
    let driveway = commit(&mut s, |s| {
        model::prepare_paving(s, s.revision(), actor(), None, "Drive", &drive, None).unwrap()
    });
    let access = ramp(
        3500.,
        [
            ground,
            Paving {
                id: driveway,
                end: false,
            },
        ],
    );
    let access_id = commit(&mut s, |s| {
        model::prepare_paving(s, s.revision(), actor(), None, "Garage", &access, None).unwrap()
    });
    near(
        compile(&s).snapshot().shapes[&access_id].bounds.max[0],
        6500.,
        1e-4,
    );
    drive.route[0] = pt(7800., 0.);
    drive.grade = PathGrade::Graded {
        start: length(250.),
        end: length(50.),
    };
    commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            Some(driveway),
            "Drive",
            &drive,
            None,
        )
        .unwrap()
    });
    let m = compile(&s);
    let bounds = &m.snapshot().shapes[&access_id].bounds;
    near(bounds.max[0], 7800., 1e-4);
    near(bounds.max[1] - bounds.min[1], 3500., 1e-4);
    near(bounds.min[2], 250. - 80., 1e-4);
}

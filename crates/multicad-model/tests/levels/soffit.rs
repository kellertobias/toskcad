use super::*;
fn flight(s: &mut Session, form: StairForm) -> (EntityId, StairDefinition) {
    let ground = level(s, "Ground", 0.);
    let upper = level(s, "Upper", 3000.);
    let mut st = stair(ground, upper, form);
    st.start = pt(0., 0.);
    st.slab_thickness = Some(length(150.));
    let feature = commit(s, |s| {
        model::prepare_stair(s, s.revision(), actor(), "Flight", &st, None).unwrap()
    });
    (feature, st)
}

#[test]
fn real_stair_waist_has_an_open_underside_and_a_landing() {
    for form in [
        StairForm::Straight,
        StairForm::QuarterTurn { turn: Turn::Left },
        StairForm::HalfTurn { turn: Turn::Right },
    ] {
        let mut s = Session::new(Document::new("Stairs").unwrap()).unwrap();
        let (id, st) = flight(&mut s, form);
        let shape = compile(&s);
        let snap = shape.snapshot();
        assert_eq!(snap.shapes[&id].solid_count, 1);
        let resolved = model::resolve_stair(s.document(), s.parameters(), &st).unwrap();
        let p = &resolved.pieces[0];
        near(p.underside[1][0], 150. * 280. / 187.5, 1e-6);
        near(
            p.underside.last().unwrap()[1],
            if form == StairForm::Straight {
                2850.
            } else {
                1350.
            },
            1e-6,
        );
        assert!(snap.shapes[&id].volume_mm3 < 2.5e9, "{form:?}");
    }
}
fn attached_wall(
    s: &mut Session,
    ground: EntityId,
    stair: EntityId,
    fit_under: bool,
    start: [f64; 2],
    end: [f64; 2],
) -> (EntityId, WallDefinition) {
    let (wall_type, p) = model::prepare_wall_type(
        s,
        s.revision(),
        actor(),
        "Partition",
        &WallTypeDefinition {
            thickness: length(100.),
            height: length(3000.),
            justification: Justification::Center,
            material: None,
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let request = WallRequest::new(
        "Wall",
        WallDefinition {
            stair_cut: Some(model::StairWallCut { stair, fit_under }),
            output: BodyOutput {
                body: EntityId::new(),
            },
            wall_type,
            layer_placement: None,
            path: [start, end].map(|[x, y]| pt(x, y)).to_vec(),
            route: None,
            closed: false,
            tilt_deg: 0.,
            automatic_slab: false,
            level: Some(ground),
            base_z: length(0.),
            thickness: None,
            height: None,
            justification: None,
            openings: vec![],
            cutouts: vec![],
        },
    );
    let id = commit(s, |s| {
        model::prepare_wall(s, s.revision(), actor(), &request).unwrap()
    });
    (id, model::read_wall(s.document(), id).unwrap())
}
#[test]
fn wall_follows_the_soffit_then_levels_under_the_landing() {
    for form in [
        StairForm::Straight,
        StairForm::QuarterTurn { turn: Turn::Left },
        StairForm::HalfTurn { turn: Turn::Right },
    ] {
        let mut s = Session::new(Document::new("Under the stairs").unwrap()).unwrap();
        let (stair, st) = flight(&mut s, form);
        let (id, _) = attached_wall(&mut s, st.level, stair, true, [500., 0.], [2900., 0.]);
        let m = compile(&s);
        let snap = m.snapshot();
        let end = if form == StairForm::Straight {
            2900.
        } else {
            2240.
        };
        let peak = end * 187.5 / 280. - 150.;
        let start = 500. * 187.5 / 280. - 150.;
        let area = (peak + start) * (end - 500.) / 2. + peak * (2900. - end);
        near(snap.shapes[&id].volume_mm3, area * 100., 0.1);
        near(snap.shapes[&id].bounds.max[2], peak, 1e-5);
    }
}
#[test]
fn crossing_stair_trims_only_occupied_material_and_can_be_detached() {
    let mut s = Session::new(Document::new("Trim stairs").unwrap()).unwrap();
    let (stair, mut st) = flight(&mut s, StairForm::Straight);
    let initial = compile(&s).snapshot().shapes[&stair].volume_mm3;
    let (id, mut wall) = attached_wall(
        &mut s,
        st.level,
        stair,
        false,
        [1260., -1000.],
        [1260., 1000.],
    );
    let check = |s: &Session, depth: f64| {
        let m = compile(s);
        let snap = m.snapshot();
        near(
            snap.shapes[&id].volume_mm3,
            600_000_000. - depth * 1000. * 100.,
            0.1,
        );
    };
    near(
        compile(&s).snapshot().shapes[&stair].volume_mm3,
        initial,
        0.01,
    );
    check(&s, 150. + 187.5 / 2.);
    st.slab_thickness = Some(length(210.));
    commit(&mut s, |s| {
        model::prepare_stair_edit(s, s.revision(), actor(), stair, &st).unwrap()
    });
    check(&s, 210. + 187.5 / 2.);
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
    check(&s, 210. + 187.5 / 2.);
    st.start = pt(0., 2000.);
    commit(&mut s, |s| {
        model::prepare_stair_edit(s, s.revision(), actor(), stair, &st).unwrap()
    });
    check(&s, 0.);
    st.start = pt(0., 0.);
    commit(&mut s, |s| {
        model::prepare_stair_edit(s, s.revision(), actor(), stair, &st).unwrap()
    });
    check(&s, 210. + 187.5 / 2.);
    wall.stair_cut = None;
    commit(&mut s, |s| {
        model::prepare_wall_edit(s, s.revision(), actor(), id, &wall).unwrap()
    });
    check(&s, 0.);
}

fn round(wall: &mut WallDefinition, radius_mm: f64) {
    wall.path.clear();
    wall.route = Some(model::WallRoute::Drawn {
        curves: vec![multicad_core::sketch::Geometry::Circle {
            id: EntityId::new(),
            center: [1400., 0.],
            radius_mm,
        }],
    });
}

#[test]
fn circular_wall_retains_exact_arcs_below_the_ramp_and_above_each_tread() {
    let mut s = Session::new(Document::new("Curved wall").unwrap()).unwrap();
    let (stair, st) = flight(&mut s, StairForm::Straight);
    let (id, mut wall) = attached_wall(&mut s, st.level, stair, true, [500., 0.], [1800., 0.]);
    round(&mut wall, 150.);
    // A riser bisects this annulus. Its two halves have identical area.
    let area = std::f64::consts::PI * (200. * 200. - 100. * 100.);
    let average_bottom = 5. * 187.5 - 150.;
    for fit in [true, false] {
        wall.stair_cut.as_mut().unwrap().fit_under = fit;
        commit(&mut s, |s| {
            model::prepare_wall_edit(s, s.revision(), actor(), id, &wall).unwrap()
        });
        let m = compile(&s);
        let snap = m.snapshot();
        let height = average_bottom + if fit { 0. } else { 3000. - 5.5 * 187.5 };
        near(snap.shapes[&id].volume_mm3, area * height, 0.1);
    }
}

fn wall_view(s: &mut Session, body: EntityId, plan: bool) -> Vec<[f64; 2]> {
    let name = if plan { "Plan" } else { "Section" };
    let view = EntityId::new();
    let mut page = Page::new(name);
    page.views.push(DrawingView {
        id: view,
        name: name.into(),
        source: ViewSource::Model {
            entities: vec![body],
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: if plan { [0., 1., 0.] } else { [0., 0., 1.] },
        },
        kind: if plan {
            ViewKind::Projection
        } else {
            ViewKind::Section {
                offset_mm: 0.,
                range: SectionRange::SectionOnly,
                window: SectionWindow::default(),
            }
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
    let (_, p) = prepare_create(s, s.revision(), actor(), name, Some(page)).unwrap();
    s.commit(p).unwrap();
    let m = compile(s);
    let eval = m
        .drawings(s.document(), s.revision(), &Default::default())
        .unwrap();
    let ViewEvaluation::Ready { vectors, .. } = &eval.views[&view] else {
        panic!("{name} {:?}", eval.views[&view])
    };
    vectors
        .iter()
        .filter(|v| v.source == body && v.role == VectorRole::Section)
        .flat_map(|v| v.preview_mm.iter().copied())
        .collect()
}
#[test]
fn plans_and_sections_include_the_stair_cut_and_keep_the_sides_of_the_wall() {
    for circular in [false, true] {
        let mut s = Session::new(Document::new("Stair sections").unwrap()).unwrap();
        let (stair, st) = flight(&mut s, StairForm::Straight);
        let (id, mut wall) = attached_wall(
            &mut s,
            st.level,
            stair,
            false,
            [1540., -1000.],
            [1540., 1000.],
        );
        if circular {
            round(&mut wall, 150.);
            commit(&mut s, |s| {
                model::prepare_wall_edit(s, s.revision(), actor(), id, &wall).unwrap()
            });
        }
        let section = wall_view(&mut s, wall.output.body, false);
        let x = if circular { 1600. } else { 1590. };
        for height in [x * 187.5 / 280. - 150., 1125.] {
            assert!(
                section
                    .iter()
                    .any(|p| (p[0] - x).abs() < 0.01 && (p[1] - height).abs() < 0.01),
                "{circular} {section:?}"
            );
        }
        let plan = wall_view(&mut s, wall.output.body, true);
        assert!(!plan.is_empty());
        if circular {
            assert!(plan.iter().all(|p| p[0] <= 1400.001), "{plan:?}");
            assert!(
                plan.iter().any(|p| (p[0] - 1400.).abs() < 0.001),
                "{plan:?}"
            );
        } else {
            assert!(
                plan.iter().any(|p| (p[1].abs() - 500.).abs() < 0.001),
                "{plan:?}"
            );
        }
    }
}

#[test]
fn round_wall_crosses_both_edges_of_the_stair_and_recovers_when_it_moves() {
    use multicad_precision::PortableMath as _;
    let mut s = Session::new(Document::new("Round crossing").unwrap()).unwrap();
    let (stair, mut st) = flight(&mut s, StairForm::Straight);
    let (id, mut wall) = attached_wall(&mut s, st.level, stair, false, [500., 0.], [1800., 0.]);
    round(&mut wall, 700.);
    commit(&mut s, |s| {
        model::prepare_wall_edit(s, s.revision(), actor(), id, &wall).unwrap()
    });
    // At symmetric stations about the central riser the two tread depths
    // sum to twice the slab thickness plus one riser.
    let strip = |r: f64| {
        let half = (r * r - 500. * 500.).sqrt();
        2. * (r * r * 500f64.portable_atan2(half) + 500. * half)
    };
    let full = 3000. * std::f64::consts::PI * (750. * 750. - 650. * 650.);
    let removed = (strip(750.) - strip(650.)) * (150. + 187.5 / 2.);
    near(
        compile(&s).snapshot().shapes[&id].volume_mm3,
        full - removed,
        0.1,
    );
    st.start = pt(0., 2000.);
    commit(&mut s, |s| {
        model::prepare_stair_edit(s, s.revision(), actor(), stair, &st).unwrap()
    });
    near(compile(&s).snapshot().shapes[&id].volume_mm3, full, 0.1);
}

#[test]
fn separate_part_moves_are_rejected_until_the_host_is_detached() {
    let mut s = Session::new(Document::new("Linked placement").unwrap()).unwrap();
    let (stair, st) = flight(&mut s, StairForm::Straight);
    let (id, wall) = attached_wall(&mut s, st.level, stair, true, [500., 0.], [1800., 0.]);
    for (body, producer) in [(wall.output.body, id), (st.output.body, stair)] {
        let request = model::TransformRequest::new(
            model::BodyInput { body, producer },
            model::NumericTransform {
                translation: [length(200.), length(0.), length(0.)],
                ..Default::default()
            },
        );
        let err = model::prepare_transform(&s, s.revision(), actor(), &request)
            .expect_err("orphaned cut");
        assert!(err.to_string().contains("Edit the stair start"), "{err}");
    }
}

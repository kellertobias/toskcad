use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, Placement},
    drawings::*,
    plants::{self, PlantKind},
    references::ReferenceFrame,
};
use multicad_model::{Compiler, DrawingProviders};
fn actor() -> Actor {
    Actor::local(Channel::Mcp)
}
fn placed(kind: PlantKind) -> (Session, plants::PlantPlaceRequest) {
    let mut s = Session::new(Document::new("Plant plan").unwrap()).unwrap();
    let (height, spread) = if kind == PlantKind::Tree {
        (6000., 4000.)
    } else {
        (800., 1000.)
    };
    let request = plants::PlantPlaceRequest::new(
        &s,
        plants::generic_definition(kind).unwrap(),
        "Plant".into(),
        height,
        spread,
        Placement {
            translation_mm: [5000., 6000., 200.],
            rotation_xyzw: [
                0.,
                0.,
                std::f64::consts::FRAC_1_SQRT_2,
                std::f64::consts::FRAC_1_SQRT_2,
            ],
        },
    )
    .unwrap();
    s.commit(plants::prepare_place(&s, 0, actor(), &request).unwrap())
        .unwrap();
    (s, request)
}
fn view(instance: multicad_core::document::EntityId, denominator: u32) -> DrawingView {
    DrawingView {
        id: multicad_core::document::EntityId::new(),
        name: "Planting plan".into(),
        source: ViewSource::Model {
            entities: vec![instance],
        },
        frame: ReferenceFrame {
            origin_mm: [0., 0., 1100.],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
        },
        kind: ViewKind::Projection,
        position_mm: [100., 100.],
        scale: Scale {
            numerator: 1,
            denominator,
        },
        hidden_lines: false,
        tangent_edges: false,
        paper_chord_tolerance_mm: 0.01,
        guide: None,
        equipment_categories: None,
    }
}
#[test]
fn exact_linked_footprints_show_distinct_tree_and_shrub_symbols() {
    for kind in [PlantKind::Tree, PlantKind::Shrub] {
        let (s, request) = placed(kind);
        let model = Compiler::default()
            .compile(s.document(), s.revision())
            .unwrap();
        let instance = request.placement.instance;
        let leaves: Vec<_> = model
            .snapshot()
            .leaf_occurrences
            .values()
            .filter(|l| l.path.root == instance)
            .collect();
        assert_eq!(leaves.len(), if kind == PlantKind::Tree { 2 } else { 1 });
        let spread = if kind == PlantKind::Tree {
            4000.
        } else {
            1000.
        };
        let height = if kind == PlantKind::Tree { 6000. } else { 800. };
        let bounds = model.snapshot().occurrences[&instance].bounds;
        for (actual, expected) in bounds
            .min
            .into_iter()
            .zip([5000. - spread / 2., 6000. - spread / 2., 200.])
            .chain(bounds.max.into_iter().zip([
                5000. + spread / 2.,
                6000. + spread / 2.,
                200. + height,
            ]))
        {
            assert!(
                (actual - expected).abs() < 1e-5,
                "native envelope {actual} vs {expected}"
            );
        }
        for denominator in [50, 100] {
            let v = view(instance, denominator);
            let result = model
                .drawing_view(s.document(), s.revision(), &v, &DrawingProviders::default())
                .unwrap();
            let ViewEvaluation::Ready { vectors, .. } = result else {
                panic!("not ready")
            };
            let plan_ellipses: Vec<_> = vectors
                .iter()
                .filter(|v| {
                    v.role == VectorRole::Visible && matches!(v.curve, VectorCurve::Ellipse { .. })
                })
                .collect();
            let limbs = vectors
                .iter()
                .filter(|v| {
                    v.role == VectorRole::Visible && matches!(v.curve, VectorCurve::Line { .. })
                })
                .count();
            let roots: Vec<_> = vectors
                .iter()
                .filter(|v| v.role == VectorRole::Hidden)
                .collect();
            if kind == PlantKind::Tree {
                assert_eq!(plan_ellipses.len(), 2);
                assert_eq!(limbs, 9);
                let [root] = roots.as_slice() else {
                    panic!("one planning outline")
                };
                assert!(
                    matches!(root.curve, VectorCurve::Ellipse {center, major_mm, minor_mm, ..}
                    if center == [5000., 6000.] && major_mm == 2400. && minor_mm == 2400.)
                );
                assert!(plan_ellipses.iter().any(
                    |v| matches!(v.curve, VectorCurve::Ellipse { center, major_mm, .. }
                    if center == [5000., 6000.] && (major_mm - 150.).abs() < 1e-7)
                ));
            } else {
                assert_eq!(plan_ellipses.len(), 4);
                assert_eq!(limbs, 0);
                assert!(roots.is_empty());
                assert_eq!(
                    plan_ellipses
                        .iter()
                        .filter(|v| matches!(v.curve, VectorCurve::Ellipse {
                    center, major_mm, ..
                } if center != [5000., 6000.] && (major_mm - 200.).abs() < 1e-7))
                        .count(),
                    3
                );
            }
            let expected = spread;
            let outer = plan_ellipses.iter().find(|v| matches!(v.curve,
                VectorCurve::Ellipse { major_mm, .. } if (major_mm * 2. - expected).abs() < 1e-7
            )).unwrap();
            let VectorCurve::Ellipse {
                center,
                major_mm,
                minor_mm,
                ..
            } = outer.curve
            else {
                unreachable!()
            };
            assert_eq!(center, [5000., 6000.]);
            assert!((major_mm - minor_mm).abs() < 1e-8);
            assert_eq!(outer.role, VectorRole::Visible);
            assert_eq!(
                major_mm * 2. / denominator as f64,
                expected / denominator as f64
            );
        }
    }
}
#[test]
fn dimension_edits_visibility_and_history_share_the_original_pin() {
    let (mut s, request) = placed(PlantKind::Tree);
    let pin = multicad_core::symbols::read_instance(s.document(), request.placement.record)
        .unwrap()
        .pin;
    let mut settings = request.settings.clone();
    settings.plan_visible = false;
    s.commit(
        plants::prepare_edit(
            &s,
            s.revision(),
            actor(),
            request.placement.record,
            5000.,
            3000.,
            settings,
        )
        .unwrap(),
    )
    .unwrap();
    let model = Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    let v = view(request.placement.instance, 100);
    assert!(
        model
            .drawing_view(s.document(), s.revision(), &v, &DrawingProviders::default())
            .is_err()
    );
    let mut section = v.clone();
    section.kind = ViewKind::Section {
        offset_mm: 0.,
        range: SectionRange::Unlimited,
        window: SectionWindow::default(),
    };
    let ViewEvaluation::Ready { vectors, .. } = model
        .drawing_view(
            s.document(),
            s.revision(),
            &section,
            &DrawingProviders::default(),
        )
        .unwrap()
    else {
        panic!()
    };
    assert!(!vectors.is_empty());
    assert!(vectors.iter().any(|v| v.role == VectorRole::Section));
    let mut elevation = v.clone();
    elevation.frame = ReferenceFrame {
        origin_mm: [0.; 3],
        u: [1., 0., 0.],
        v: [0., 0., 1.],
    };
    assert!(
        model
            .drawing_view(
                s.document(),
                s.revision(),
                &elevation,
                &DrawingProviders::default()
            )
            .is_ok()
    );
    s.undo(s.revision(), actor()).unwrap();
    let model = Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    assert!(
        model
            .drawing_view(s.document(), s.revision(), &v, &DrawingProviders::default())
            .is_ok()
    );
    assert_eq!(
        multicad_core::symbols::read_instance(s.document(), request.placement.record)
            .unwrap()
            .pin,
        pin
    );
}
#[test]
fn resized_and_moved_plant_updates_solved_plan_label_and_native_height_together() {
    let (mut s, placed) = placed(PlantKind::Tree);
    let record = placed.placement.record;
    let request = plants::PlantEditRequest {
        record,
        height_mm: 7000.,
        spread_mm: 3000.,
        tree_dimensions: Some(plants::PlantTreeDimensions {
            trunk_diameter_mm: 380.,
            crown_clearance_mm: 2800.,
            root_diameter_mm: 5100.,
            root_depth_mm: 950.,
        }),
        name: "T1 moved".into(),
        settings: plants::PlantInstance {
            symbol_instance: record,
            size_basis: plants::SizeBasis::Current,
            label: Some("T1".into()),
            plan_visible: true,
        },
        move_by: plants::planar_move(
            s.document(),
            s.parameters(),
            record,
            [7000., 8000., 300.],
            45.,
        )
        .unwrap(),
    };
    s.commit(plants::prepare_edit_request(&s, s.revision(), actor(), &request).unwrap())
        .unwrap();
    let model = Compiler::default()
        .compile(s.document(), s.revision())
        .unwrap();
    let ViewEvaluation::Ready {
        vectors, labels, ..
    } = model
        .drawing_view(
            s.document(),
            s.revision(),
            &view(placed.placement.instance, 100),
            &DrawingProviders::default(),
        )
        .unwrap()
    else {
        panic!()
    };
    for (role, radius) in [
        (VectorRole::Visible, 1500.),
        (VectorRole::Visible, 190.),
        (VectorRole::Hidden, 2550.),
    ] {
        assert!(vectors.iter().any(|v| v.role == role && matches!(v.curve, VectorCurve::Ellipse {
            center, major_mm, minor_mm, ..
        } if center == [7000., 8000.] && (major_mm - radius).abs() < 1e-7 && (minor_mm - radius).abs() < 1e-7)));
    }
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].text, "T1");
    assert_eq!(labels[0].at_mm, [7000., 8000.]);
    let bounds = model.snapshot().occurrences[&placed.placement.instance].bounds;
    assert!((bounds.min[2] - 300.).abs() < 1e-5);
    assert!((bounds.max[2] - 7300.).abs() < 1e-5);
}

#[test]
fn tree_placed_as_a_canonical_library_symbol_keeps_its_root_space() {
    use multicad_core::symbols::{self, SymbolPlaceRequest};

    let mut session = Session::new(Document::new("Plant library").unwrap()).unwrap();
    let definition = plants::generic_definition(PlantKind::Tree).unwrap();
    let imported = symbols::prepare_import(&session, 0, actor(), &definition).unwrap();
    session.commit(imported.prepared).unwrap();
    let placement = SymbolPlaceRequest::new(
        session.document(),
        imported.definition,
        "Library tree",
        Default::default(),
        Placement::default(),
    )
    .unwrap();
    session
        .commit(
            symbols::prepare_place(&session, 1, actor(), &placement)
                .unwrap()
                .prepared,
        )
        .unwrap();
    let model = Compiler::default().compile(session.document(), 2).unwrap();
    let root = model.snapshot().plant_root_spaces[&placement.instance];
    let defaults = plants::PlantTreeDimensions::default();
    assert_eq!(root.diameter_mm, defaults.root_diameter_mm);
    assert_eq!(root.depth_mm, defaults.root_depth_mm);
}

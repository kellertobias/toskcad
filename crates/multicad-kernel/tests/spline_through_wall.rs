use multicad_core::{
    document::EntityId,
    references::{Origin, TopologyKind},
};
use multicad_kernel::{
    BSpline2d, BooleanOperation, CurvedEdge2d, CurvedProfile, GeometryPolicy, PlaneFrame, Solid,
    rust_kernel::{Rational, spline_sweep::Edge},
};

fn stock() -> Solid {
    Solid::rust_box(
        EntityId::new().uuid_bits(),
        [10, 4, 5].map(|size| Rational::new(size, 1).unwrap()),
        PlaneFrame::default(),
        GeometryPolicy::default(),
    )
    .unwrap()
}

fn architecture_wall_stock([c, s]: [f64; 2]) -> Solid {
    let feature = EntityId::new();
    let points = [[0., 0.], [10., 0.], [10., 4.], [0., 4.]];
    let outer = (0..points.len())
        .map(|i| CurvedEdge2d::Line {
            a: points[i],
            b: points[(i + 1) % points.len()],
        })
        .collect();
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0., 0., -3.],
            u: [c, s, 0.],
            v: [-s, c, 0.],
        },
        outer,
        holes: vec![],
    };
    let names = (0..points.len())
        .map(|i| Origin {
            source: feature,
            role: format!("wall.{i}"),
        })
        .collect::<Vec<_>>();
    Solid::rust_extrude_between_planes_named(
        &profile,
        [0., 0., 1.],
        [0., 5.].map(|z| PlaneFrame {
            origin: [0., 0., z],
            ..Default::default()
        }),
        feature,
        &names,
        GeometryPolicy::default(),
    )
    .unwrap()
}

fn cutter(middle_controls_y: f64, offset: f64) -> (CurvedProfile, Vec<Origin>) {
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [offset, 0., 0.],
            ..Default::default()
        },
        outer: vec![
            CurvedEdge2d::Line {
                a: [2., -3.],
                b: [8., -3.],
            },
            CurvedEdge2d::Line {
                a: [8., -3.],
                b: [8., -2.],
            },
            CurvedEdge2d::BSpline(BSpline2d {
                degree: 3,
                poles: vec![
                    [8., -2.],
                    [6., middle_controls_y],
                    [4., middle_controls_y],
                    [2., -2.],
                ],
                knots: vec![0., 1.],
                multiplicities: vec![4, 4],
                weights: None,
            }),
            CurvedEdge2d::Line {
                a: [2., -2.],
                b: [2., -3.],
            },
        ],
        holes: vec![],
    };
    let owner = EntityId::new();
    let names = (0..profile.outer.len())
        .map(|i| Origin {
            source: owner,
            role: format!("cutout.{i}"),
        })
        .collect();
    (profile, names)
}

#[test]
fn a_spline_crossing_one_stock_edge_keeps_a_true_cut_and_layer_identity() {
    let (wall, layer) = (EntityId::new(), EntityId::new());
    let stock = architecture_wall_stock([1., 0.])
        .with_component_origin(wall, layer)
        .unwrap();
    let (profile, names) = cutter(3., 0.);
    let feature = EntityId::new();
    let result = stock
        .rust_cut_profile_through(&profile, 5., feature, &names, None)
        .unwrap()
        .unwrap();
    assert_eq!(result.solid_count().unwrap(), 1);
    // The true intersection is the positive part of y = -2 + 15t(1-t),
    // and x traverses its six-millimeter interval at constant speed.
    let expected = 5. * (40. - 7. * (7_f64 / 15.).sqrt());
    assert!((result.volume_mm3().unwrap() - expected).abs() < 1e-6);
    assert_eq!(stock.volume_mm3().unwrap(), 200.);
    assert!(
        result
            .rust_spline_sweep_data()
            .unwrap()
            .0
            .outline()
            .iter()
            .any(|edge| matches!(edge, Edge::Cubic(_)))
    );
    let layer_origin = Origin {
        source: wall,
        role: format!("component/{layer}"),
    };
    let topology = result.topology_snapshot(feature, 0).unwrap();
    assert!(
        topology
            .elements
            .iter()
            .filter(|e| e.key.kind == TopologyKind::Face)
            .all(|face| face.origins.contains(&layer_origin))
    );
    result
        .manufacturing_mesh_with_receipt(Default::default())
        .unwrap();
}

#[test]
fn circle_crossing_architecture_wall_stock_remains_analytic() {
    let policy = GeometryPolicy::default();
    let wall = architecture_wall_stock([1., 0.]);
    let feature = EntityId::new();
    let circle = CurvedProfile {
        frame: PlaneFrame::default(),
        outer: vec![CurvedEdge2d::Circle {
            center: [5., 0.],
            radius_mm: 1.,
        }],
        holes: vec![],
    };
    let tool = Solid::rust_extrude_normal_profile_named(
        &circle,
        5.,
        feature,
        &[Origin {
            source: feature,
            role: "opening circle".into(),
        }],
        policy,
    )
    .unwrap();
    let result = wall
        .boolean(&tool, BooleanOperation::Subtract, policy)
        .unwrap()
        .unwrap();
    assert_eq!(result.solid_count().unwrap(), 1);
    assert!((result.volume_mm3().unwrap() - (200. - 2.5 * std::f64::consts::PI)).abs() < 1e-6);
    assert!(
        (wall.rust_occupied_overlap_volume(&tool, policy).unwrap() - 2.5 * std::f64::consts::PI)
            .abs()
            < 1e-6
    );
}

#[test]
fn exact_curve_cells_cut_circular_and_spline_openings_in_turned_walls() {
    let [c, s] = [0.998_629_534_754_573_8, 0.052_335_956_242_943_835];
    let wall = architecture_wall_stock([c, s]);
    let rotate = |[x, y]: [f64; 2]| [c * x - s * y, s * x + c * y];
    let feature = EntityId::new();
    let circle = CurvedProfile {
        frame: PlaneFrame::default(),
        outer: vec![CurvedEdge2d::Circle {
            center: rotate([5., 0.]),
            radius_mm: 1.,
        }],
        holes: vec![],
    };
    let arc_cut = wall
        .rust_cut_profile_through(
            &circle,
            5.,
            feature,
            &[Origin {
                source: feature,
                role: "opening circle".into(),
            }],
            None,
        )
        .unwrap()
        .unwrap();
    assert!((arc_cut.volume_mm3().unwrap() - (200. - 2.5 * std::f64::consts::PI)).abs() < 1e-6);
    let topology = arc_cut.topology_snapshot(feature, 0).unwrap();
    assert!(topology.elements.iter().any(|element| matches!(
        element.geometry, Some(multicad_core::references::AnalyticGeometry::CircularArc { radius_mm, .. })
            if (radius_mm - 1.).abs() < 1e-6
    )));

    let (mut spline, names) = cutter(3., 0.);
    for edge in &mut spline.outer {
        match edge {
            CurvedEdge2d::Line { a, b } => {
                *a = rotate(*a);
                *b = rotate(*b);
            }
            CurvedEdge2d::BSpline(spline) => spline
                .poles
                .iter_mut()
                .for_each(|pole| *pole = rotate(*pole)),
            _ => unreachable!("line and spline fixture"),
        }
    }
    let spline_cut = wall
        .rust_cut_profile_through(&spline, 5., feature, &names, None)
        .unwrap()
        .unwrap();
    assert!(
        (spline_cut.volume_mm3().unwrap() - 5. * (40. - 7. * (7_f64 / 15.).sqrt())).abs() < 1e-6
    );
    assert!(
        spline_cut
            .rust_spline_sweep_data()
            .unwrap()
            .0
            .outline()
            .iter()
            .any(|edge| matches!(edge, Edge::Cubic(_)))
    );
}

#[test]
fn trimmed_spline_wall_join_reuses_one_certified_intersection() {
    let policy = GeometryPolicy::default();
    let wall = Solid::rust_box(
        EntityId::new().uuid_bits(),
        [4000, 200, 2200].map(|size| Rational::new(size, 1).unwrap()),
        PlaneFrame {
            origin: [1000., 2375., 0.],
            ..Default::default()
        },
        policy,
    )
    .unwrap();
    let feature = EntityId::new();
    let outline = CurvedProfile {
        frame: PlaneFrame::default(),
        outer: vec![
            CurvedEdge2d::Line {
                a: [1300., 1700.],
                b: [2500., 1700.],
            },
            CurvedEdge2d::Arc {
                center: [2500., 2100.],
                a: [2500., 1700.],
                b: [2900., 2100.],
                clockwise: false,
            },
            CurvedEdge2d::BSpline(BSpline2d {
                degree: 3,
                poles: vec![
                    [2900., 2100.],
                    [2900., 2300.],
                    [2700., 2500.],
                    [2500., 2500.],
                ],
                knots: vec![0., 1.],
                multiplicities: vec![4, 4],
                weights: None,
            }),
            CurvedEdge2d::Line {
                a: [2500., 2500.],
                b: [1300., 2500.],
            },
            CurvedEdge2d::Line {
                a: [1300., 2500.],
                b: [1300., 1700.],
            },
        ],
        holes: vec![],
    };
    let origins = (0..outline.outer.len())
        .map(|i| Origin {
            source: feature,
            role: format!("opening curve {i}"),
        })
        .collect::<Vec<_>>();
    let result = wall
        .rust_cut_profile_through(&outline, 2200., feature, &origins, None)
        .unwrap()
        .unwrap();
    let sweep = result.rust_spline_sweep_data().unwrap().0;
    assert!((sweep.area_mm2() - 626812.5).abs() < 1e-6);
    assert!(
        sweep
            .outline()
            .iter()
            .any(|edge| matches!(edge, Edge::Cubic(_)))
    );
    assert_eq!(result.solid_count().unwrap(), 1);
}

#[test]
fn a_disjoint_cut_is_empty_and_a_partial_depth_or_disconnected_result_is_refused() {
    let stock = stock();
    let (away, names) = cutter(3., 20.);
    assert!(
        stock
            .rust_cut_profile_through(&away, 5., EntityId::new(), &names, None)
            .unwrap()
            .is_none()
    );
    let (near, names) = cutter(3., 0.);
    let partial = stock
        .rust_cut_profile_through(&near, 4., EntityId::new(), &names, None)
        .err()
        .unwrap();
    assert!(partial.to_string().contains("full receiving height"));
    let (across, names) = cutter(10., 0.);
    let split = stock
        .rust_cut_profile_through(&across, 5., EntityId::new(), &names, None)
        .err()
        .unwrap();
    assert!(split.to_string().contains("split the receiving solid"));
    assert_eq!(stock.volume_mm3().unwrap(), 200.);
}

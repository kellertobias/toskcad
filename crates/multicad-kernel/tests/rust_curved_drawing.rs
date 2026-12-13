use multicad_core::{
    document::EntityId,
    drawings::{VectorCurve, VectorRole},
    references::Origin,
};
use multicad_kernel::{
    BooleanOperation, CircularPocketTool, DrawingProjection, DrawingSolid, GeometryErrorKind,
    GeometryPolicy, PlaneFrame, ProjectedVector, RigidTransform, Solid, project_drawing,
    rust_kernel::{Circle, Rational, cylinder::AxialCylinder, polygon::PolygonPrism},
};
use multicad_precision::PortableMath as _;
use std::f64::consts::TAU;

type Point = [f64; 2];

fn project(solid: &Solid, options: DrawingProjection) -> Vec<ProjectedVector> {
    project_drawing(&[DrawingSolid { solid, hatch: None }], options).unwrap()
}

fn stock() -> Solid {
    let int = |n| Rational::new(n, 1).unwrap();
    let circle = Circle::new([int(0); 2], int(5)).unwrap();
    let cylinder = AxialCylinder::new(1, circle, int(0), int(12)).unwrap();
    Solid::from_axial_cylinder(cylinder, PlaneFrame::default(), Default::default()).unwrap()
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn on_curve(point: Point, curve: &VectorCurve) -> bool {
    let tolerance = 1e-6;
    match curve {
        VectorCurve::Line { a, b } => {
            let [dx, dy] = sub(*b, *a);
            let length = dx.portable_hypot(dy);
            let delta = sub(point, *a);
            let along = dot(delta, [dx / length, dy / length]);
            (-tolerance..=length + tolerance).contains(&along)
                && dot(delta, [-dy / length, dx / length]).abs() < tolerance
        }
        VectorCurve::Ellipse {
            center,
            u,
            v,
            major_mm,
            minor_mm,
            start_rad,
            end_rad,
        } => {
            let delta = sub(point, *center);
            let [x, y] = [dot(delta, *u) / major_mm, dot(delta, *v) / minor_mm];
            let angle = y.portable_atan2(x);
            (x.portable_hypot(y) - 1.).abs() * major_mm < tolerance
                && (-2..=2).any(|k| {
                    (start_rad - tolerance..=end_rad + tolerance)
                        .contains(&(angle + f64::from(k) * TAU))
                })
        }
        _ => panic!("Expected a line or ellipse"),
    }
}

fn assert_layer_coverage(actual: &[ProjectedVector], expected: &[ProjectedVector]) {
    for vector in actual {
        assert_eq!(vector.source_index, 0);
        for point in &vector.preview_mm {
            assert!(
                expected.iter().any(|target| {
                    target.role == vector.role && on_curve(*point, &target.curve)
                }),
                "{:?} point {point:?} missing from {:?}",
                vector.role,
                expected
                    .iter()
                    .map(|v| (&v.role, &v.curve))
                    .collect::<Vec<_>>()
            );
        }
    }
}

#[test]
fn translated_rotated_cylinder_matches_independent_occt_in_both_view_directions() {
    let origin = [11., -12., 4.];
    let placement = RigidTransform {
        rotation: [[0.8, 0., 0.6], [0.6, 0., -0.8], [0., 1., 0.]],
        translation_mm: origin,
    };
    let rust = stock().transformed(placement).unwrap();
    let native = Solid::cylinder(
        PlaneFrame {
            origin,
            u: [0.8, 0.6, 0.],
            v: [0., 0., 1.],
        },
        5.,
        12.,
        Default::default(),
    )
    .unwrap();
    for sign in [-1., 1.] {
        let options = DrawingProjection {
            frame: PlaneFrame {
                origin: [2., -5., 3.],
                u: [1., 0., 0.],
                v: [0., 0.8 * sign, 0.6 * sign],
            },
            hidden_lines: true,
            ..Default::default()
        };
        let rust = project(&rust, options);
        let native = project(&native, options);
        assert_eq!(
            rust.iter().filter(|v| v.role == VectorRole::Hidden).count(),
            1
        );
        assert_eq!(
            rust.iter()
                .filter(|v| matches!(v.curve, VectorCurve::Line { .. }))
                .count(),
            2
        );
        assert_layer_coverage(&rust, &native);
        assert_layer_coverage(&native, &rust);
    }
}

#[test]
fn end_on_circle_and_side_on_diameters_retain_the_native_shape_and_layers() {
    let rust = stock();
    let native = Solid::cylinder(PlaneFrame::default(), 5., 12., Default::default()).unwrap();
    let options = DrawingProjection {
        hidden_lines: true,
        ..Default::default()
    };
    let end = project(&rust, options);
    let native_end = project(&native, options);
    assert_eq!(end.len(), 2);
    assert_layer_coverage(&end, &native_end);
    assert_layer_coverage(&native_end, &end);
    let side = DrawingProjection {
        frame: PlaneFrame {
            v: [0., 0., 1.],
            ..PlaneFrame::default()
        },
        ..options
    };
    let rust_side = project(&rust, side);
    let native_side = project(&native, side);
    assert_eq!(rust_side.len(), 6);
    assert!(
        rust_side
            .iter()
            .all(|v| matches!(v.curve, VectorCurve::Line { .. }))
    );
    assert_layer_coverage(&native_side, &rust_side);
    for role in [VectorRole::Visible, VectorRole::Hidden] {
        for (axis, extent) in [[-5., 5.], [0., 12.]].into_iter().enumerate() {
            for shape in [&rust_side, &native_side] {
                let bounds = |shape: &[ProjectedVector]| {
                    shape
                        .iter()
                        .filter(|v| v.role == role)
                        .flat_map(|v| v.preview_mm.iter().map(|point| point[axis]))
                        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
                            [lo.min(x), hi.max(x)]
                        })
                };
                for (actual, expected) in bounds(shape).into_iter().zip(extent) {
                    assert!((actual - expected).abs() < 1e-6);
                }
            }
        }
    }
}

#[test]
fn detail_bounds_each_output_and_budget_failures_do_not_publish_partial_curves() {
    let rust = stock();
    let native = Solid::cylinder(PlaneFrame::default(), 5., 12., Default::default()).unwrap();
    let options = DrawingProjection {
        frame: PlaneFrame {
            v: [0., 0.8, 0.6],
            ..PlaneFrame::default()
        },
        hidden_lines: true,
        detail: Some(([4., 2.], 2.5)),
        ..Default::default()
    };
    let detail = project(&rust, options);
    assert!(
        detail
            .iter()
            .any(|v| matches!(v.curve, VectorCurve::Ellipse { .. }))
    );
    assert!(
        detail
            .iter()
            .any(|v| matches!(v.curve, VectorCurve::Line { .. }))
    );
    assert!(detail.iter().flat_map(|v| &v.preview_mm).all(|point| {
        let [x, y] = sub(*point, [4., 2.]);
        x.portable_hypot(y) <= 2.5 + 1e-9
    }));
    let native_detail = project(&native, options);
    assert_layer_coverage(&detail, &native_detail);
    assert_layer_coverage(&native_detail, &detail);
    for options in [
        DrawingProjection {
            maximum_curves: 1,
            ..options
        },
        DrawingProjection {
            maximum_points: 3,
            ..options
        },
    ] {
        let result = project_drawing(
            &[DrawingSolid {
                solid: &rust,
                hatch: None,
            }],
            options,
        );
        assert_eq!(result.unwrap_err().kind, GeometryErrorKind::Limit);
    }
}

fn annulus() -> Solid {
    Solid::rust_annulus(
        3.,
        6.,
        2.5,
        EntityId::new(),
        PlaneFrame::default(),
        Default::default(),
    )
    .unwrap()
}

#[test]
fn native_and_rust_annulus_agree_on_visible_end_and_oblique_bore_rims() {
    let rust = annulus();
    let policy = Default::default();
    let frame = PlaneFrame::default();
    let native = Solid::cylinder(frame, 6., 2.5, policy)
        .unwrap()
        .boolean(
            &Solid::cylinder(frame, 3., 2.5, policy).unwrap(),
            BooleanOperation::Subtract,
            policy,
        )
        .unwrap()
        .unwrap();
    for frame in [
        frame,
        PlaneFrame {
            v: [0., 0.8, 0.6],
            ..frame
        },
        PlaneFrame {
            v: [0., -0.8, -0.6],
            ..frame
        },
    ] {
        let options = DrawingProjection {
            frame,
            hidden_lines: false,
            ..Default::default()
        };
        let rust = project(&rust, options);
        let native = project(&native, options);
        assert!(
            rust.iter().any(
                |v| matches!(v.curve, VectorCurve::Ellipse { major_mm, .. } if major_mm == 3.)
            )
        );
        assert_layer_coverage(&rust, &native);
        assert_layer_coverage(&native, &rust);
    }
}

#[test]
fn disjoint_round_and_planar_sources_share_the_view_and_global_output_budget() {
    let ring = annulus();
    let second = annulus()
        .transformed(RigidTransform {
            translation_mm: [0., 20., 0.],
            ..Default::default()
        })
        .unwrap();
    let int = |n| Rational::new(n, 1).unwrap();
    let box_at = |x| {
        Solid::rust_box(
            EntityId::new().uuid_bits(),
            [int(3); 3],
            PlaneFrame {
                origin: [x, -1., 1.],
                ..PlaneFrame::default()
            },
            Default::default(),
        )
        .unwrap()
    };
    let block = box_at(15.);
    let sources = |block| [block, &ring, &second].map(|solid| DrawingSolid { solid, hatch: None });
    let options = DrawingProjection::default();
    let combined = project_drawing(&sources(&block), options).unwrap();
    for (index, solid) in [&block, &ring, &second].into_iter().enumerate() {
        let isolated = project(solid, options);
        let portion: Vec<_> = combined
            .iter()
            .filter(|v| v.source_index == index)
            .cloned()
            .map(|mut v| {
                v.source_index = 0;
                v
            })
            .collect();
        assert_eq!(portion, isolated);
    }
    for restricted in [
        DrawingProjection {
            maximum_curves: combined.len() as u32 - 1,
            ..options
        },
        DrawingProjection {
            maximum_points: combined
                .iter()
                .map(|v| v.preview_mm.len() as u32)
                .sum::<u32>()
                - 1,
            ..options
        },
    ] {
        assert_eq!(
            project_drawing(&sources(&block), restricted)
                .unwrap_err()
                .kind,
            GeometryErrorKind::Limit
        );
    }
    let overlapping = box_at(0.);
    let overlap = project_drawing(&sources(&overlapping), options).unwrap();
    assert!(overlap.iter().any(|v| v.source_index == 0));
    assert!(overlap.iter().any(|v| v.source_index == 1));
}

#[test]
fn planar_foreground_splits_the_circular_rim_at_both_straight_sides() {
    let cylinder = stock();
    let int = |n| Rational::new(n, 1).unwrap();
    let blocker = Solid::rust_box(
        EntityId::new().uuid_bits(),
        [int(2), int(14), int(2)],
        PlaneFrame {
            origin: [-1., -7., 14.],
            ..Default::default()
        },
        Default::default(),
    )
    .unwrap();
    let sources = [&cylinder, &blocker].map(|solid| DrawingSolid { solid, hatch: None });
    for hidden_lines in [false, true] {
        let vectors = project_drawing(
            &sources,
            DrawingProjection {
                hidden_lines,
                ..Default::default()
            },
        )
        .unwrap();
        let coverage = |point, role| {
            vectors.iter().any(|vector| {
                vector.source_index == 0 && vector.role == role && on_curve(point, &vector.curve)
            })
        };
        for x in [-5., 5.] {
            assert!(coverage([x, 0.], VectorRole::Visible));
        }
        for y in [-5., 5.] {
            assert!(!coverage([0., y], VectorRole::Visible));
            assert_eq!(coverage([0., y], VectorRole::Hidden), hidden_lines);
        }
    }
}

#[test]
fn foreground_cylinder_splits_rear_lines_at_its_exact_silhouette() {
    let front = stock();
    let int = |n| Rational::new(n, 1).unwrap();
    let back = Solid::rust_box(
        EntityId::new().uuid_bits(),
        [int(16), int(2), int(2)],
        PlaneFrame {
            origin: [-8., -1., -4.],
            ..Default::default()
        },
        Default::default(),
    )
    .unwrap();
    let draw = |hidden_lines| {
        project_drawing(
            &[&back, &front].map(|solid| DrawingSolid { solid, hatch: None }),
            DrawingProjection {
                hidden_lines,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let root = 24_f64.sqrt();
    for hidden_lines in [false, true] {
        let output = draw(hidden_lines);
        let line_coverage = |x, y, role| {
            output.iter().any(|vector| {
                vector.source_index == 0 && vector.role == role && on_curve([x, y], &vector.curve)
            })
        };
        for y in [-1., 1.] {
            assert!(line_coverage(root, y, VectorRole::Visible));
            assert!(line_coverage(-root, y, VectorRole::Visible));
            assert!(!line_coverage(0., y, VectorRole::Visible));
            assert_eq!(line_coverage(0., y, VectorRole::Hidden), hidden_lines);
        }
        assert!(output.iter().any(|vector| vector.source_index == 1
            && vector.role == VectorRole::Visible
            && matches!(vector.curve, VectorCurve::Ellipse { major_mm: 5., .. })));
    }
}

#[test]
fn transverse_annulus_section_depth_distinguishes_cut_retained_and_empty_views() {
    let ring = annulus();
    let draw = |offset, range| {
        project(
            &ring,
            DrawingProjection {
                section_offset_mm: Some(offset),
                section_depth_mm: range,
                ..Default::default()
            },
        )
    };
    for depth in [None, Some(0.4)] {
        let cut = draw(1., depth);
        assert_eq!(cut.len(), 2);
        assert!(cut.iter().all(|v| v.role == VectorRole::Section));
        assert!(cut.iter().all(|v| matches!(
            v.curve,
            VectorCurve::Ellipse {
                major_mm: 3. | 6.,
                ..
            }
        )));
    }
    assert!(draw(-1., None).is_empty());
    assert!(draw(3., Some(0.4)).is_empty());
    let retained = draw(3., Some(1.));
    assert_eq!(retained, project(&ring, DrawingProjection::default()));
    // A section along the axis cuts the wall in two rectangles (CAD-346).
    let lengthwise = project_drawing(
        &[DrawingSolid {
            solid: &ring,
            hatch: None,
        }],
        DrawingProjection {
            frame: PlaneFrame {
                v: [0., 0., 1.],
                ..PlaneFrame::default()
            },
            section_offset_mm: Some(0.),
            ..Default::default()
        },
    );
    let cut: Vec<_> = lengthwise
        .unwrap()
        .into_iter()
        .filter(|vector| vector.role == VectorRole::Section)
        .collect();
    assert_eq!(cut.len(), 8);
    assert!(cut.iter().all(|vector| matches!(
        vector.curve,
        VectorCurve::Line { a, b } if a[0].abs().min(b[0].abs()) >= 3. - 1e-9
            && a[0].abs().max(b[0].abs()) <= 6. + 1e-9
    )));
}

#[test]
fn retained_section_shows_an_exact_blind_opening_where_the_cut_crosses_it() {
    let policy = GeometryPolicy::default();
    let owner = EntityId::new();
    let int = |value| Rational::new(value, 1).unwrap();
    let ring = [[0, 0], [20, 0], [20, 16], [0, 16]].map(|point| point.map(int));
    let origins: [Origin; 4] = std::array::from_fn(|i| Origin {
        source: owner,
        role: format!("test.edge.{i}"),
    });
    let stock = Solid::from_polygon_prism(
        PolygonPrism::new(vec![ring.to_vec()], int(12)).unwrap(),
        PlaneFrame::default(),
        owner,
        &origins,
        &[false; 4],
        policy,
    )
    .unwrap()
    .rust_drill_circular_pockets(
        &[CircularPocketTool {
            frame: PlaneFrame {
                origin: [0., 0., 13.],
                ..Default::default()
            },
            center_uv: [10., 8.],
            radius_mm: 2.,
            displacement_mm: [0., 0., -5.],
            origin: Origin {
                source: owner,
                role: "test.blind-opening".into(),
            },
        }],
        policy,
    )
    .unwrap();
    let cut = project(
        &stock,
        DrawingProjection {
            section_offset_mm: Some(10.),
            ..Default::default()
        },
    );
    for role in [VectorRole::Visible, VectorRole::Section] {
        let vectors = cut
            .iter()
            .filter(|vector| vector.role == role)
            .collect::<Vec<_>>();
        assert_eq!(vectors.len(), 5);
        let rims = vectors
            .iter()
            .filter(|v| {
                matches!(
                    v.curve,
                    VectorCurve::Ellipse {
                        center: [10., 8.],
                        major_mm: 2.,
                        minor_mm: 2.,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(rims, 1);
    }
    let below_floor = project(
        &stock,
        DrawingProjection {
            section_offset_mm: Some(7.),
            ..Default::default()
        },
    );
    assert_eq!(below_floor.len(), 8);
    assert!(
        below_floor
            .iter()
            .all(|v| matches!(v.curve, VectorCurve::Line { .. }))
    );
}

#[test]
fn detail_window_uses_source_coordinates_and_excludes_an_occluder_after_reprojection() {
    use multicad_core::{
        drawings::{DetailWindow, DrawingView, Scale, ViewKind, ViewSource},
        references::ReferenceFrame,
    };
    let int = |n| Rational::new(n, 1).unwrap();
    let block = |x| {
        Solid::rust_box(
            EntityId::new().uuid_bits(),
            [int(4), int(8), int(6)],
            PlaneFrame {
                origin: [x, 10., 0.],
                ..Default::default()
            },
            Default::default(),
        )
        .unwrap()
    };
    let rear = block(20.);
    let front = block(50.);
    let solids = [&rear, &front].map(|solid| DrawingSolid { solid, hatch: None });
    let source = ReferenceFrame {
        origin_mm: [0.; 3],
        u: [1., 0., 0.],
        v: [0., 1., 0.],
    };
    for half_height_mm in [None, Some(5.)] {
        let view = DrawingView {
            id: EntityId::new(),
            name: "Side detail".into(),
            source: ViewSource::Model {
                entities: vec![EntityId::new()],
            },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u: [0., 1., 0.],
                v: [0., 0., 1.],
            },
            kind: ViewKind::Detail {
                center_mm: [22., 14.],
                radius_mm: 6.,
                window: Some(DetailWindow {
                    parent: None,
                    frame: source,
                    half_height_mm,
                    connectors: false,
                    depth_mm: 3.,
                }),
            },
            position_mm: [100., 100.],
            scale: Scale {
                numerator: 2,
                denominator: 1,
            },
            hidden_lines: false,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        };
        let vectors =
            multicad_kernel::project_detail_window(&solids, Default::default(), &view).unwrap();
        assert_eq!(view.detail_center(), [14., 3.]);
        assert!(!vectors.is_empty());
        assert!(
            vectors
                .iter()
                .all(|v| v.source_index == 0 && v.role == VectorRole::Visible)
        );
        for corner in [[10., 0.], [18., 0.], [10., 6.], [18., 6.]] {
            assert!(
                vectors
                    .iter()
                    .flat_map(|v| &v.preview_mm)
                    .any(|p| (p[0] - corner[0]).abs() < 1e-6 && (p[1] - corner[1]).abs() < 1e-6)
            );
        }
        if half_height_mm.is_none() {
            // The cropped edge of a taller blocker lies inside its face.
            // Only the middle of the rear edge disappears in the side view.
            let blocker = Solid::rust_box(
                EntityId::new().uuid_bits(),
                [int(4), int(16), int(12)],
                PlaneFrame {
                    origin: [27., 6., -3.],
                    ..Default::default()
                },
                Default::default(),
            )
            .unwrap();
            let partial = [&rear, &blocker].map(|solid| DrawingSolid { solid, hatch: None });
            let clipped =
                multicad_kernel::project_detail_window(&partial, Default::default(), &view)
                    .unwrap();
            let ends = clipped
                .iter()
                .filter(|v| v.source_index == 0)
                .flat_map(|v| &v.preview_mm)
                .filter(|p| p[1].abs() < 1e-6)
                .map(|p| p[0])
                .collect::<Vec<_>>();
            for expected in [10., 14. - 11f64.sqrt(), 14. + 11f64.sqrt(), 18.] {
                assert!(
                    ends.iter().any(|x| (x - expected).abs() < 0.001),
                    "{ends:?}"
                );
            }
        }
    }
}

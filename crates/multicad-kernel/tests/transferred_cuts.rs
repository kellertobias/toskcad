use multicad_core::{
    document::EntityId,
    references::{AnalyticGeometry, Origin, TopologyKind},
};

use multicad_kernel::*;
fn p() -> GeometryPolicy {
    Default::default()
}
fn origin(id: EntityId, role: &str) -> Origin {
    Origin {
        source: id,
        role: role.into(),
    }
}
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-5, "{a} != {b}");
}
fn rect(frame: PlaneFrame, a: [f64; 2], b: [f64; 2]) -> CurvedProfile {
    let points = [a, [b[0], a[1]], b, [a[0], b[1]]];
    CurvedProfile {
        frame,
        outer: (0..4)
            .map(|i| CurvedEdge2d::Line {
                a: points[i],
                b: points[(i + 1) % 4],
            })
            .collect(),
        holes: vec![],
    }
}
fn circle(frame: PlaneFrame, center: [f64; 2], r: f64) -> CurvedProfile {
    CurvedProfile {
        frame,
        outer: vec![CurvedEdge2d::Circle {
            center,
            radius_mm: r,
        }],
        holes: vec![],
    }
}
fn names(n: usize) -> Vec<Origin> {
    (0..n)
        .map(|_| origin(EntityId::new(), "source-curve"))
        .collect()
}
fn xy(z: f64) -> PlaneFrame {
    PlaneFrame {
        origin: [0., 0., z],
        ..Default::default()
    }
}

#[test]
fn rust_transfer_preserves_disjoint_through_bores_and_rejects_a_cut_into_their_wall() {
    use multicad_kernel::rust_kernel::Rational;

    let stock_id = EntityId::new();
    let stock = Solid::rust_box(
        stock_id.uuid_bits(),
        [12, 8, 3].map(|n| Rational::new(n, 1).unwrap()),
        PlaneFrame::default(),
        p(),
    )
    .unwrap();
    let round_id = EntityId::new();
    let entry = xy(3.);
    let through = stock.transfer_through_depth(entry, true, p()).unwrap();
    let bored = stock
        .rust_cut_transfer_profile(
            &circle(entry, [3., 4.], 1.),
            through,
            true,
            round_id,
            &[origin(round_id, "mounting-bore")],
            p(),
        )
        .unwrap();
    let before = 288. - std::f64::consts::PI * 3.;
    near(bored.volume_mm3().unwrap(), before);

    let slot_id = EntityId::new();
    let edges = names(4);
    let result = bored
        .rust_cut_transfer_profile(
            &rect(entry, [7., 3.], [9., 5.]),
            through,
            true,
            slot_id,
            &edges,
            p(),
        )
        .unwrap();
    near(result.volume_mm3().unwrap(), before - 12.);
    let key_origin = |solid: &Solid| {
        solid
            .topology_snapshot(stock_id, 1)
            .unwrap()
            .elements
            .into_iter()
            .filter(|element| element.key.kind == TopologyKind::Edge)
            .filter(|element| {
                element
                    .origins
                    .iter()
                    .any(|origin| origin.source == round_id)
            })
            .filter_map(|element| element.geometry)
            .filter(|geometry| matches!(geometry, AnalyticGeometry::CircularArc { .. }))
            .count()
    };
    assert_eq!(key_origin(&bored), 2);
    assert_eq!(key_origin(&result), 2);

    assert!(
        bored
            .rust_cut_transfer_profile(
                &rect(entry, [3., 3.], [5., 5.]),
                through,
                true,
                slot_id,
                &edges,
                p(),
            )
            .is_err()
    );
    near(bored.volume_mm3().unwrap(), before);
    near(stock.volume_mm3().unwrap(), 288.);
}

#[test]
fn face_extrusions_join_and_cut_rectilinear_stock_without_moving_an_existing_bore() {
    use multicad_kernel::rust_kernel::{Rational, polygon::PolygonPrism};

    let stock_id = EntityId::new();
    let exact = |n| Rational::new(n, 1).unwrap();
    let stock = Solid::rust_box(
        stock_id.uuid_bits(),
        [60, 40, 18].map(exact),
        PlaneFrame::default(),
        p(),
    )
    .unwrap();
    let prism = |frame, [x0, y0]: [i64; 2], [x1, y1]: [i64; 2], depth: i64| {
        let ring = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let geometry = PolygonPrism::new(
            vec![ring.map(|point| point.map(exact)).to_vec()],
            exact(depth.abs()),
        )
        .unwrap();
        Solid::from_polygon_prism_sweep(
            geometry,
            frame,
            depth < 0,
            EntityId::new(),
            &names(4),
            &[false; 4],
            p(),
        )
        .unwrap()
    };
    let entry = xy(18.);
    let pocket = prism(entry, [25, 20], [30, 30], -4);
    let stock = stock
        .rust_subtract_orthogonal_tools(&[pocket], p())
        .unwrap()
        .unwrap();
    let bore_id = EntityId::new();
    let bored = stock
        .rust_cut_transfer_profile(
            &circle(entry, [15., 14.], 3.),
            stock.transfer_through_depth(entry, true, p()).unwrap(),
            true,
            bore_id,
            &[origin(bore_id, "mounting-bore")],
            p(),
        )
        .unwrap();
    let area = |solid: &Solid| {
        solid
            .faces()
            .unwrap()
            .iter()
            .map(|face| face.area_mm2)
            .sum()
    };
    let rims = |solid: &Solid| {
        let mut rims: Vec<_> = solid
            .topology_snapshot(stock_id, 0)
            .unwrap()
            .elements
            .into_iter()
            .filter(|element| {
                element.key.kind == TopologyKind::Edge
                    && element
                        .origins
                        .iter()
                        .any(|origin| origin.source == bore_id)
            })
            .filter_map(|element| match element.geometry {
                Some(AnalyticGeometry::CircularArc {
                    frame, radius_mm, ..
                }) => Some((frame.origin_mm, radius_mm)),
                _ => None,
            })
            .collect();
        rims.sort_by(|(a, _), (b, _)| a[2].total_cmp(&b[2]));
        rims
    };
    let original_rims = rims(&bored);
    assert_eq!(
        original_rims,
        vec![([15., 14., 0.], 3.), ([15., 14., 18.], 3.)]
    );
    let volume = 60. * 40. * 18. - 5. * 10. * 4. - std::f64::consts::PI * 9. * 18.;
    near(bored.volume_mm3().unwrap(), volume);
    let side = PlaneFrame {
        origin: [60., 40., 0.],
        u: [-1., 0., 0.],
        v: [0., 0., 1.],
    };
    for (operation, depth) in [
        (BooleanOperation::Union, 10),
        (BooleanOperation::Subtract, -10),
    ] {
        let tool = prism(side, [8, 3], [18, 13], depth);
        let result = bored.boolean(&tool, operation, p()).unwrap().unwrap();
        assert!(result.uses_rust_geometry());
        assert_eq!(result.solid_count().unwrap(), 1);
        near(result.volume_mm3().unwrap(), volume + 100. * depth as f64);
        near(area(&result), area(&bored) + 400.);
        assert_eq!(rims(&result), original_rims);
        let mesh = result
            .manufacturing_mesh_with_receipt(Default::default())
            .unwrap();
        assert!(!mesh.mesh.indices.is_empty());
        let step = result.exact_text().unwrap();
        assert!(step.contains("CYLINDRICAL_SURFACE"));
        let reopened = Solid::import_rust_step(&step, stock_id, p()).unwrap();
        assert_eq!(reopened.solid_count().unwrap(), 1);
        near(reopened.volume_mm3().unwrap(), volume + 100. * depth as f64);
    }
}

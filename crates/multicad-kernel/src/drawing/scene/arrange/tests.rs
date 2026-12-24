use super::*;
use crate::drawing::scene::paths::{Lift, ProfilePath, Segment};
use multicad_rust_kernel::{normal_sweep, spur_gear::Edge};

fn strand(path: impl Path + 'static) -> Strand {
    let ts = path.flatten(0.05);
    let pts = ts.iter().map(|&t| path.point(t)).collect();
    Strand {
        member: 0,
        path: Arc::new(path),
        ts,
        pts,
        plane: None,
    }
}

fn arc([x, y]: P2, [major, minor]: P2, range: P2, vertical: bool) -> Strand {
    let (a, b) = if vertical {
        ([0., major, 0.], [-minor, 0., 0.])
    } else {
        ([major, 0., 0.], [0., minor, 0.])
    };
    strand(ProfilePath {
        edge: Edge::Planar(normal_sweep::Edge::Circle {
            center: [0.; 2],
            radius_mm: 1.,
            clockwise: false,
        }),
        range,
        lift: Lift {
            origin: [x, y, 0.],
            x: a,
            y: b,
        },
        straight: false,
    })
}

#[test]
fn twin_pairs_match_source_order_even_across_tolerance_and_trim_boundaries() {
    let eps = 0.125;
    let mut strands = Vec::new();
    for i in 0..10 {
        let x = f64::from((i * 3) % 10) * 10. - 50.;
        let first = [0., 0.25];
        let last = [0.5, 0.75];
        strands.extend([
            arc([x, 0.], [3., 1.], first, false),
            strand(Segment([x, 0., 0.], [x, 1., 0.])),
            arc([x, 0.], [3., 1.], last, false),
            arc([x, 0.], [3., 1.], last, true),
            arc([x + eps, 0.], [3. + eps, 1.], first, false),
            arc([x + eps, eps], [3., 1.], first, false),
            arc([x, 0.], [2., 2.], first, false),
            arc([x, 0.], [2., 2.], last, true),
            // same_conic tests the *first* ellipse for circularity.
            arc([x, 0.], [2. + eps, 2. - eps], first, true),
        ]);
    }
    let curves: Vec<_> = strands.iter().map(|s| s.path.paper([0., 1.])).collect();
    let mut expected = Vec::new();
    for (i, &a) in curves.iter().enumerate() {
        for (j, &b) in curves.iter().enumerate().skip(i + 1) {
            if let (Some(Curve::Ellipse(a)), Some(Curve::Ellipse(b))) = (a, b)
                && same_conic(a, b, eps)
            {
                expected.push([i, j]);
            }
        }
    }
    assert!(expected.contains(&[0, 2]));
    assert!(expected.contains(&[0, 4]));
    assert!(!expected.contains(&[0, 3]));
    assert!(!expected.contains(&[0, 5]));
    assert_eq!(twins(&strands, eps), expected);
}

#[test]
fn sparse_and_concentric_profiles_prune_far_boxes_at_assembly_scale() {
    let count = 1753;
    let mut strands = Vec::new();
    let mut boxes = Vec::new();
    for i in 0..count {
        let key = [0., 0., 4. + i as f64, 1.];
        boxes.push([key; 2]);
        // A short trim keeps the number of sampled points independent of radius.
        strands.push(arc([0., 0.], [key[2], 1.], [0., 0.001], false));
    }
    assert!(twins(&strands, 1e-6).is_empty());
    let index = Index::new(&boxes);
    let mut visits = 0;
    for (i, &[key, _]) in boxes.iter().enumerate() {
        let mut hits = Vec::new();
        index.visit(
            |[lo, hi]| {
                visits += 1;
                (0..4).all(|k| lo[k] <= key[k] && key[k] <= hi[k])
            },
            |j| hits.push(j),
        );
        assert_eq!(hits, [i]);
    }
    assert!(
        visits < count * 64,
        "{visits} box tests for {count} profiles"
    );
    let mut checked = 0;
    assert!(index.any(
        |_| true,
        |_| {
            checked += 1;
            true
        }
    ));
    assert_eq!(checked, 1);
}

#[test]
fn chord_crossings_are_sorted_but_junctions_retain_endpoint_order() {
    let eps = 0.125;
    let mut strands = Vec::new();
    // Disconnected groups of short segments and one long, remote diagonal.
    for i in 0..24 {
        let z = f64::from(i);
        let x = f64::from((i * 7) % 24) * 16.;
        strands.push(strand(Segment([x, 0., z], [x + 8., 0., z])));
        for shift in [6., 2., 5.] {
            // An endpoint right on the tolerance boundary must count.
            strands.push(strand(Segment([x + shift, eps, z], [x + shift, 2., z])));
        }
        strands.push(strand(Segment([x + 4., -2., z], [x + 4., 2., z])));
    }
    strands.push(strand(Segment([1000., 1000., 0.], [1e8, 1e8, 0.])));
    let splits = arrange(&strands, &twins(&strands, eps), eps);
    let extra = junctions(&strands, eps, eps);
    for base in (0..120).step_by(5) {
        let params = |i: usize| splits[i].iter().map(|(t, _)| *t).collect::<Vec<_>>();
        assert_eq!(params(base), [0., 0.25, 0.5, 0.625, 0.75, 1.]);
        assert_eq!(params(base + 4), [0., 0.5, 1.]);
        assert_eq!(extra[base], [0.75, 0.25, 0.625]);
    }
    assert_eq!(splits.last().unwrap().len(), 2);
}

#[test]
fn edge_on_arc_intersections_preserve_exact_depth_without_chord_seams() {
    let edge_on = |range| {
        strand(ProfilePath {
            edge: Edge::Planar(normal_sweep::Edge::Circle {
                center: [0.; 2],
                radius_mm: 100.,
                clockwise: false,
            }),
            range,
            lift: Lift {
                origin: [0.; 3],
                x: [1., 0., 0.],
                y: [0., 0., 1.],
            },
            straight: true,
        })
    };
    let mut strands = vec![
        edge_on([0., 0.5]),
        strand(Segment([-150., 0., -50.], [150., 0., -50.])),
        strand(Segment([50., -1., 0.], [50., 1., 0.])),
    ];
    let eps = 1e-7;
    let originals = paper_lines(&mut strands, eps);
    assert_eq!(originals.len(), 1);
    assert!(originals[0].1.pts.len() > 20);
    assert_eq!(strands[0].pts.len(), 2);
    let stops = arrange(&strands, &[], eps);
    assert_eq!(stops[0].len(), 3);
    assert_eq!(stops[1].len(), 5);
    let (_, [x, _, z]) = stops[0][1];
    assert!((x - 50.).abs() < eps && (z - 7500f64.sqrt()).abs() < eps);
    // A turn in paper space cannot be collapsed to its end points.
    assert!(paper_lines(&mut [edge_on([0., 0.75])], eps).is_empty());
}

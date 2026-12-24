use super::*;
use crate::drawing::scene::prism::{Band, Prism};

#[test]
fn sparse_visibility_prunes_by_depth_and_position_then_tests_exact_sight() {
    // Interleave the cylinders so spatial order differs from member order.
    let x = |i: usize| ((i * 389) % 1753) as f64;
    let members: Vec<_> = (0..1753)
        .map(|source| {
            let z = if x(source) == 0. {
                -5. // Behind the point.
            } else if x(source) == 1. {
                5. // Beyond the section plane.
            } else {
                1.
            };
            let cylinder = Prism::new(
                [x(source), 0., z],
                [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                vec![Band {
                    rings: vec![vec![spur_gear::Edge::Planar(normal_sweep::Edge::Circle {
                        center: [0.; 2],
                        radius_mm: 1.,
                        clockwise: false,
                    })]],
                    axis: [0., 1.],
                }],
                1e-7,
            )
            .unwrap();
            SceneMember {
                source,
                member: Box::new(cylinder),
                hatch: None,
            }
        })
        .collect();
    let bounds: Vec<_> = members.iter().map(|m| m.member.bounds()).collect();
    let scene = Scene {
        members: &members,
        index: arrange::Index::new(&bounds),
        depth: [-10., 4.],
        crop: None,
        eps: 1e-7,
        cover: 1e-5,
    };
    let mut candidates = Vec::new();
    let expected: Vec<_> = (0..members.len())
        .filter(|&i| (800.0..=801.0).contains(&x(i)))
        .collect();
    assert!(scene.hidden([800.2, 0.9, 0.], &mut candidates).unwrap());
    assert_eq!(candidates, expected);
    // Inside the same two boxes but outside both circles.
    assert!(!scene.hidden([800.5, 0.9, 0.], &mut candidates).unwrap());
    assert_eq!(candidates, expected);
    assert!(!scene.hidden([0.5, 0., 0.], &mut candidates).unwrap());
    assert!(candidates.is_empty());
}

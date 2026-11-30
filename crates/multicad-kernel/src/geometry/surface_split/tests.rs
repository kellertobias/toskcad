//! Surface cuts against closed forms, refusals and exact STEP read-back.
use super::*;
use crate::surface_fixtures::{cylinder_sheet_step, planar_sheet_step};
use crate::{CurvedEdge2d, CurvedProfile};

const SIZE: [f64; 3] = [40., 30., 20.];
const BOX: f64 = SIZE[0] * SIZE[1] * SIZE[2];

fn policy() -> GeometryPolicy {
    GeometryPolicy::default()
}

fn stock() -> Solid {
    Solid::box_solid(SIZE, policy()).unwrap()
}

fn surface(text: &str) -> Surface {
    let mut all = Surface::import_rust_step_surfaces(text, EntityId::new(), policy()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn plane(points: &[[f64; 3]]) -> Surface {
    surface(&planar_sheet_step(points).unwrap())
}

/// The square `[-10, 50] x [-10, 40]` at height `z`, normal +z.
fn level(z: f64) -> Surface {
    plane(&[
        [-10., -10., z],
        [50., -10., z],
        [50., 40., z],
        [-10., 40., z],
    ])
}

fn patch(center: [f64; 2], radius: f64, degrees: [f64; 2], heights: [f64; 2]) -> Surface {
    surface(
        &cylinder_sheet_step(
            [center[0], center[1], 0.],
            [0., 0., 1.],
            [1., 0., 0.],
            radius,
            Some(degrees.map(f64::to_radians)),
            heights,
            true,
        )
        .unwrap(),
    )
}

fn band(center: [f64; 2], radius: f64, heights: [f64; 2], outward: bool) -> Surface {
    surface(
        &cylinder_sheet_step(
            [center[0], center[1], 0.],
            [0., 0., 1.],
            [1., 0., 0.],
            radius,
            None,
            heights,
            outward,
        )
        .unwrap(),
    )
}

fn cut(target: &Solid, cutter: &Surface) -> Result<SurfaceSplit, SurfaceCutError> {
    target.split_by_surface(cutter, EntityId::new(), policy(), None)
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.),
        "{actual} != {expected}"
    );
}

/// Each piece writes STEP and reads back as one closed solid of the same
/// volume.
fn reads_back(piece: &Solid) {
    let text = step_model_text(&[piece], &[]).unwrap();
    let back = Solid::import_rust_step(&text, EntityId::new(), policy()).unwrap();
    assert_eq!(back.solid_count().unwrap(), 1);
    near(back.volume_mm3().unwrap(), piece.volume_mm3().unwrap());
}

fn conserved(split: &SurfaceSplit, total: f64) {
    let sum = split.front.volume_mm3().unwrap() + split.back.volume_mm3().unwrap();
    assert!(
        (sum - total).abs() <= SURFACE_CUT_VOLUME_RELATIVE * total,
        "{sum} != {total}"
    );
    reads_back(&split.front);
    reads_back(&split.back);
}

fn refused(result: Result<SurfaceSplit, SurfaceCutError>, problem: SurfaceCutProblem) -> String {
    match result {
        Ok(split) => panic!(
            "expected {problem:?}, cut into {} + {}",
            split.front.volume_mm3().unwrap(),
            split.back.volume_mm3().unwrap()
        ),
        Err(error) => {
            assert_eq!(error.problem, problem, "{error}");
            error.to_string()
        }
    }
}

#[test]
fn a_level_plane_cuts_the_box_into_front_and_back() {
    let split = cut(&stock(), &level(8.)).unwrap();
    assert_eq!(split.family, SurfaceCutFamily::Plane);
    near(split.front.volume_mm3().unwrap(), 40. * 30. * 12.);
    near(split.back.volume_mm3().unwrap(), 40. * 30. * 8.);
    conserved(&split, BOX);
    // The front lies on the side the face normal points to.
    assert!(split.front.bounds().unwrap().min[2] >= 8. - 1e-9);
    assert!(split.back.bounds().unwrap().max[2] <= 8. + 1e-9);
}

#[test]
fn reversing_the_surface_swaps_the_sides() {
    let reversed = plane(&[
        [-10., 40., 8.],
        [50., 40., 8.],
        [50., -10., 8.],
        [-10., -10., 8.],
    ]);
    let split = cut(&stock(), &reversed).unwrap();
    near(split.front.volume_mm3().unwrap(), 40. * 30. * 8.);
    near(split.back.volume_mm3().unwrap(), 40. * 30. * 12.);
}

#[test]
fn an_oblique_plane_halves_the_box() {
    // Through the centre, normal (1, 0, 1)/sqrt 2, wide enough to cover the
    // whole section.
    let c = [20., 15., 10.];
    let (u, v) = ([1., 0., -1.], [0., 1., 0.]);
    let at = |a: f64, b: f64| -> [f64; 3] { std::array::from_fn(|i| c[i] + a * u[i] + b * v[i]) };
    let cutter = plane(&[at(-40., -30.), at(40., -30.), at(40., 30.), at(-40., 30.)]);
    let split = cut(&stock(), &cutter).unwrap();
    near(split.front.volume_mm3().unwrap(), BOX / 2.);
    conserved(&split, BOX);
}

#[test]
fn a_cutter_exactly_as_large_as_the_section_spans_it() {
    let split = cut(
        &stock(),
        &plane(&[[0., 0., 5.], [40., 0., 5.], [40., 30., 5.], [0., 30., 5.]]),
    )
    .unwrap();
    near(split.back.volume_mm3().unwrap(), 40. * 30. * 5.);
}

#[test]
fn a_cylindrical_patch_cuts_along_its_curvature() {
    // Radius 25 about the z axis through the box corner: the quarter disc
    // inside the box is the back (inside) piece.
    let split = cut(&stock(), &patch([0., 0.], 25., [-10., 100.], [-5., 25.])).unwrap();
    assert_eq!(split.family, SurfaceCutFamily::Cylinder);
    let quarter = std::f64::consts::PI * 625. / 4. * SIZE[2];
    near(split.back.volume_mm3().unwrap(), quarter);
    near(split.front.volume_mm3().unwrap(), BOX - quarter);
    conserved(&split, BOX);
}

#[test]
fn a_whole_band_cuts_a_core_out_of_the_box() {
    let core = std::f64::consts::PI * 100. * SIZE[2];
    let split = cut(&stock(), &band([20., 15.], 10., [-5., 25.], true)).unwrap();
    near(split.back.volume_mm3().unwrap(), core);
    conserved(&split, BOX);
    // An inward normal makes the core the front.
    let inward = cut(&stock(), &band([20., 15.], 10., [-5., 25.], false)).unwrap();
    near(inward.front.volume_mm3().unwrap(), core);
}

#[test]
fn a_surface_too_small_for_the_section_is_not_extended() {
    let small = plane(&[[5., 5., 8.], [35., 5., 8.], [35., 25., 8.], [5., 25., 8.]]);
    let message = refused(cut(&stock(), &small), SurfaceCutProblem::NotSpanning);
    assert!(message.contains("5.000000 mm beyond"), "{message}");
    // A patch narrower than the box's quarter turn, or shorter than its
    // height, leaves cut edges outside it.
    refused(
        cut(&stock(), &patch([0., 0.], 25., [10., 80.], [-5., 25.])),
        SurfaceCutProblem::NotSpanning,
    );
    refused(
        cut(&stock(), &patch([0., 0.], 25., [-10., 100.], [2., 18.])),
        SurfaceCutProblem::NotSpanning,
    );
    refused(
        cut(&stock(), &band([20., 15.], 10., [5., 25.], true)),
        SurfaceCutProblem::NotSpanning,
    );
}

#[test]
fn a_surface_that_misses_or_touches_is_refused() {
    let message = refused(
        cut(&stock(), &level(30.)),
        SurfaceCutProblem::Nonintersecting,
    );
    assert!(message.contains("10.000000 mm"), "{message}");
    refused(
        cut(&stock(), &level(-3.)),
        SurfaceCutProblem::Nonintersecting,
    );
    refused(cut(&stock(), &level(20.)), SurfaceCutProblem::Tangent);
    refused(cut(&stock(), &level(0.)), SurfaceCutProblem::Tangent);
    refused(
        cut(&stock(), &band([20., 60.], 10., [-5., 25.], true)),
        SurfaceCutProblem::Nonintersecting,
    );
    refused(
        cut(&stock(), &band([20., 40.], 10., [-5., 25.], true)),
        SurfaceCutProblem::Tangent,
    );
    // The box wholly inside a large band.
    refused(
        cut(&stock(), &band([20., 15.], 100., [-5., 25.], true)),
        SurfaceCutProblem::Nonintersecting,
    );
}

#[test]
fn unsupported_cutters_say_why() {
    let concave = plane(&[
        [-10., -10., 8.],
        [50., -10., 8.],
        [50., 40., 8.],
        [20., 10., 8.],
        [-10., 40., 8.],
    ]);
    let message = refused(cut(&stock(), &concave), SurfaceCutProblem::Unsupported);
    assert!(message.contains("convex"), "{message}");
    assert_eq!(
        concave.cutter_family().unwrap_err().problem,
        SurfaceCutProblem::Unsupported
    );
    assert_eq!(level(1.).cutter_family().unwrap(), SurfaceCutFamily::Plane);
    assert_eq!(
        band([0., 0.], 1., [0., 1.], true).cutter_family().unwrap(),
        SurfaceCutFamily::Cylinder
    );
    let cone = surface(&cone_text());
    let message = refused(cut(&stock(), &cone), SurfaceCutProblem::Unsupported);
    assert!(message.contains("conical"), "{message}");
}

/// The open cone frustum wall of the exchange corpus, as a surface model.
fn cone_text() -> String {
    let frustum = include_str!(
        "../../../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step"
    );
    let solid = multicad_rust_kernel::step_read::brep::read_solids(frustum, 1e-7, None)
        .unwrap()
        .remove(0);
    let mut open = solid.boundary().clone();
    let walls: Vec<usize> = (0..open.faces.len())
        .filter(|&f| matches!(open.faces[f].surface, Support::Cone { .. }))
        .collect();
    let keep = walls[0];
    let face = open.faces[keep].clone();
    let used: std::collections::BTreeSet<usize> = face
        .loops
        .iter()
        .flat_map(|ring| ring.uses.iter().map(|&(e, _)| e))
        .collect();
    let edge_map: std::collections::BTreeMap<usize, usize> =
        used.iter().enumerate().map(|(i, &e)| (e, i)).collect();
    let vertex_ids: std::collections::BTreeSet<usize> =
        used.iter().flat_map(|&e| open.edges[e].vertices).collect();
    let vertex_map: std::collections::BTreeMap<usize, usize> = vertex_ids
        .iter()
        .enumerate()
        .map(|(i, &v)| (v, i))
        .collect();
    let mut face = face;
    for ring in &mut face.loops {
        for (e, _) in &mut ring.uses {
            *e = edge_map[e];
        }
    }
    let boundary = brep::Boundary {
        vertices: vertex_ids.iter().map(|&v| open.vertices[v]).collect(),
        edges: used
            .iter()
            .map(|&e| {
                let mut edge = open.edges[e].clone();
                edge.vertices = edge.vertices.map(|v| vertex_map[&v]);
                edge
            })
            .collect(),
        faces: vec![face],
        shells: vec![brep::Shell {
            faces: vec![0],
            reversed: false,
        }],
    };
    open = boundary;
    let sheet = brep::Sheet::new(open, 1e-7, None).unwrap();
    let mut writer = multicad_rust_kernel::step::Writer::new();
    writer.append_sheet(&sheet).unwrap();
    writer.finish().unwrap()
}

#[test]
fn a_side_in_several_pieces_is_refused() {
    // A U, open towards +y: a cut across both prongs leaves two prongs on
    // the front.
    let owner = EntityId::new();
    let points = [
        [0., 0.],
        [30., 0.],
        [30., 30.],
        [20., 30.],
        [20., 10.],
        [10., 10.],
        [10., 30.],
        [0., 30.],
    ];
    let outer: Vec<CurvedEdge2d> = (0..points.len())
        .map(|i| CurvedEdge2d::Line {
            a: points[i],
            b: points[(i + 1) % points.len()],
        })
        .collect();
    let origins: Vec<_> = (0..outer.len())
        .map(|i| multicad_core::references::Origin {
            source: owner,
            role: format!("u/{i}"),
        })
        .collect();
    let u = Solid::rust_extrude_normal_profile_named(
        &CurvedProfile {
            frame: PlaneFrame::default(),
            outer,
            holes: vec![],
        },
        10.,
        owner,
        &origins,
        policy(),
    )
    .unwrap();
    let across = plane(&[
        [-5., 20., -5.],
        [35., 20., -5.],
        [35., 20., 15.],
        [-5., 20., 15.],
    ]);
    refused(cut(&u, &across), SurfaceCutProblem::Disconnected);
}

#[test]
fn the_cut_needs_an_identity_and_stops_when_asked() {
    assert_eq!(
        stock()
            .split_by_surface(&level(8.), EntityId::nil(), policy(), None)
            .unwrap_err()
            .problem,
        SurfaceCutProblem::Invalid
    );
    let stop: &dyn Fn() -> bool = &|| true;
    assert_eq!(
        stock()
            .split_by_surface(&level(8.), EntityId::new(), policy(), Some(stop))
            .unwrap_err()
            .problem,
        SurfaceCutProblem::Cancelled
    );
}

#[test]
fn a_plane_along_a_cylinder_axis_cuts_a_round_target() {
    // A disc swept 20 along z, cut by the plane x = 3: the chord segment
    // beyond x = 3 is the front.
    let owner = EntityId::new();
    let rod = Solid::rust_extrude_normal_profile_named(
        &CurvedProfile {
            frame: PlaneFrame::default(),
            outer: vec![CurvedEdge2d::Circle {
                center: [0., 0.],
                radius_mm: 10.,
            }],
            holes: vec![],
        },
        20.,
        owner,
        &[multicad_core::references::Origin {
            source: owner,
            role: "rim".into(),
        }],
        policy(),
    )
    .unwrap();
    let wall = plane(&[
        [3., -15., -5.],
        [3., 15., -5.],
        [3., 15., 25.],
        [3., -15., 25.],
    ]);
    let split = cut(&rod, &wall).unwrap();
    let segment = 100. * (0.3f64).portable_acos() - 3. * (100. - 9.0f64).sqrt();
    near(split.front.volume_mm3().unwrap(), segment * 20.);
    conserved(&split, std::f64::consts::PI * 100. * 20.);
}

#[test]
fn an_imported_box_is_cut_by_a_cylinder_as_its_exact_extrusion() {
    use multicad_rust_kernel::{Rational, step::write_box};
    let text = write_box(
        [40, 30, 20].map(|d| Rational::new(d, 1).unwrap()),
        [0.; 3],
        [1., 0., 0.],
        [0., 1., 0.],
    )
    .unwrap();
    let block = Solid::import_rust_step(&text, EntityId::new(), policy()).unwrap();
    // Read beside a surface, as a mixed STEP import reads it: a retained
    // boundary that no cylinder provider takes as it is.
    let mixed = step_model_text(&[&block], &[&level(8.)]).unwrap();
    let imported = Solid::import_rust_step_model(&mixed, EntityId::new(), policy())
        .unwrap()
        .solid
        .unwrap();
    assert!(imported.imported_brep_body().is_some());
    let split = cut(&imported, &patch([0., 0.], 25., [-10., 100.], [-5., 25.])).unwrap();
    let quarter = std::f64::consts::PI * 625. / 4. * SIZE[2];
    near(split.back.volume_mm3().unwrap(), quarter);
    conserved(&split, BOX);
    refused(
        cut(&imported, &band([20., 40.], 10., [-5., 25.], true)),
        SurfaceCutProblem::Tangent,
    );
}

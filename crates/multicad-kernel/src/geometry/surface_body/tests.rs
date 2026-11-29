//! Surface bodies against closed forms, mixed import and STEP read-back.
use super::*;
use std::f64::consts::PI;

const FRUSTUM: &str =
    include_str!("../../../../multicad-app/tests/fixtures/exchange/corpus/occt-cone-frustum.step");

/// An open cylinder, radius 2 and 5 tall about z, as one surface model.
const TUBE: &str = "ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('tube','',(''),(''),'','','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(2.,0.,0.));
#2=CARTESIAN_POINT('',(2.,0.,5.));
#3=VERTEX_POINT('',#1);
#4=VERTEX_POINT('',#2);
#5=CARTESIAN_POINT('',(0.,0.,0.));
#6=CARTESIAN_POINT('',(0.,0.,5.));
#7=DIRECTION('',(0.,0.,1.));
#8=DIRECTION('',(1.,0.,0.));
#9=AXIS2_PLACEMENT_3D('',#5,#7,#8);
#10=AXIS2_PLACEMENT_3D('',#6,#7,#8);
#11=CIRCLE('',#9,2.);
#12=CIRCLE('',#10,2.);
#13=EDGE_CURVE('',#3,#3,#11,.T.);
#14=EDGE_CURVE('',#4,#4,#12,.T.);
#15=VECTOR('',#7,1.);
#16=LINE('',#1,#15);
#17=EDGE_CURVE('',#3,#4,#16,.T.);
#18=CYLINDRICAL_SURFACE('',#9,2.);
#20=ORIENTED_EDGE('',*,*,#13,.T.);
#21=ORIENTED_EDGE('',*,*,#17,.T.);
#22=ORIENTED_EDGE('',*,*,#14,.F.);
#23=ORIENTED_EDGE('',*,*,#17,.F.);
#24=EDGE_LOOP('',(#20,#21,#22,#23));
#25=FACE_BOUND('',#24,.T.);
#26=ADVANCED_FACE('',(#25),#18,.T.);
#27=OPEN_SHELL('',(#26));
#28=SHELL_BASED_SURFACE_MODEL('',(#27));
#29=SHAPE_REPRESENTATION('',(#28),#30);
#30=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#34))GLOBAL_UNIT_ASSIGNED_CONTEXT((#31,#32,#33))REPRESENTATION_CONTEXT('',''));
#31=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#32=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));
#33=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());
#34=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-07),#31,'','');
ENDSEC;
END-ISO-10303-21;
";

fn policy() -> GeometryPolicy {
    GeometryPolicy::default()
}

fn tube() -> Surface {
    let mut all = Surface::import_rust_step_surfaces(TUBE, EntityId::new(), policy()).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn mixed() -> String {
    let frustum = Solid::import_rust_step(FRUSTUM, EntityId::new(), policy()).unwrap();
    step_model_text(&[&frustum], &[&tube()]).unwrap()
}

#[test]
fn a_surface_reports_area_bounds_faces_mesh_and_border() {
    let surface = tube();
    let area = 2. * PI * 2. * 5.;
    assert!((surface.area_mm2() - area).abs() <= 1e-6 * area);
    assert!(surface.area_error_mm2() <= 1e-6);
    let bounds = surface.bounds();
    for (a, b) in bounds
        .min
        .into_iter()
        .chain(bounds.max)
        .zip([-2., -2., 0., 2., 2., 5.])
    {
        assert!((a - b).abs() <= 1e-6);
    }
    let faces = surface.faces();
    assert_eq!(faces.len(), 1);
    assert!(faces[0].plane.is_none());
    assert_eq!(surface.border_edges().len(), 2);
    let mesh = surface.display_mesh(MeshOptions::default()).unwrap();
    assert!(!mesh.indices.is_empty() && mesh.face_indices.iter().all(|&f| f == 0));
    assert_eq!(mesh.indices.len(), 3 * mesh.face_indices.len());
    let edges = surface.display_edges(0.01).unwrap();
    assert_eq!(edges.len(), 3);
    assert!(edges.iter().all(|edge| edge.points_mm.len() >= 2));
    assert!(surface.display_edges(0.).is_err());
    assert!(
        surface
            .display_mesh(MeshOptions {
                linear_deflection_mm: 0.,
                ..MeshOptions::default()
            })
            .is_err()
    );
}

#[test]
fn names_come_from_geometry_and_survive_reading_rewriting_and_placement() {
    let feature = EntityId::new();
    let first = &Surface::import_rust_step_surfaces(TUBE, feature, policy()).unwrap()[0];
    let topology = first.topology(feature, 1);
    let faces: Vec<_> = topology
        .elements
        .iter()
        .filter(|e| e.key.kind == TopologyKind::Face)
        .collect();
    assert_eq!(faces.len(), 1);
    assert_eq!(
        topology
            .elements
            .iter()
            .filter(|e| e.key.kind == TopologyKind::Edge)
            .count(),
        3
    );
    // A rewritten file has other record numbers and order: same names.
    let rewritten = step_model_text(&[], &[first]).unwrap();
    assert_ne!(rewritten, TUBE);
    let again = &Surface::import_rust_step_surfaces(&rewritten, feature, policy()).unwrap()[0];
    let names = |s: &Surface| -> Vec<_> {
        s.topology(feature, 1)
            .elements
            .iter()
            .flat_map(|e| e.origins.iter().cloned())
            .collect()
    };
    assert_eq!(names(first), names(again));
    // A placed surface keeps its names and moves its bounds.
    let placed = first
        .transformed(RigidTransform {
            rotation: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
            translation_mm: [10., 0., 0.],
        })
        .unwrap();
    assert_eq!(names(&placed), names(first));
    assert!((placed.bounds().min[0] - 8.).abs() <= 1e-6);
    assert_eq!(placed.area_mm2(), first.area_mm2());
    assert!(!placed.same_geometry(first) && first.same_geometry(&first.clone()));
    assert!(
        first
            .transformed(RigidTransform {
                rotation: [[2., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
                translation_mm: [0.; 3],
            })
            .is_err()
    );
}

#[test]
fn mixed_files_import_solids_and_surfaces_apart() {
    let text = mixed();
    // The solid importer alone still refuses a file it would cut short.
    assert!(Solid::import_rust_step(&text, EntityId::new(), policy()).is_err());
    let model = Solid::import_rust_step_model(&text, EntityId::new(), policy()).unwrap();
    let solid = model.solid.expect("the frustum");
    let frustum = Solid::import_rust_step(FRUSTUM, EntityId::new(), policy()).unwrap();
    let volume = frustum.volume_mm3().unwrap();
    assert!((solid.volume_mm3().unwrap() - volume).abs() <= 1e-9 * volume);
    assert_eq!(model.surfaces.len(), 1);
    assert!((model.surfaces[0].area_mm2() - 20. * PI).abs() <= 1e-6 * 20. * PI);
    // Surface-only and solid-only files.
    let only = Solid::import_rust_step_model(TUBE, EntityId::new(), policy()).unwrap();
    assert!(only.solid.is_none() && only.surfaces.len() == 1);
    let solid_only = Solid::import_rust_step_model(FRUSTUM, EntityId::new(), policy()).unwrap();
    assert!(solid_only.solid.is_some() && solid_only.surfaces.is_empty());
    assert!(
        Surface::import_rust_step_surfaces(FRUSTUM, EntityId::new(), policy())
            .unwrap()
            .is_empty()
    );
    // A broken sheet refuses the whole file rather than dropping it.
    let broken = text.replacen("OPEN_SHELL", "ORIENTED_OPEN_SHELL", 1);
    assert!(Solid::import_rust_step_model(&broken, EntityId::new(), policy()).is_err());
    assert!(Surface::import_rust_step_surfaces(TUBE, EntityId::nil(), policy()).is_err());
}

#[test]
fn written_models_read_back_and_refuse_empty_input() {
    let text = mixed();
    let model = Solid::import_rust_step_model(&text, EntityId::new(), policy()).unwrap();
    let solid = model.solid.unwrap();
    let surfaces: Vec<&Surface> = model.surfaces.iter().collect();
    let again = step_model_text(&[&solid], &surfaces).unwrap();
    let read = Solid::import_rust_step_model(&again, EntityId::new(), policy()).unwrap();
    assert_eq!(read.surfaces.len(), 1);
    assert!(
        (read.solid.unwrap().volume_mm3().unwrap() - solid.volume_mm3().unwrap()).abs() <= 1e-9
    );
    assert!(step_model_text(&[], &[]).is_err());
}

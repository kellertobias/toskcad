//! Replay saved studies against the actual placement graph, including the pins.
use multicad_core::{
    assembly_inspection::read_saved_motion_study, commands::Session, model::RigidPose, project_file,
};
use multicad_model::Compiler;
use multicad_precision::PortableMath as _;
use std::{
    collections::BTreeMap,
    f64::consts::{FRAC_PI_2, PI},
    fs::File,
    path::Path,
};

fn open(name: &str) -> Session {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(name);
    let doc = project_file::read(
        &mut File::open(path).unwrap(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    Session::new(doc).unwrap()
}

fn poses(s: &Session, study: &str, travel: f64) -> BTreeMap<String, RigidPose> {
    let doc = s.document();
    let saved = doc
        .entities()
        .filter(|e| e.name == study)
        .find_map(|e| read_saved_motion_study(doc, e.id).ok())
        .unwrap();
    let query = saved.query(s).unwrap();
    query.validate_motion(doc).unwrap();
    let edit = query.prepare_position(doc, travel).unwrap();
    let preview = edit.prepared.document();
    let model = Compiler {
        omit_display: true,
        ..Default::default()
    }
    .compile(preview, s.revision())
    .unwrap();
    model
        .assembly_evaluation()
        .leaves
        .into_iter()
        .map(|leaf| (doc.get(leaf.component).unwrap().name.clone(), leaf.pose))
        .collect()
}

fn near(a: [f64; 3], b: [f64; 3]) {
    assert!(
        a.into_iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-7),
        "{a:?} vs {b:?}"
    );
}

#[test]
fn three_stage_rail_moves_at_half_travel() {
    let s = open("linked-motion.tcd");
    for travel in [0., 73., 240.] {
        let p = poses(&s, "Telescopic rail", travel);
        for (part, ratio) in [
            ("Stationary rail", 0.),
            ("Middle rail", 0.5),
            ("Inner rail", 1.),
        ] {
            near(p[part].point([0.; 3]), [travel * ratio, 0., 0.]);
        }
    }
}

#[test]
fn crank_rod_and_piston_share_both_pin_centers_between_samples() {
    let s = open("linked-motion.tcd");
    for angle in [0., 0.37, FRAC_PI_2, 2.7, PI] {
        let p = poses(&s, "Crank and slider", angle);
        let rise = 50. * angle.portable_sin();
        let x = 50. * angle.portable_cos();
        let a = [x, 0., 95. + rise];
        let b = [x + (150_f64.powi(2) - rise * rise).sqrt(), 0., 95.];
        for part in ["Crank arm", "Crank pin", "Connecting rod"] {
            near(p[part].point([50., 0., 95.]), a);
        }
        for part in ["Connecting rod", "Piston pin", "Piston"] {
            near(p[part].point([200., 0., 95.]), b);
        }
    }
}

#[test]
fn cabinet_paired_hinges_swing_in_opposite_directions() {
    let p = poses(&open("cabinet.tcd"), "Both doors", FRAC_PI_2);
    let [a, b] = ["Left door", "Right door"].map(|door| p[door].vector([1., 0., 0.]));
    assert!((a[1].abs() - 1.).abs() < 1e-7);
    near(a, b.map(|n| -n));
}

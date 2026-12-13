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

#[test]
fn saved_screw_and_weld_studies_react_to_an_adjusted_payload() {
    use multicad_core::simulation::{ForceStudy, force_study};

    for (file, title, shear, moment) in [
        ("screw-shear.tcd", "Two screws", 1200., 48.),
        ("weld-load.tcd", "Fillet weld", 4800., 480.),
    ] {
        let session = open(file);
        let doc = session.document();
        let mut study = doc
            .entities()
            .filter(|e| e.name == title)
            .find_map(force_study)
            .unwrap();
        assert_eq!(study.connections.len(), 1);
        assert_eq!(study.fixed.len(), 1);
        let model = Compiler::default()
            .compile(doc, session.revision())
            .unwrap();
        let info = model.assembly_evaluation();
        let mut targets = study.connections[0]
            .markers
            .iter()
            .map(|path| {
                let leaf = model.leaf_snapshot(path).unwrap();
                doc.get(leaf.component).unwrap().name.as_str()
            })
            .collect::<Vec<_>>();
        targets.sort_unstable();
        if file == "screw-shear.tcd" {
            assert_eq!(targets, ["Left screw head", "Right screw head"]);
            for marker in &study.connections[0].markers {
                let b = &model.leaf_snapshot(marker).unwrap().bounds;
                assert!((b.min[2].midpoint(b.max[2]) - 90.).abs() < 1e-7);
            }
        } else {
            assert_eq!(targets, ["Weld seam"]);
        }
        let calculate = |study: &ForceStudy| {
            let result = study
                .solve(doc, &info, |id| model.solid(id)?.volume_mm3().ok())
                .unwrap();
            assert!(result.unsupported.is_empty());
            result
                .connection_demand(study, &study.connections[0], |path| {
                    let b = &model.leaf_snapshot(path)?.bounds;
                    Some([b.min, b.max])
                })
                .unwrap()
        };
        let demand = calculate(&study);
        near(
            [demand.shear_n, demand.normal_n, demand.moment_nm],
            [shear, 0., moment],
        );
        assert_eq!(
            demand.per_screw_n,
            (file == "screw-shear.tcd").then_some(600.)
        );
        assert_eq!(demand.line_n_mm, (file == "weld-load.tcd").then_some(48.));
        assert_eq!(demand.stress_mpa, (file == "weld-load.tcd").then_some(16.));
        assert!((demand.utilization.unwrap() - 0.8).abs() < 1e-8);
        let (path, load) = study.inputs.iter_mut().next().unwrap();
        assert_eq!(doc.get(path.root).unwrap().name, "Payload");
        load.force_n[2] *= 2.;
        let doubled = calculate(&study);
        assert!((doubled.utilization.unwrap() - 1.6).abs() < 1e-8);
        if file == "screw-shear.tcd" {
            let screw = demand.screw.unwrap();
            near(
                [screw.tension_n, screw.bending_nm, screw.combined],
                [400., 1.2, 1.4],
            );
            study.inputs.values_mut().next().unwrap().force_n[2] = -600.;
            let half = calculate(&study);
            assert!((half.utilization.unwrap() - 0.4).abs() < 1e-8);
            let screw = half.screw.unwrap();
            near(
                [screw.tension_n, screw.bending_nm, screw.combined],
                [200., 0.6, 0.7],
            );
        }
    }
}

#[test]
fn wall_plug_reopens_with_placed_library_screw_and_rejects_stale_substrate() {
    use multicad_core::{
        commands::{Actor, Channel, Request},
        document::Mutation,
        simulation::{
            self, ConnectionKind,
            catalog::{self, Rating},
        },
    };
    let mut session = open("wall-plug.tcd");
    let doc = session.document();
    let mut study = doc.entities().find_map(simulation::force_study).unwrap();
    let check = study.connections[0].clone();
    let ConnectionKind::Library { install } = check.kind else {
        panic!("library")
    };
    let model = Compiler::default()
        .compile(doc, session.revision())
        .unwrap();
    let info = model.assembly_evaluation();
    let receiver = info
        .leaves
        .iter()
        .find(|l| l.path == check.link[install.receiver])
        .unwrap();
    let mut material = doc
        .get(catalog::receiver_material(doc, receiver).unwrap())
        .unwrap()
        .clone();
    let marker = check.markers.first().unwrap();
    let leaf = info.leaves.iter().find(|l| &l.path == marker).unwrap();
    let placed = catalog::placed_screw(doc, session.parameters(), leaf).unwrap();
    assert_eq!(
        (placed.diameter_mm, placed.length_mm, placed.axis),
        (6, 60, 1)
    );
    for (force, expected) in [(400., 0.51425947722658), (800., 1.02851895445316)] {
        study.inputs.values_mut().next().unwrap().force_n[2] = -force;
        let result = study
            .solve(doc, &info, |id| model.solid(id)?.volume_mm3().ok())
            .unwrap();
        let mass = result
            .body
            .loads
            .iter()
            .find(|r| &r.path == marker)
            .unwrap()
            .load
            .as_ref()
            .unwrap()
            .mass_kg;
        assert!((mass - 0.0112).abs() < 1e-10);
        let d = result
            .connection_demand(&study, &check, |p| {
                let b = &model.leaf_snapshot(p)?.bounds;
                Some([b.min, b.max])
            })
            .unwrap();
        let rated = d.catalog.unwrap();
        assert!(matches!(
            rated.rating,
            Rating::Wall {
                recommended_n: 1100.,
                ..
            }
        ));
        assert!((rated.ratio.unwrap() - expected).abs() < 1e-7);
        assert!((rated.tension_n - force).abs() < 1e-7);
    }
    material.name = "Different substrate".into();
    session
        .apply(Request {
            expected_revision: session.revision(),
            actor: Actor::local(Channel::Ui),
            label: "Change material".into(),
            edits: vec![Mutation::Replace(material)],
        })
        .unwrap();
    let fresh = Compiler::default()
        .compile(session.document(), session.revision())
        .unwrap()
        .assembly_evaluation();
    assert!(
        study
            .solve(session.document(), &fresh, |_| Some(1.))
            .unwrap_err()
            .contains("changed")
    );
}

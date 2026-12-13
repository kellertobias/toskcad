use super::*;
use crate::simulation::{ConnectionKind, ScrewRow};
use crate::{
    model::AssemblyLeafReceipt,
    project_file::{self, ContentHash, ProjectFile},
};

// Two separate placements of the same two-member assembly. Only the first
// placement is in the group. Both use the same underlying material and Part.
fn pair() -> (Document, AssemblyEvaluationInfo, EntityId, EntityId) {
    let mut doc = Document::new("Repeated assembly").unwrap();
    let mut add = |name, data| {
        let entity = Entity::new(name, data);
        let id = entity.id;
        doc.insert(entity).unwrap();
        id
    };
    let material = add(
        "Wood",
        EntityData::Material {
            density_kg_m3: Some(500.),
            color_rgba: [160, 130, 120, 255],
            section_hatch: None,
        },
    );
    let component = add(
        "Leg",
        EntityData::Part {
            features: vec![],
            tags: Default::default(),
            material: Some(material),
        },
    );
    let placed = |component| EntityData::Instance {
        component,
        placement: Default::default(),
        placement_source: None,
    };
    let left = add("Left", placed(component));
    let right = add("Right", placed(component));
    let assembly = add(
        "Pair",
        EntityData::Assembly {
            instances: vec![left, right],
        },
    );
    let front = add("Pair", placed(assembly));
    let rear = add("Rear", placed(assembly));
    let group = add("Front supports", EntityData::Group {});
    let mut tree = doc.hierarchy().clone();
    tree.members.insert(group, vec![front]);
    tree.hidden.insert(front);
    let doc = doc.edited(&[Mutation::SetHierarchy(tree)]).unwrap();
    let mut leaves = vec![];
    let producer = EntityId::new();
    for root in [front, rear] {
        for member in [left, right] {
            leaves.push(AssemblyLeafReceipt {
                path: OccurrencePath {
                    root,
                    members: vec![member],
                },
                component,
                producer,
                pose: Default::default(),
            });
        }
    }
    let source_hash = ContentHash::document(&doc).unwrap();
    (
        doc,
        AssemblyEvaluationInfo {
            source_hash,
            leaves,
        },
        assembly,
        group,
    )
}

#[test]
fn repeated_assemblies_keep_separate_support_paths_and_group_scope() {
    let (doc, receipt, assembly, group) = pair();
    let path = |i: usize| receipt.leaves[i].path.clone();
    let scopes = force_scopes(&doc, &receipt).unwrap();
    assert_eq!(scopes[0].id, None);
    assert_eq!(scopes[0].paths.len(), 4);
    assert!(
        scopes
            .iter()
            .any(|s| s.id == Some(assembly) && s.name == "Pair (definition)")
    );
    assert!(
        scopes
            .iter()
            .any(|s| s.id == Some(path(0).root) && s.name == "Pair (placement)")
    );
    for id in [group, path(0).root] {
        let selected = scopes.iter().find(|s| s.id == Some(id)).unwrap();
        assert_eq!(selected.paths, [path(0), path(1)]);
    }
    let mut study = ForceStudy {
        acceleration_m_s2: [0., 0., -10.],
        fixed: [path(0)].into(),
        one_part: [assembly].into(),
        ..Default::default()
    };
    let run = |s: &ForceStudy| s.solve(&doc, &receipt, |_| Some(2_000_000.)).unwrap();
    let result = run(&study);
    assert_eq!(
        result.groups,
        [vec![path(0), path(1)], vec![path(2), path(3)]]
    );
    assert_eq!(result.fixed, [path(0), path(1)].into());
    assert_eq!(result.unsupported, [path(2), path(3)].into());
    assert_eq!(result.body.support_force_n, Some([0.; 3]));
    study.rigid_links.push([path(1), path(2)]);
    let joined = run(&study);
    assert!(joined.unsupported.is_empty());
    assert_eq!(joined.fixed, result.fixed);
    assert_eq!(joined.groups, result.groups);
    assert_eq!(joined.body.support_force_n, Some([0., 0., 20.]));
    study.scope = Some(group);
    assert!(study.solve(&doc, &receipt, |_| Some(1.)).is_err());
    study.one_part.clear();
    study.rigid_links = vec![[path(0), path(1)]];
    let front = run(&study);
    assert_eq!(front.body.loads.len(), 2);
    assert_eq!(front.body.total_mass_kg, Some(2.));
}

#[test]
fn signed_loads_and_independent_overrides_use_only_supported_free_parts() {
    let (doc, receipt, _, _) = pair();
    let path = |i: usize| receipt.leaves[i].path.clone();
    let mut study = ForceStudy {
        acceleration_m_s2: [1., 0., -10.],
        fixed: [path(0)].into(),
        rigid_links: vec![[path(0), path(1)], [path(1), path(2)]],
        inputs: [
            (
                path(1),
                ForceInput {
                    mass_kg: Some(3.),
                    force_n: [-12., 4., 5.],
                    ..Default::default()
                },
            ),
            (
                path(2),
                ForceInput {
                    density_kg_m3: Some(1000.),
                    ..Default::default()
                },
            ),
        ]
        .into(),
        ..Default::default()
    };
    let run = |s: &ForceStudy| s.solve(&doc, &receipt, |_| Some(2_000_000.));
    let result = run(&study).unwrap();
    assert_eq!(result.body.total_mass_kg, Some(7.));
    assert_eq!(result.body.total_force_n, Some([-5., 4., -65.]));
    assert_eq!(result.body.support_force_n, Some([7., -4., 45.]));
    assert_eq!(result.unsupported, [path(3)].into());
    study.rigid_links.push([path(1), path(0)]);
    assert!(run(&study).is_err());
    study.rigid_links.pop();
    study.inputs.get_mut(&path(1)).unwrap().density_kg_m3 = Some(2.);
    assert!(run(&study).is_err());
    study.inputs.clear();
    study.fallback_modulus_mpa = 0.;
    assert!(run(&study).is_err());
}

#[test]
fn saved_study_tracks_links_rejects_stale_geometry_and_round_trips() {
    let (doc, mut info, _, group) = pair();
    let a = info.leaves[0].path.clone();
    let b = info.leaves[1].path.clone();
    let study = ForceStudy {
        scope: Some(group),
        fixed: [a.clone()].into(),
        rigid_links: vec![[a, b.clone()]],
        inputs: [(
            b,
            ForceInput {
                force_n: [4., 0., 0.],
                ..Default::default()
            },
        )]
        .into(),
        fallback_modulus_mpa: 2500.,
        support_edge: Some(crate::simulation::SupportEdge::MinY),
        ..Default::default()
    };
    let mut session = Session::new(doc).unwrap();
    let id = save_force_study(&mut session, &info, &study, "First", None).unwrap();
    assert_eq!(session.revision(), 1);
    let mut changed = study.clone();
    changed.one_part.insert(group);
    assert!(
        serde_json::to_value(&study)
            .unwrap()
            .get("connections")
            .is_none()
    );
    changed.connections.push(ConnectionCheck {
        markers: [changed.rigid_links[0][1].clone()].into(),
        link: changed.rigid_links[0].clone(),
        axis: 2,
        kind: ConnectionKind::Screws {
            row: Some(rated_row()),
            count: 4,
            shear_each_n: Some(200.),
        },
    });
    changed.displacement_scale = DisplacementScale {
        palette: DisplacementPalette::Viridis,
        range_mm: Some([0.2, 0.7]),
    };
    assert!(
        serde_json::to_value(&study)
            .unwrap()
            .get("displacement_scale")
            .is_none()
    );
    for range in [[1., 1.], [-1., 1.], [1., 0.], [0., f64::INFINITY]] {
        let mut invalid = changed.clone();
        invalid.displacement_scale.range_mm = Some(range);
        assert!(invalid.validate().is_err());
    }
    assert!(save_force_study(&mut session, &info, &changed, "Updated", Some(id)).is_err());
    info.source_hash = ContentHash::document(session.document()).unwrap();
    assert!(save_force_study(&mut session, &info, &changed, "Wrong", Some(group)).is_err());
    assert_eq!(
        save_force_study(&mut session, &info, &changed, "Updated", Some(id)).unwrap(),
        id
    );
    assert_eq!(session.revision(), 2);
    session.undo(2, Actor::local(Channel::Ui)).unwrap();
    assert_eq!(
        session.document().get(id).and_then(force_study),
        Some(study)
    );
    session.redo(3, Actor::local(Channel::Ui)).unwrap();
    let project = ProjectFile::new(session.document().clone()).unwrap();
    let mut bytes = vec![];
    project_file::write(&project, &mut bytes, Default::default()).unwrap();
    let reopened = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    let mut saved = reopened.get(id).unwrap().clone();
    assert_eq!(saved.name, "Updated");
    assert_eq!(force_study(&saved), Some(changed));
    if let EntityData::Extension { inputs, .. } = &mut saved.data {
        inputs.pop();
    }
    assert!(force_study(&saved).is_none());
}

#[test]
fn explicit_mass_on_a_loose_part_survives_saving_without_a_material() {
    let mut doc = Document::new("Loose part").unwrap();
    let part = Entity::new(
        "Bare part",
        EntityData::Part {
            features: vec![],
            tags: Default::default(),
            material: None,
        },
    );
    let path = OccurrencePath {
        root: part.id,
        members: vec![],
    };
    doc.insert(part).unwrap();
    let info = AssemblyEvaluationInfo {
        source_hash: ContentHash::document(&doc).unwrap(),
        leaves: vec![AssemblyLeafReceipt {
            component: path.root,
            producer: EntityId::new(),
            path: path.clone(),
            pose: Default::default(),
        }],
    };
    let mut study = ForceStudy::default();
    let volume = |_| Some(1_000_000.);
    let initial = study.solve(&doc, &info, volume).unwrap();
    assert!(initial.body.total_mass_kg.is_none());
    study.one_part.insert(doc.id());
    study.inputs.insert(
        path,
        ForceInput {
            mass_kg: Some(0.75),
            ..Default::default()
        },
    );
    let result = study.solve(&doc, &info, volume).unwrap();
    assert_eq!(result.body.total_mass_kg, Some(0.75));
    assert_eq!(result.body.loads[0].material, None);
    let mut session = Session::new(doc).unwrap();
    let saved = save_force_study(&mut session, &info, &study, "Loose part", None).unwrap();
    let entity = session.document().get(saved).unwrap();
    assert_eq!(force_study(entity), Some(study));
    assert!(session.document().reference_diagnostics().is_empty());
}

#[test]
fn loaded_balance_uses_effective_mass_and_all_forces_about_ground_edges() {
    use crate::simulation::SupportEdge::*;
    let (doc, receipt, _, group) = pair();
    let base = receipt.leaves[0].path.clone();
    let drawer = receipt.leaves[1].path.clone();
    let mut study = ForceStudy {
        scope: Some(group),
        acceleration_m_s2: [2., -1., -10.],
        fixed: [base.clone()].into(),
        one_part: [group].into(),
        inputs: [(
            drawer.clone(),
            ForceInput {
                mass_kg: Some(3.),
                force_n: [4., -2., -10.],
                ..Default::default()
            },
        )]
        .into(),
        ..Default::default()
    };
    let run = |s: &ForceStudy| s.solve(&doc, &receipt, |_| Some(2_000_000.)).unwrap();
    // Offset from the world origin. Base 1 kg, projecting drawer 3 kg.
    let bounds = |path: &OccurrencePath| {
        Some(if *path == base {
            [[500., -250., 200.], [1500., 250., 300.]]
        } else {
            assert_eq!(*path, drawer);
            [[1500., -100., 500.], [2000., 100., 600.]]
        })
    };
    let balance = run(&study).balance(bounds).unwrap();
    assert_eq!(balance.center_mm, [1562.5, 0., 475.]);
    assert_eq!(balance.floor_z_mm, 200.);
    let footprint = balance.footprint.unwrap();
    assert!(footprint.downward);
    assert_eq!(
        footprint.segment_mm(MaxX),
        [[1500., -250., 200.], [1500., 250., 200.]]
    );
    assert_eq!(footprint.critical_edge(), MaxX);
    // F_base = (2,-1,-10) N and F_drawer = (10,-5,-40) N.
    // +X moment = -0.5*10 + 0.05*2 + 0.25*40 + 0.35*10 N m.
    for (edge, expected) in [(MaxX, 8.6), (MinX, -58.6), (MaxY, -14.3), (MinY, -10.7)] {
        assert!((footprint.moment_nm(edge) - expected).abs() < 1e-10);
    }

    study.acceleration_m_s2 = [0.; 3];
    study.inputs.get_mut(&drawer).unwrap().force_n = [0., 10., 0.];
    let lateral = run(&study).balance(bounds).unwrap();
    assert_eq!(lateral.center_mm, balance.center_mm);
    let lateral = lateral.footprint.unwrap();
    assert!(!lateral.downward);
    assert_eq!(lateral.critical_edge(), MaxY);
    assert_eq!(lateral.moment_nm(MaxY), 3.5);
    study.fixed.clear();
    let free = run(&study).balance(bounds).unwrap();
    assert_eq!(free.center_mm, balance.center_mm);
    assert!(free.footprint.is_none());
}

#[test]
fn balance_never_reports_partial_or_degenerate_inputs() {
    let (doc, receipt, _, _) = pair();
    let study = ForceStudy::default();
    let incomplete = study.solve(&doc, &receipt, |_| None).unwrap();
    assert!(incomplete.balance(|_| Some([[0.; 3], [1.; 3]])).is_err());
    let complete = study.solve(&doc, &receipt, |_| Some(1_000_000.)).unwrap();
    for invalid in [None, Some([[0.; 3]; 2]), Some([[0.; 3], [f64::NAN; 3]])] {
        assert!(
            complete
                .balance(|path| if path == &receipt.leaves[0].path {
                    invalid
                } else {
                    Some([[0.; 3], [1.; 3]])
                })
                .is_err()
        );
    }
}

#[test]
fn connection_cut_sums_grouped_loads_and_reports_only_direct_shear_ratios() {
    let (doc, receipt, assembly, _) = pair();
    let path = |i: usize| receipt.leaves[i].path.clone();
    let mut check = ConnectionCheck {
        markers: BTreeSet::new(),
        link: [path(2), path(1)], // Reversed from the stored rigid link.
        axis: 0,
        kind: ConnectionKind::Screws {
            row: None,
            count: 5,
            shear_each_n: Some(4.),
        },
    };
    let mut study = ForceStudy {
        acceleration_m_s2: [0., 0., -10.],
        fixed: [path(0)].into(),
        one_part: [assembly].into(),
        rigid_links: vec![[path(1), path(2)]],
        connections: vec![check.clone()],
        inputs: [
            (
                path(2),
                ForceInput {
                    force_n: [-12., 15., 0.],
                    ..Default::default()
                },
            ),
            (
                path(3),
                ForceInput {
                    mass_kg: Some(2.),
                    force_n: [0., 0., 10.],
                    ..Default::default()
                },
            ),
        ]
        .into(),
        ..Default::default()
    };
    let result = study.solve(&doc, &receipt, |_| Some(2_000_000.)).unwrap();
    // Offset so an origin-based or support-center-based calculation fails.
    let bounds = |p: &OccurrencePath| {
        let (lo, hi) = if *p == path(1) {
            (980., 1000.)
        } else if *p == path(2) {
            (1000., 1200.)
        } else if *p == path(3) {
            (1200., 1400.)
        } else {
            return None;
        };
        Some([[lo, -10., 190.], [hi, 10., 210.]])
    };
    let screws = result.connection_demand(&study, &check, bounds).unwrap();
    // Forces (-12,15,-10) and (0,0,-10) N act at +0.1 and +0.3 m.
    assert!(screws.screw.is_none());
    assert_eq!(screws.shear_n, 25.);
    assert_eq!(screws.normal_n, 12.);
    assert!((screws.moment_nm - 18.25_f64.sqrt()).abs() < 1e-10);
    assert_eq!(screws.per_screw_n, Some(5.));
    assert_eq!(screws.utilization, Some(1.25));
    assert_eq!((screws.line_n_mm, screws.stress_mpa), (None, None));

    check.link.reverse();
    check.kind = ConnectionKind::Weld {
        length_mm: 50.,
        throat_mm: 2.,
        shear_mpa: Some(2.),
    };
    study.connections = vec![check.clone()];
    let weld = result.connection_demand(&study, &check, bounds).unwrap();
    assert_eq!(weld.shear_n, screws.shear_n);
    assert_eq!(weld.moment_nm, screws.moment_nm);
    assert_eq!(weld.per_screw_n, None);
    assert_eq!(weld.line_n_mm, Some(0.5));
    assert_eq!(weld.stress_mpa, Some(0.25));
    assert_eq!(weld.utilization, Some(0.125));
    let bytes = serde_json::to_vec(&study).unwrap();
    assert_eq!(serde_json::from_slice::<ForceStudy>(&bytes).unwrap(), study);

    check.axis = 2;
    check.kind = ConnectionKind::Screws {
        row: None,
        count: 2,
        shear_each_n: None,
    };
    let rerouted = result.connection_demand(&study, &check, bounds).unwrap();
    assert_eq!(rerouted.normal_n, 20.);
    assert_eq!(rerouted.utilization, None);
    assert!((rerouted.shear_n - 369_f64.sqrt()).abs() < 1e-10);
    assert!(result.connection_demand(&study, &check, |_| None).is_err());
    study.acceleration_m_s2[2] = 0.;
    assert!(
        result
            .connection_demand(&study, &check, bounds)
            .unwrap_err()
            .contains("Recalculate")
    );
}

#[test]
fn connection_cut_rejects_cycles_second_supports_missing_mass_and_floating_loads() {
    let (doc, receipt, assembly, _) = pair();
    let path = |i: usize| receipt.leaves[i].path.clone();
    let check = ConnectionCheck {
        markers: BTreeSet::new(),
        link: [path(0), path(1)],
        axis: 1,
        kind: ConnectionKind::Weld {
            length_mm: 10.,
            throat_mm: 3.,
            shear_mpa: None,
        },
    };
    let mut study = ForceStudy {
        fixed: [path(0)].into(),
        rigid_links: vec![check.link.clone(), [path(1), path(2)]],
        ..Default::default()
    };
    let demand = |s: &ForceStudy, volume| {
        s.solve(&doc, &receipt, |_| volume)
            .unwrap()
            .connection_demand(s, &check, |_| Some([[0.; 3], [1.; 3]]))
    };
    let volume = Some(2_000_000.);
    let result = demand(&study, volume).unwrap();
    // The fourth, unrelated part does not load this connection.
    assert_eq!(result.shear_n, 2. * GRAVITY_M_S2);
    assert_eq!(result.utilization, None);
    assert!(demand(&study, None).unwrap_err().contains("load data"));
    study.rigid_links.push([path(2), path(0)]);
    assert!(
        demand(&study, volume)
            .unwrap_err()
            .contains("more than one")
    );
    study.rigid_links.pop();
    study.fixed.insert(path(2));
    assert!(
        demand(&study, volume)
            .unwrap_err()
            .contains("more than one")
    );
    study.fixed.clear();
    assert!(
        demand(&study, volume)
            .unwrap_err()
            .contains("fixed support")
    );
    study.fixed.insert(path(0));
    study.one_part.insert(assembly);
    assert!(
        demand(&study, volume)
            .unwrap_err()
            .contains("more than one")
    );
}

#[test]
fn connection_checks_require_unique_real_links_and_valid_dimensions() {
    let (_, receipt, _, _) = pair();
    let link = [
        receipt.leaves[0].path.clone(),
        receipt.leaves[1].path.clone(),
    ];
    let mut check = ConnectionCheck {
        markers: BTreeSet::new(),
        link: link.clone(),
        axis: 0,
        kind: ConnectionKind::Screws {
            row: None,
            count: 2,
            shear_each_n: None,
        },
    };
    let mut study = ForceStudy {
        connections: vec![check.clone()],
        ..Default::default()
    };
    assert!(study.validate().is_err());
    study.rigid_links.push(link);
    study.validate().unwrap();
    check.link.reverse();
    study.connections.push(check.clone());
    assert!(study.validate().is_err());
    study.connections.pop();
    study.connections[0].axis = 3;
    assert!(study.validate().is_err());
    study.connections[0].axis = 0;
    for kind in [
        ConnectionKind::Screws {
            row: None,
            count: 0,
            shear_each_n: None,
        },
        ConnectionKind::Screws {
            row: None,
            count: 1,
            shear_each_n: Some(-1.),
        },
        ConnectionKind::Weld {
            length_mm: 0.,
            throat_mm: 3.,
            shear_mpa: None,
        },
        ConnectionKind::Weld {
            length_mm: 1.,
            throat_mm: f64::NAN,
            shear_mpa: None,
        },
        ConnectionKind::Weld {
            length_mm: 1.,
            throat_mm: 1.,
            shear_mpa: Some(0.),
        },
        ConnectionKind::Weld {
            length_mm: f64::MAX,
            throat_mm: 2.,
            shear_mpa: None,
        },
    ] {
        study.connections[0].kind = kind;
        assert!(study.validate().is_err());
    }
}

#[test]
fn connection_markers_are_scoped_exclusive_and_never_redirect_loads() {
    let (doc, receipt, _, front) = pair();
    let path = |i: usize| receipt.leaves[i].path.clone();
    let mut check = ConnectionCheck {
        link: [path(0), path(1)],
        axis: 0,
        kind: ConnectionKind::Screws {
            row: None,
            count: 2,
            shear_each_n: Some(60.),
        },
        markers: BTreeSet::new(),
    };
    let legacy = serde_json::to_value(&check).unwrap();
    assert!(legacy.get("markers").is_none());
    assert!(legacy["kind"].get("row").is_none());
    assert_eq!(
        serde_json::from_value::<ConnectionCheck>(legacy).unwrap(),
        check
    );
    let mut study = ForceStudy {
        fixed: [path(0)].into(),
        rigid_links: vec![check.link.clone()],
        connections: vec![check.clone()],
        ..Default::default()
    };
    let run = |s: &ForceStudy| s.solve(&doc, &receipt, |_| Some(2_000_000.));
    let before = run(&study).unwrap();
    let bounds = |_: &OccurrencePath| Some([[0.; 3], [100.; 3]]);
    let demand = before.connection_demand(&study, &check, bounds).unwrap();
    let original_links = links(&study, doc.id());
    // A disconnected occurrence can display a ratio, but its own load
    // must not be added to the checked branch.
    check.markers.insert(path(2));
    study.connections[0] = check.clone();
    let after = run(&study).unwrap();
    assert_eq!(before.unsupported, after.unsupported);
    assert_eq!(
        demand,
        after.connection_demand(&study, &check, bounds).unwrap()
    );
    assert_ne!(original_links, links(&study, doc.id()));
    study.scope = Some(front);
    assert!(run(&study).unwrap_err().contains("outside"));
    study.scope = None;
    check.link = [path(0), path(3)];
    study.rigid_links.push(check.link.clone());
    study.connections.push(check);
    assert!(run(&study).unwrap_err().contains("only one connection"));
    study.connections[1].markers = [path(3)].into();
    run(&study).unwrap();
}

fn rated_row() -> ScrewRow {
    ScrewRow {
        axis: 1,
        lever_mm: 50.,
        eccentricity_mm: 5.,
        pullout_n: 350.,
        tensile_n: 1000.,
        head_n: 700.,
        bending_nm: 2.5,
    }
}

#[test]
fn screw_row_uses_signed_separation_and_separate_opening_and_bending_arms() {
    let (doc, receipt, _, front) = pair();
    let support = &receipt.leaves[0].path;
    let payload = &receipt.leaves[1].path;
    let base = [[950., -50., 100.], [1000., 50., 300.]];
    let right = [[1000., -50., 100.], [1100., 50., 300.]];
    let left = [[850., -50., 100.], [950., 50., 300.]];
    let run = |free, force_n, reversed: bool| {
        let link = [support.clone(), payload.clone()];
        let mut check = ConnectionCheck {
            link: link.clone(),
            axis: 0,
            markers: BTreeSet::new(),
            kind: ConnectionKind::Screws {
                count: 2,
                shear_each_n: Some(250.),
                row: Some(rated_row()),
            },
        };
        if reversed {
            check.link.reverse();
        }
        let study = ForceStudy {
            scope: Some(front),
            fixed: [support.clone()].into(),
            rigid_links: vec![link],
            connections: vec![check.clone()],
            acceleration_m_s2: [0.; 3],
            inputs: [(
                payload.clone(),
                ForceInput {
                    force_n,
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        };
        study
            .solve(&doc, &receipt, |_| Some(2_000_000.))
            .unwrap()
            .connection_demand(&study, &check, |path| {
                Some(if path == support { base } else { free })
            })
    };

    // The free center lies 50 mm beyond the joint. 200 N creates 10 N·m
    // of opening, balanced by 200 N of tension at a 50 mm contact arm.
    let load = [80., 0., -200.];
    let demand = run(right, load, false).unwrap();
    assert_eq!(demand, run(right, load, true).unwrap());
    assert_eq!(demand, run(left, [-80., 0., -200.], false).unwrap());
    assert_eq!(demand.moment_nm, 10.);
    assert_eq!(demand.normal_n, 80.);
    assert_eq!(demand.per_screw_n, Some(100.));
    let screw = demand.screw.unwrap();
    assert_eq!(screw.tension_n, 140.);
    // The local screw bending arm is only 5 mm.
    assert_eq!(screw.bending_nm, 0.5);
    assert_eq!(screw.combined, 1.);
    let compression = run(right, [-80., 0., -200.], true).unwrap();
    assert_eq!(compression.normal_n, 80.);
    assert_eq!(compression.screw.unwrap().tension_n, 100.);
    assert_eq!(
        run(left, [80., 0., 0.], false)
            .unwrap()
            .screw
            .unwrap()
            .tension_n,
        0.
    );

    // Shift the payload sideways relative to the interface to introduce
    // torsion about X. A lateral force instead produces bending about Z.
    let offset = [[1000., -50., 100.], [1100., 90., 300.]];
    for (bounds, force) in [(offset, [0., 0., -200.]), (right, [0., 200., 0.])] {
        assert!(run(bounds, force, false).unwrap_err().contains("off-axis"));
    }
    assert!(run(base, load, false).unwrap_err().contains("direction"));
}

#[test]
fn screw_row_rejects_bad_axes_arms_and_incomplete_installed_limits() {
    let (_, receipt, _, _) = pair();
    let check = ConnectionCheck {
        link: [
            receipt.leaves[0].path.clone(),
            receipt.leaves[1].path.clone(),
        ],
        axis: 0,
        markers: BTreeSet::new(),
        kind: ConnectionKind::Screws {
            count: 2,
            shear_each_n: Some(250.),
            row: Some(rated_row()),
        },
    };
    let mut study = ForceStudy {
        rigid_links: vec![check.link.clone()],
        connections: vec![check],
        ..Default::default()
    };
    let mut validate = |row, shear_each_n| {
        study.connections[0].kind = ConnectionKind::Screws {
            count: 2,
            shear_each_n,
            row: Some(row),
        };
        study.validate()
    };
    let row = rated_row();
    validate(
        ScrewRow {
            eccentricity_mm: 0.,
            ..row
        },
        Some(250.),
    )
    .unwrap();
    assert!(validate(row, None).is_err());
    for invalid in [
        ScrewRow { axis: 0, ..row },
        ScrewRow { axis: 3, ..row },
        ScrewRow {
            lever_mm: 0.,
            ..row
        },
        ScrewRow {
            eccentricity_mm: -1.,
            ..row
        },
        ScrewRow {
            eccentricity_mm: f64::NAN,
            ..row
        },
        ScrewRow {
            pullout_n: 0.,
            ..row
        },
        ScrewRow {
            tensile_n: -1.,
            ..row
        },
        ScrewRow {
            head_n: f64::INFINITY,
            ..row
        },
        ScrewRow {
            bending_nm: 0.,
            ..row
        },
    ] {
        assert!(validate(invalid, Some(250.)).is_err(), "{invalid:?}");
    }
}

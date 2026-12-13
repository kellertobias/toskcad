use super::*;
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
        ..Default::default()
    };
    let mut session = Session::new(doc).unwrap();
    let id = save_force_study(&mut session, &info, &study, "First", None).unwrap();
    assert_eq!(session.revision(), 1);
    let mut changed = study.clone();
    changed.one_part.insert(group);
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

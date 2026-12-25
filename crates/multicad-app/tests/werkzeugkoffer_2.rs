//! Checks that the shipped case and its native generator still agree.
#[path = "../examples/werkzeugkoffer_2.rs"]
#[allow(dead_code)]
mod demo;

use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{EntityData, EntityId, Mutation},
    drawings,
    exchange::read_print_plate,
    model::{prepare_apply_pose, read_saved_motion_study},
    project_file,
};
use multicad_model::{Compiler, DrawingProviders, EvaluationCache, Model};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn compiler() -> Compiler {
    Compiler {
        omit_display: true,
        ..Default::default()
    }
}

fn named(session: &Session, name: &str) -> EntityId {
    session
        .document()
        .entities()
        .find(|entity| entity.name == name)
        .unwrap_or_else(|| panic!("Missing {name}"))
        .id
}

fn named_geometry(session: &Session, model: &Model) -> Vec<(String, [i64; 6])> {
    let mut leaves: Vec<_> = model
        .snapshot()
        .leaf_occurrences
        .values()
        .map(|leaf| {
            let name = session.document().get(leaf.component).unwrap().name.clone();
            let bounds = std::array::from_fn(|i| {
                let position = if i < 3 {
                    leaf.bounds.min[i]
                } else {
                    leaf.bounds.max[i - 3]
                };
                (position * 1000.).round() as i64
            });
            (name, bounds)
        })
        .collect();
    leaves.sort();
    leaves
}

fn volume(compiler: &Compiler, session: &Session, body: EntityId) -> f64 {
    let model = compiler
        .compile_sources(session.document(), session.revision(), &[body])
        .unwrap();
    let shape = model.snapshot().body_sources[&body];
    model.snapshot().shapes[&shape].volume_mm3
}

fn shipped() -> Session {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/toolcase.tcd");
    let loaded = project_file::read(
        &mut std::fs::File::open(path).unwrap(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    Session::new(loaded.project.document).unwrap()
}

fn assert_connected_closed_mesh(triangles: &[[u32; 3]], name: &str) {
    assert!(!triangles.is_empty(), "{name} is missing its print surface");
    let mut edges = BTreeMap::<_, Vec<_>>::new();
    for (face, &[a, b, c]) in triangles.iter().enumerate() {
        assert!(
            a != b && b != c && c != a,
            "{name} has a degenerate triangle"
        );
        for (start, end) in [(a, b), (b, c), (c, a)] {
            let key = (start.min(end), start.max(end));
            edges.entry(key).or_default().push((face, start < end));
        }
    }
    let mut adjacent = vec![vec![]; triangles.len()];
    for (edge, sides) in edges {
        let [(a, forward_a), (b, forward_b)] = sides.as_slice() else {
            panic!("{name} has {} faces at edge {edge:?}", sides.len());
        };
        assert_ne!(
            forward_a, forward_b,
            "{name} has inconsistent winding at {edge:?}"
        );
        adjacent[*a].push(*b);
        adjacent[*b].push(*a);
    }
    let mut visited = vec![false; triangles.len()];
    let mut pending = vec![0];
    while let Some(face) = pending.pop() {
        if !std::mem::replace(&mut visited[face], true) {
            pending.extend(adjacent[face].iter().copied());
        }
    }
    assert!(
        visited.into_iter().all(|face| face),
        "{name} has disconnected shells"
    );
}

#[test]
fn shipped_drawers_are_single_closed_printable_bodies() {
    use multicad_core::{
        materials::Resolver,
        model::imports::mesh_file::{MeshFormat, decode_mesh_file},
    };
    use multicad_kernel::rust_kernel::{display::DisplayMesh, manufacturing::certify};
    use multicad_model::export::{
        Exporter,
        mesh::{read_three_mf, tessellate_manufacturing},
    };

    let session = shipped();
    let document = session.document();
    let revision = session.revision();
    let compiler = compiler();
    let model = compiler.compile(document, revision).unwrap();
    let snapshot = model.snapshot();
    let materials = Resolver::new(document).unwrap();
    let actor = Actor::local(Channel::Ui);
    let exporter = Exporter { compiler };
    let directory = tempfile::tempdir().unwrap();
    let mut checked = BTreeSet::new();
    for title in [
        "Large drawer 1",
        "Large drawer 2",
        "Small drawers row 1",
        "Small drawers row 2",
        "Small drawers row 3",
        "Small drawers row 4",
    ] {
        let plate = read_print_plate(document, named(&session, title)).unwrap();
        for placement in &plate.placements {
            let part = placement.source.part;
            let name = &document.get(part).unwrap().name;
            let material = materials.resolve(part).unwrap().material.unwrap();
            assert_eq!(document.get(material).unwrap().name, "PETG");
            assert!(
                checked.insert(part),
                "{name} occurs twice across the drawer plates"
            );
            let leaves = snapshot
                .leaf_occurrences
                .values()
                .filter(|leaf| leaf.component == part)
                .collect::<Vec<_>>();
            let [leaf] = leaves.as_slice() else {
                panic!(
                    "{name}: expected one physical occurrence, found {}",
                    leaves.len()
                )
            };
            let EntityData::Part { features, .. } = &document.get(part).unwrap().data else {
                panic!("{name} is not a Part")
            };
            assert_eq!(
                features.last(),
                Some(&leaf.producer),
                "{name} must show its final solid"
            );
            for &feature in &features[1..] {
                let boolean = multicad_core::model::read_boolean(document, feature).unwrap();
                for tool in &boolean.tools {
                    assert!(snapshot.consumed_bodies.contains(&tool.body));
                    assert!(!snapshot.bodies.contains_key(&tool.body));
                    assert!(
                        !snapshot
                            .leaf_occurrences
                            .values()
                            .any(|leaf| leaf.component == tool.body)
                    );
                }
            }
            let solid = model.solid(part).unwrap();
            let volume = solid.volume_mm3().unwrap();
            let count = solid.solid_count().unwrap();
            assert_eq!(count, 1, "{name}");
            assert!(volume.is_finite() && volume > 0., "{name}: {volume} mm³");
            let edges = solid.display_edges(0.1).unwrap();
            let front = edges
                .iter()
                .filter(|edge| edge.points_mm.iter().all(|point| point[1].abs() < 1e-7));
            assert_eq!(
                front.clone().count(),
                30,
                "{name} has extra fascia join outlines"
            );
            let seams = solid.coplanar_edge_indices();
            assert!(
                front.clone().any(|edge| seams.contains(&edge.index)),
                "{name} must classify its planar front subdivisions"
            );
            assert!(
                front.filter(|edge| !seams.contains(&edge.index)).count() >= 4,
                "{name} must preserve its front perimeter"
            );
            if name.starts_with("Lower large drawer") {
                let top = solid.bounds().unwrap().max[2];
                assert!(
                    edges.iter().any(|edge| seams.contains(&edge.index)
                        && edge.points_mm.iter().all(|p| (p[2] - top).abs() < 1e-7)),
                    "The illustrated top corner must omit its coplanar join seam"
                );
            }
            let mesh = tessellate_manufacturing(solid, &plate.quality, name)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_connected_closed_mesh(&mesh.triangles, name);

            let mut single = plate.clone();
            single.placements = vec![placement.clone()];
            let preview = exporter
                .print_plate_preview(document, revision, &single, &actor, None)
                .unwrap();
            assert!(preview.can_write(), "{name}: {:?}", preview.blocked);
            let [object] = preview.objects.as_slice() else {
                panic!("{name} must export as one object")
            };
            assert_eq!(object.part, part);
            assert_eq!(object.occurrence_path, placement.source.occurrence_path);
            assert!((object.volume_mm3 - volume).abs() <= 1e-8 * volume);
            let path = directory
                .path()
                .join(format!("drawer-{}.3mf", checked.len()));
            exporter
                .write_print_plate(
                    document,
                    revision,
                    &single,
                    &preview.key,
                    &path,
                    &actor,
                    None,
                )
                .unwrap();
            let bytes = std::fs::read(path).unwrap();
            let package = read_three_mf(&bytes).unwrap();
            assert_eq!(
                (package.objects, package.items, package.unit_scale),
                (1, 1, 1.)
            );
            let imported = decode_mesh_file(MeshFormat::ThreeMf, &bytes)
                .unwrap()
                .geometry;
            assert_eq!(imported.triangles.len(), object.triangles);
            assert_connected_closed_mesh(&imported.triangles, name);
            let bounds = imported.bounds().unwrap();
            for (actual, expected) in bounds
                .into_iter()
                .flatten()
                .zip(object.bounds_mm.into_iter().flatten())
            {
                assert!(
                    (actual - expected).abs() <= single.quality.chord_deviation_mm,
                    "{name}: {actual} != {expected}"
                );
            }
            let proof = certify(&DisplayMesh {
                vertices: imported.vertices.into_iter().flatten().collect(),
                indices: imported.triangles.into_iter().flatten().collect(),
                face_indices: vec![0; object.triangles],
            })
            .unwrap_or_else(|error| panic!("{name} exported a non-manifold mesh: {error:?}"));
            assert!(proof.signed_volume_mm3 > 0.);
            assert!((proof.signed_volume_mm3 - object.mesh_volume_mm3).abs() <= 1e-8 * volume);
            eprintln!(
                "{name}: {count} solid, {volume:.3} mm³, one closed 3MF object of {} triangles",
                object.triangles
            );
        }
    }
    assert_eq!(checked.len(), 10);
}

#[test]
fn bundled_toolcase_keeps_drawers_in_their_named_components() {
    let session = shipped();
    let document = session.document();
    let assembly = |name: &str| {
        document
            .entities()
            .find(|entity| {
                entity.name == name && matches!(entity.data, EntityData::Assembly { .. })
            })
            .unwrap_or_else(|| panic!("Missing component {name}"))
    };
    let index = multicad_core::hierarchy::Index::new(document).unwrap();
    assert!(index.diagnostics().is_empty());
    let wood = index
        .children(Some(assembly("Toolcase wood assembly").id))
        .unwrap();
    let rows = wood
        .iter()
        .map(|id| document.get(*id).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        rows.iter()
            .filter(|entity| matches!(entity.data, EntityData::Part { .. }))
            .count(),
        7
    );
    assert!(
        rows.iter()
            .any(|entity| entity.name == "Construction sketches"
                && matches!(entity.data, EntityData::Group { .. }))
    );
    assert_eq!(rows.len(), 8);
    let members = |name: &str| {
        let definition = assembly(name);
        let EntityData::Assembly { instances } = &definition.data else {
            unreachable!();
        };
        instances
            .iter()
            .map(|id| match document.get(*id).unwrap().data {
                EntityData::Instance { component, .. } => {
                    assert_eq!(index.parent(component).unwrap(), Some(definition.id));
                    component
                }
                _ => panic!("Assembly member {id} is not an instance"),
            })
            .collect::<Vec<_>>()
    };
    assert!(
        members("Lower drawer")
            .iter()
            .any(|id| { document.get(*id).unwrap().name.contains("fixed channel") })
    );
    let upper = members("Upper drawer");
    assert_eq!(index.parent(assembly("Upper drawer").id).unwrap(), None);
    assert!(upper.iter().any(|id| {
        document
            .get(*id)
            .unwrap()
            .name
            .starts_with("Upper large drawer")
    }));
    let rack = document
        .entities()
        .find(|entity| {
            entity.name == "Small drawer rack" && matches!(entity.data, EntityData::Group { .. })
        })
        .unwrap();
    let rack_members = index.children(Some(rack.id)).unwrap();
    for (name, count) in [
        ("M3 heat-set insert · rack mounting", 8),
        ("M3 countersunk · rack mounting", 8),
        ("Dovetail strip", 16),
        ("Ø5 rack magnet", 8),
    ] {
        assert_eq!(
            rack_members
                .iter()
                .filter(|id| document.get(**id).unwrap().name.starts_with(name))
                .count(),
            count,
            "{name}"
        );
    }
    let shelf = assembly("Rack and small drawers");
    assert_eq!(index.parent(shelf.id).unwrap(), Some(rack.id));
    let insides = members("Rack and small drawers");
    for i in 1..=8 {
        let name = format!("Small drawer {i}");
        assert!(insides.contains(&assembly(&name).id));
        assert_eq!(members(&name).len(), 2);
    }
    for (drawer, other) in [("Lower drawer", "1-"), ("Upper drawer", "2-")] {
        let members = members(drawer);
        for kind in ["Ø10 drawer magnet ", "Ø10 case magnet "] {
            assert_eq!(
                members
                    .iter()
                    .filter(|id| document
                        .get(**id)
                        .unwrap()
                        .name
                        .starts_with(&format!("{kind}{other}")))
                    .count(),
                2
            );
        }
        assert_eq!(
            members
                .iter()
                .filter(|id| document
                    .get(**id)
                    .unwrap()
                    .name
                    .starts_with("M4 × 12 countersunk · fixed slide"))
                .count(),
            6
        );
    }
    for sketch in document
        .entities()
        .filter(|entity| matches!(entity.data, EntityData::Sketch { .. }))
    {
        let group = index
            .parent(sketch.id)
            .unwrap()
            .expect("Every Toolcase sketch has a named parent");
        assert!(
            document
                .get(group)
                .unwrap()
                .name
                .ends_with("construction sketches")
                || document.get(group).unwrap().name == "Construction sketches"
        );
    }
    let owner = |name: &str, component: EntityId| {
        document.entities().any(|entity| {
            matches!(entity.data, EntityData::Sketch { .. })
                && entity.name.starts_with(name)
                && index
                    .parent(entity.id)
                    .unwrap()
                    .and_then(|id| index.parent(id).unwrap())
                    == Some(component)
        })
    };
    assert!(owner("Internal floor fillet", assembly("Lower drawer").id));
    assert!(owner("Dovetail groove", shelf.id));
}

#[test]
fn bundled_plywood_drawing_stays_inside_its_printable_area() {
    let session = shipped();
    let document = session.document();
    let revision = session.revision();
    let book = drawings::books(document).next().unwrap();
    let source = drawings::read(document, book).unwrap();
    let [page] = source.pages.as_slice() else {
        panic!("Expected one fabrication page");
    };
    let roots = multicad_model::drawing_preview_sources(document, page.id).unwrap();
    assert_eq!(roots.len(), 2);
    let scoped = compiler()
        .compile_sources(document, revision, &roots)
        .unwrap();
    let mut preview = scoped
        .drawing_page_preview(document, revision, &DrawingProviders::default(), page.id)
        .unwrap();
    assert!(
        scoped
            .drawing_page(document, revision, &DrawingProviders::default(), page.id)
            .is_err()
    );
    let started = std::time::Instant::now();
    let model = compiler().compile(document, revision).unwrap();
    let drawing = model
        .drawing_page(document, revision, &DrawingProviders::default(), page.id)
        .unwrap();
    eprintln!(
        "Full native WK-101 compile and projection: {:.3?}, {} feature shapes",
        started.elapsed(),
        model.snapshot().shapes.len()
    );
    assert!(drawing.dimension_points.is_empty());
    assert!(drawing.dimension_edges.is_empty());
    assert_eq!(preview.dimension_points.len(), page.views.len());
    for view in &page.views {
        assert!(!preview.dimension_points[&view.id].is_empty());
    }
    preview.dimension_points.clear();
    preview.dimension_edges.clear();
    assert_eq!(preview, drawing);
    let publication = compiler()
        .compile_drawing_pages(
            document,
            revision,
            &[page.id].into_iter().collect(),
            Default::default(),
            None,
        )
        .unwrap();
    let published = publication
        .drawing_page(document, revision, &DrawingProviders::default(), page.id)
        .unwrap();
    assert_eq!(published, drawing);
    assert_eq!(
        drawing
            .checked_page(document, revision, book, page.id)
            .unwrap()
            .len(),
        2
    );
    let conflicts = drawings::page_conflicts(page, 0, 1, &drawing).unwrap();
    assert!(conflicts.is_empty(), "{conflicts:#?}");
}

#[test]
fn bundled_case_matches_generator_and_keeps_export_sources() {
    let shipped = shipped();
    let fresh = demo::build().unwrap();
    for session in [&shipped, &fresh.session] {
        let info = project_file::info::read(session.document()).unwrap();
        assert_eq!(info.name, demo::NAME);
        assert!(info.description.contains("eight small drawers"));
        assert!(info.preview.is_some());
    }

    let compiler = compiler();
    let compile = |session: &Session| {
        compiler
            .compile(session.document(), session.revision())
            .unwrap()
    };
    let closed = compile(&shipped);
    let regenerated = compile(&fresh.session);
    assert_eq!(
        named_geometry(&shipped, &closed),
        named_geometry(&fresh.session, &regenerated)
    );
    let mut panels: Vec<_> = closed
        .cut_list(shipped.document())
        .unwrap()
        .into_iter()
        .map(|panel| {
            assert!(panel.fits_stock && panel.issues.is_empty());
            assert!((panel.cut.thickness_mm - 6.).abs() < 1e-6);
            panel.cut.finished_mm.map(|value| value.round() as u32)
        })
        .collect();
    panels.sort();
    assert_eq!(
        panels,
        [
            [306, 231],
            [306, 231],
            [341, 123],
            [341, 199],
            [341, 231],
            [341, 231],
            [341, 306]
        ]
    );
    for id in &fresh.print_plates {
        let name = &fresh.session.document().get(*id).unwrap().name;
        let existing = read_print_plate(shipped.document(), named(&shipped, name)).unwrap();
        let generated = read_print_plate(fresh.session.document(), *id).unwrap();
        let layout = |plate: multicad_core::exchange::PrintPlateDefinition| {
            plate
                .placements
                .into_iter()
                .map(|placement| (placement.position_mm, placement.rotation_deg))
                .collect::<Vec<_>>()
        };
        assert_eq!(layout(existing), layout(generated), "{name}");
    }
    assert_eq!(fresh.print_plates.len(), 13);
    for id in &fresh.studies {
        let name = &fresh.session.document().get(*id).unwrap().name;
        let existing = read_saved_motion_study(shipped.document(), named(&shipped, name))
            .unwrap()
            .query(&shipped)
            .unwrap();
        let generated = read_saved_motion_study(fresh.session.document(), *id)
            .unwrap()
            .query(&fresh.session)
            .unwrap();
        assert_eq!(
            existing.sample_values().unwrap(),
            generated.sample_values().unwrap(),
            "{name}"
        );
        assert_eq!(existing.pairs.len(), generated.pairs.len(), "{name}");
    }
}

#[test]
fn bundled_case_drawers_move_and_rebuild_from_edited_dimensions() {
    let mut shipped = shipped();
    let compiler = compiler();
    let mut cache = EvaluationCache::default();
    let closed = compiler
        .compile_cached(&mut cache, shipped.document(), shipped.revision(), None)
        .unwrap();
    let actor = Actor::local(Channel::CommandLine);
    let lower = read_saved_motion_study(
        shipped.document(),
        named(&shipped, "Lower drawer clearance"),
    )
    .unwrap();
    let drawer = &lower.pairs[0].a;
    let pose = named(&shipped, "Lower drawer extended");
    let prepared = prepare_apply_pose(&shipped, shipped.revision(), actor.clone(), pose).unwrap();
    let opened = compiler
        .compile_cached(
            &mut cache,
            prepared.prepared.document(),
            shipped.revision(),
            None,
        )
        .unwrap();
    let initial = closed.leaf_snapshot(drawer).unwrap();
    let extended = opened.leaf_snapshot(drawer).unwrap();
    assert!((initial.bounds.min[1] - extended.bounds.min[1] - 185.).abs() < 1e-5);
    for (name, travel) in [("Ø10 case magnet 1-1", 0.), ("Ø10 drawer magnet 1-1", 185.)] {
        let leaf = closed
            .snapshot()
            .leaf_occurrences
            .values()
            .find(|leaf| shipped.document().get(leaf.component).unwrap().name == name)
            .unwrap_or_else(|| panic!("Missing magnet {name}"));
        let moved = opened.leaf_snapshot(&leaf.path).unwrap();
        assert!(
            (leaf.bounds.min[1] - moved.bounds.min[1] - travel).abs() < 1e-5,
            "{name}"
        );
    }
    for side in ["left", "right"] {
        for (kind, travel) in [("fixed channel", 0.), ("moving member", 185.)] {
            let rail = format!("Drawer 1 · {side} 200 mm slide · {kind}");
            let closed_rail = closed
                .snapshot()
                .leaf_occurrences
                .values()
                .find(|leaf| {
                    shipped
                        .document()
                        .get(leaf.component)
                        .is_some_and(|part| part.name == rail)
                })
                .unwrap_or_else(|| panic!("Missing physical rail {rail}"));
            let open_rail = opened.leaf_snapshot(&closed_rail.path).unwrap();
            assert!((closed_rail.bounds.min[1] - open_rail.bounds.min[1] - travel).abs() < 1e-5);
        }
    }

    for (study, pose, travel) in [
        ("Upper drawer clearance", "Upper drawer extended", 185.),
        (
            "Small drawer and dovetail clearance",
            "Small drawer fit check",
            94.,
        ),
    ] {
        let study = read_saved_motion_study(shipped.document(), named(&shipped, study)).unwrap();
        let prepared = prepare_apply_pose(
            &shipped,
            shipped.revision(),
            actor.clone(),
            named(&shipped, pose),
        )
        .unwrap();
        let moved = compiler
            .compile_cached(
                &mut cache,
                prepared.prepared.document(),
                shipped.revision(),
                None,
            )
            .unwrap();
        for (path, expected) in [(&study.pairs[0].a, travel), (&study.pairs[0].b, 0.)] {
            let initial = closed.leaf_snapshot(path).unwrap();
            let final_state = moved.leaf_snapshot(path).unwrap();
            assert!(
                (initial.bounds.min[1] - final_state.bounds.min[1] - expected).abs() < 1e-5,
                "Incorrect travel for {pose} at {path:?}"
            );
        }
    }

    let before = volume(&compiler, &shipped, initial.component);
    let rack = closed
        .snapshot()
        .leaf_occurrences
        .values()
        .find(|leaf| {
            shipped
                .document()
                .get(leaf.component)
                .is_some_and(|part| part.name == "Small-drawer rack · 8 bays")
        })
        .expect("Missing physical rack")
        .component;
    let rack_before = volume(&compiler, &shipped, rack);
    let edits = [("drawer_disk_cell", "135"), ("dovetail_fit", "0.20")]
        .into_iter()
        .map(|(name, value)| {
            let mut parameter = shipped
                .document()
                .get(named(&shipped, name))
                .unwrap()
                .clone();
            let EntityData::Parameter { expression, .. } = &mut parameter.data else {
                panic!("Missing editable parameter {name}")
            };
            *expression = value.into();
            Mutation::Replace(parameter)
        })
        .collect();
    let prepared = shipped
        .prepare(Request {
            expected_revision: shipped.revision(),
            actor,
            label: "Resize cutting-disc compartment and adjust dovetail fit".into(),
            edits,
        })
        .unwrap();
    shipped.commit(prepared).unwrap();
    assert!((volume(&compiler, &shipped, initial.component) - before).abs() > 1.);
    assert!((volume(&compiler, &shipped, rack) - rack_before).abs() > 1.);
}

use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::Placement,
    drawings::{VectorCurve, VectorRole},
    plants::{self, PlantKind, PlantTreeDimensions},
    symbols,
};
use std::time::{Duration, Instant};

fn plant_scene(session: &Session) -> Arc<viewport::Scene> {
    let mut feed = viewport::SceneFeed::default();
    feed.set_backend(Backend::factory(GeometryBackend::Rust).unwrap()());
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        feed.tick(session.document(), session.revision());
        if feed.is_current(session.document().id(), session.revision()) {
            return feed.visible().unwrap().clone();
        }
        assert!(
            feed.error().is_none(),
            "native plant scene: {:?}",
            feed.error()
        );
        assert!(Instant::now() < deadline, "native plant scene timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn captioned_plant_part(document: &Document, occurrence: EntityId, name: &str) -> EntityId {
    let symbol = symbols::read_instance(document, occurrence).unwrap();
    symbol
        .ids
        .values()
        .copied()
        .find(|&id| {
            document.get(id).is_some_and(|entity| {
                entity.name == name && matches!(entity.data, EntityData::Part { .. })
            })
        })
        .unwrap_or_else(|| panic!("plant has no native Part named {name}"))
}

fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-4,
        "expected {expected}, found {actual}"
    );
}

#[test]
fn planting_publication_shows_distinct_linked_plan_symbols_and_colored_native_shapes() {
    let mut session = Session::new(Document::new("Planting in both views").unwrap()).unwrap();
    let actor = || Actor::local(Channel::Ui);
    let tree_point = [300., -200., 250.];
    let shrub_point = [4200., -100., 0.];
    let dimensions = PlantTreeDimensions {
        trunk_diameter_mm: 390.,
        crown_clearance_mm: 1900.,
        root_diameter_mm: 4600.,
        root_depth_mm: 900.,
    };
    let [tree, shrub] = [
        (PlantKind::Tree, 5800., 4200., tree_point),
        (PlantKind::Shrub, 760., 1100., shrub_point),
    ]
    .map(|(kind, height, spread, translation_mm)| {
        let definition = plants::generic_definition(kind).unwrap();
        let name = definition.name.clone();
        let mut request = plants::PlantPlaceRequest::new(
            &session,
            definition,
            name,
            height,
            spread,
            Placement {
                translation_mm,
                ..Default::default()
            },
        )
        .unwrap();
        if kind == PlantKind::Tree {
            request.set_tree_dimensions(dimensions).unwrap();
        }
        let prepared =
            plants::prepare_place(&session, session.revision(), actor(), &request).unwrap();
        session.commit(prepared).unwrap();
        request.placement.instance
    });
    let scene = plant_scene(&session);
    let spaces = scene.plant_root_spaces();
    let root = &spaces[&tree];
    assert!(!spaces.contains_key(&shrub));
    assert_eq!(root.diameter_mm, 4600.);
    assert_eq!(root.depth_mm, 900.);
    assert_eq!(root.pose.point([0.; 3]), tree_point);
    assert_eq!(
        root.pose.point([0., 0., -root.depth_mm]),
        [300., -200., -650.]
    );
    let plan = scene.architecture_plan().unwrap().as_ref().unwrap();
    for (instance, center, radius, role) in [
        (tree, [300., -200.], 2100., VectorRole::Visible),
        (tree, [300., -200.], 2300., VectorRole::Hidden),
        (shrub, [4200., -100.], 550., VectorRole::Visible),
    ] {
        assert!(plan.sources.contains(&instance));
        assert!(plan.vectors.iter().any(|vector| {
            vector.source == instance && vector.role == role
                && matches!(vector.curve, VectorCurve::Ellipse { center: at, major_mm, minor_mm, .. } if at == center && (major_mm - radius).abs() < 1e-4 && (minor_mm - radius).abs() < 1e-4)
        }), "missing analytic plan footprint for {instance}");
    }
    let branch_count = |source| {
        plan.vectors
            .iter()
            .filter(|vector| {
                vector.source == source && matches!(vector.curve, VectorCurve::Line { .. })
            })
            .count()
    };
    assert!(branch_count(tree) >= 3);
    assert_eq!(branch_count(shrub), 0);
    assert!(
        plan.vectors
            .iter()
            .filter(|vector| vector.source == shrub
                && matches!(vector.curve, VectorCurve::Ellipse { major_mm, .. } if major_mm < 550.))
            .count()
            >= 3
    );

    let document = session.document();
    let model = Compiler::default()
        .compile(document, session.revision())
        .unwrap();
    let crown = captioned_plant_part(document, tree, "Tree crown");
    let trunk = captioned_plant_part(document, tree, "Tree trunk");
    let foliage = captioned_plant_part(document, shrub, "Shrub foliage");
    for (part, diameter, bottom, top, green) in [
        (crown, 4200., 1900., 5800., true),
        (trunk, 390., 0., 1900., false),
        (foliage, 1100., 0., 760., true),
    ] {
        let producer = model.snapshot().body_sources[&part];
        let bounds = model.snapshot().shapes[&producer].bounds;
        near(bounds.max[0] - bounds.min[0], diameter);
        near(bounds.max[1] - bounds.min[1], diameter);
        near(bounds.min[2], bottom);
        if green {
            near(bounds.max[2], top);
        } else {
            assert!(bounds.max[2] >= top - 1e-4 && bounds.max[2] <= 5800.);
        }
        let occurrence = if part == foliage { shrub } else { tree };
        let displayed = scene
            .instances()
            .iter()
            .find(|instance| instance.id == occurrence)
            .unwrap();
        let geometry = scene.producer_geometry(displayed.geometry).unwrap();
        let colors: Vec<_> = model.snapshot().shapes[&displayed.geometry]
            .topology
            .elements
            .iter()
            .filter(|face| face.key.kind == multicad_core::references::TopologyKind::Face)
            .filter(|face| {
                assembly_face_part(document, displayed.geometry, face)
                    .is_some_and(|(source, _)| source == part)
            })
            .map(|face| geometry.face_color(face.key.ordinal).unwrap())
            .collect();
        assert!(
            !colors.is_empty(),
            "the displayed plant has no faces for {part}"
        );
        for [red, green_level, blue, _] in &colors {
            if green {
                assert!(green_level > red && green_level > blue, "{colors:?}");
            } else {
                assert!(red > green_level && green_level > blue, "{colors:?}");
            }
        }
        if green {
            let cylinder = std::f64::consts::PI * (diameter / 2.).powi(2) * (top - bottom);
            assert!(model.solid(producer).unwrap().volume_mm3().unwrap() < 0.95 * cylinder);
        }
    }
}

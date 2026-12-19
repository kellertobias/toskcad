//! Rebuild the actual shipped file, including the automatic stair openings.
use multicad_core::{
    commands::Session,
    document::EntityData,
    drawings,
    equipment::{self, Kind},
    model, project_file, symbols,
};
use multicad_model::Compiler;
use multicad_precision::PortableMath as _;

#[test]
fn linden_house_keeps_levels_stairwells_fixtures_and_sheets()
-> Result<(), Box<dyn std::error::Error>> {
    let doc = project_file::read(
        &mut &include_bytes!("../../../examples/house.tcd")[..],
        Default::default(),
        &project_file::supported_capabilities(),
    )?
    .project
    .document;
    let session = Session::new(doc)?;
    let doc = session.document();
    let params = session.parameters();
    let mut levels = model::levels(doc)
        .map(|e| Ok((e.id, model::resolve_level(doc, params, e.id)?.elevation_mm)))
        .collect::<Result<Vec<_>, Box<dyn std::error::Error>>>()?;
    levels.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(
        levels.iter().map(|l| l.1).collect::<Vec<_>>(),
        [-2000., 1000., 4000., 7000.]
    );
    let grade = model::ground(doc)?.unwrap().1;
    assert_eq!(grade.elevation_mm, 0.);
    assert!(!grade.patches.is_empty());
    let mut perimeters = 0;
    for e in model::walls(doc) {
        let wall = model::read_wall(doc, e.id)?;
        if wall.closed {
            let outer = model::resolve_wall(doc, params, &wall)?;
            assert_eq!(outer.height_mm, 2700.);
            if wall.level == Some(levels[0].0) {
                assert_eq!(outer.base_z_mm + outer.height_mm - grade.elevation_mm, 700.);
            }
            perimeters += 1;
        }
    }
    assert_eq!(perimeters, 3);
    let roofs=doc.entities().filter(|e|matches!(&e.data,EntityData::Feature{definition,..} if definition.type_id==model::ROOF_TYPE)).collect::<Vec<_>>();
    let mut layers = [0; 4];
    for e in roofs {
        let roof = model::read_roof(doc, e.id)?;
        assert_eq!(roof.level, levels[3].0);
        let part = doc.get(roof.output.body).unwrap();
        let EntityData::Part {
            material: Some(id), ..
        } = part.data
        else {
            panic!("missing roof material on {}", part.name)
        };
        let name = &doc.get(id).unwrap().name;
        let resolved = roof.resolve(doc, params)?;
        assert!((resolved.pitch_rad.to_degrees() - 30.).abs() < 1e-6);
        if part.name.ends_with("Base") {
            assert_eq!(name, "Roof deck");
            assert_eq!(resolved.thickness_mm, 26.);
            layers[0] += 1;
        } else if part.name.ends_with("Covering") {
            assert_eq!(name, "Standing seam steel");
            assert_eq!(resolved.thickness_mm, 0.8);
            layers[1] += 1;
        } else if part.name.contains("Rafter ") {
            assert_eq!(name, "Spruce");
            layers[2] += 1;
        } else if part.name.contains("Standing seam ") {
            layers[3] += 1;
        }
    }
    assert_eq!(layers, [4, 4, 38, 38]);
    assert!(doc.entities().any(|e| e.name == "Loft ladder · tread 11"));
    let m = Compiler::default().compile(doc, 0)?;
    assert!(m.snapshot().references.for_model(doc)?.all_resolved());
    assert_eq!(model::stairs(doc).count(), 2);
    for pair in levels[..3].windows(2) {
        assert!(model::stairs(doc).any(|e| {
            let stair = model::read_stair(doc, e.id).unwrap();
            stair.level == pair[0].0
                && stair.to_level == Some(pair[1].0)
                && stair.automatic_stairwell
        }));
    }
    assert_eq!(model::slabs(doc).count(), 4);
    for e in model::slabs(doc) {
        let slab = model::read_slab(doc, e.id)?;
        if slab.level == levels[3].0 {
            assert_eq!(slab.holes.len(), 1);
            let area = 12300. * 8900. - 800. * 1400.;
            let volume = m.solid(slab.output.body).unwrap().volume_mm3()?;
            assert!((volume - area * 26.).abs() < 1.);
            continue;
        }
        assert!(!slab.room_walls.is_empty());
        let resolved = model::resolve_slab(doc, params, &slab)?;
        assert_eq!(resolved.top_mm - resolved.bottom_mm, 300.);
        if slab.level == levels[1].0 {
            assert_eq!(resolved.bottom_mm - grade.elevation_mm, 700.);
        }
        let volume = m
            .solid(slab.output.body)
            .ok_or("Missing floor slab")?
            .volume_mm3()?;
        let opening = if slab.level == levels[0].0 {
            0.
        } else {
            (3160. + 1000. + 2430.) * 1000.
        };
        assert!(
            (volume - (12300. * 8900. - opening) * 300.).abs() < 1.,
            "{volume}"
        );
    }
    let mut bathroom = Vec::new();
    for (id, _) in symbols::definitions(doc)? {
        for (record, _) in symbols::instances(doc, id)? {
            if let Some(item) = equipment::resolve(doc, params, record)?
                && item.attachment.is_some_and(|(_, a)| a.floor == levels[2].0)
            {
                bathroom.push(item.template.kind);
            }
        }
    }
    for kind in [
        Kind::Washbasin,
        Kind::Toilet,
        Kind::Shower,
        Kind::Bathtub,
        Kind::CeilingLuminaire,
    ] {
        assert!(bathroom.contains(&kind), "{kind:?}");
    }
    for (name, point, normal) in [
        ("Cellar plan", [6000., 4300., -680.], [0., 0., -1.]),
        ("Living rooms", [6000., 4300., 2350.], [0., 0., -1.]),
        ("Bath and bedrooms", [6000., 4300., 5440.], [0., 0., -1.]),
        ("Attic framing", [6000., 4300., 7800.], [0., 0., -1.]),
        ("Cross section", [6000., 5300., 0.], [0., 1., 0.]),
        ("Stair section", [6500., 4300., 0.], [-1., 0., 0.]),
    ] {
        assert!(doc.entities().any(|e| e.name==name && matches!(e.data,EntityData::Plane{origin_mm, normal:n,anchor:None} if origin_mm==point && n==normal)), "{name}");
    }
    let scene = model::read_render_scene(doc, model::render_scenes(doc).next().unwrap().id)?;
    assert!(scene.studio.other_cameras.iter().any(|c| c.name == "Attic"));
    assert!(
        scene
            .studio
            .other_cameras
            .iter()
            .any(|c| c.name == "Workshop")
    );
    assert_eq!(scene.studio.other_cameras.len(), 4);
    let sources = symbols::project_sources(doc)?;
    assert_eq!(sources.len(), 14);
    for (_, source) in sources {
        let placed = symbols::instances(doc, source.definition)?;
        assert_eq!(placed.len(), 1);
        assert!(
            m.snapshot()
                .leaf_occurrences
                .keys()
                .any(|key| key.root == placed[0].1.instance),
            "{}",
            source.path
        );
    }
    // Check the saved occurrence paths, including all four placements of one
    // library definition. Independently sum panel moments about the header.
    use multicad_core::simulation::{self, ConnectionKind};
    let info = m.assembly_evaluation();
    let mut study = doc.entities().find_map(simulation::force_study).unwrap();
    assert_eq!(
        doc.get(study.scope.unwrap()).unwrap().name,
        "Entrance canopy"
    );
    assert_eq!(study.fixed.len(), 1);
    assert_eq!(study.connections.len(), 4);
    assert_eq!(study.inputs.len(), 4);
    assert_eq!(study.acceleration_m_s2, [0.; 3]);
    let mut markers = std::collections::BTreeSet::new();
    for check in &study.connections {
        assert_eq!(check.axis, 1);
        assert!(study.fixed.contains(&check.link[0]));
        assert_eq!(check.markers.len(), 1);
        assert!(markers.insert(check.markers.first().unwrap().root));
        let ConnectionKind::Library { install } = check.kind else {
            panic!("Missing screw")
        };
        assert_eq!((install.diameter_mm, install.length_mm), (6, 60));
        assert_eq!(install.contact_mm, Some(180.));
    }
    for last in [240., 480.] {
        let result = study.solve(doc, &info, |id| m.solid(id)?.volume_mm3().ok())?;
        for (check, load) in study.connections.iter().zip([90., 120., 165., last]) {
            let demand = result.connection_demand(&study, check, |p| {
                let b = &m.leaf_snapshot(p)?.bounds;
                Some([b.min, b.max])
            })?;
            let moment = 0.614 * load + 0.113 * 25.;
            assert!((demand.shear_n - load).abs() < 1e-6);
            assert!((demand.normal_n - 25.).abs() < 1e-6);
            assert!((demand.moment_nm - moment).abs() < 1e-6);
            let comparison = demand.catalog.unwrap();
            let tension = 25. + moment / 0.18;
            assert!((comparison.tension_n - tension).abs() < 1e-6);
            let ratio = comparison.ratio.unwrap();
            assert!((ratio - tension.portable_hypot(load) / 1100.).abs() < 1e-6);
            assert_eq!(ratio > 1., load == 480.);
        }
        study
            .inputs
            .values_mut()
            .find(|f| f.force_n[2] == -last)
            .unwrap()
            .force_n[2] = -480.;
    }
    let book = drawings::books(doc).next().unwrap();
    let pages = drawings::read(doc, book)?
        .pages
        .into_iter()
        .map(|page| (book, page.id))
        .collect::<Vec<_>>();
    assert_eq!(pages.len(), 7);
    let evaluation = m.drawings(doc, 0, &Default::default())?;
    assert!(drawings::pdf::book_pdf(doc, 0, &pages, &evaluation)?.starts_with(b"%PDF-"));
    Ok(())
}

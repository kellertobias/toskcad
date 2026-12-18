//! Rebuild the actual shipped file, including the automatic stair openings.
use multicad_core::{
    commands::Session,
    document::EntityData,
    drawings,
    equipment::{self, Kind},
    model, project_file, symbols,
};
use multicad_model::Compiler;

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
        [-2000., 1000., 4000.]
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
    assert_eq!(roofs.len(), 4);
    for e in roofs {
        assert_eq!(model::read_roof(doc, e.id)?.level, levels[2].0);
    }
    let m = Compiler::default().compile(doc, 0)?;
    assert!(m.snapshot().references.for_model(doc)?.all_resolved());
    assert_eq!(model::stairs(doc).count(), 2);
    for pair in levels.windows(2) {
        assert!(model::stairs(doc).any(|e| {
            let stair = model::read_stair(doc, e.id).unwrap();
            stair.level == pair[0].0
                && stair.to_level == Some(pair[1].0)
                && stair.automatic_stairwell
        }));
    }
    assert_eq!(model::slabs(doc).count(), 3);
    for e in model::slabs(doc) {
        let slab = model::read_slab(doc, e.id)?;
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
        ("Cross section", [6000., 5300., 0.], [0., 1., 0.]),
        ("Stair section", [6500., 4300., 0.], [-1., 0., 0.]),
    ] {
        assert!(doc.entities().any(|e| e.name==name && matches!(e.data,EntityData::Plane{origin_mm, normal:n,anchor:None} if origin_mm==point && n==normal)), "{name}");
    }
    let scene = model::read_render_scene(doc, model::render_scenes(doc).next().unwrap().id)?;
    assert_eq!(scene.studio.other_cameras.len(), 2);
    let book = drawings::books(doc).next().unwrap();
    let pages = drawings::read(doc, book)?
        .pages
        .into_iter()
        .map(|page| (book, page.id))
        .collect::<Vec<_>>();
    assert_eq!(pages.len(), 6);
    let evaluation = m.drawings(doc, 0, &Default::default())?;
    assert!(drawings::pdf::book_pdf(doc, 0, &pages, &evaluation)?.starts_with(b"%PDF-"));
    Ok(())
}

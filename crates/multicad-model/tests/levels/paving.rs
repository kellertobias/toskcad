use super::*;
use model::{GradePatch, GroundDefinition, PathGrade, PavingDefinition, PavingKind};
use multicad_core::document::{Entity, EntityData};

#[test]
fn paved_routes_keep_width_surface_and_site_or_endpoint_heights() {
    let mut doc = Document::new("Site access").unwrap();
    let mut material = |name: &str| {
        let e = Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: Some(2400.),
                color_rgba: [134, 133, 132, 255],
                section_hatch: None,
            },
        );
        let id = e.id;
        doc.insert(e).unwrap();
        id
    };
    let stone = material("Stone");
    let asphalt = material("Asphalt");
    let mut s = Session::new(doc).unwrap();
    let mut ground = GroundDefinition {
        elevation_mm: 50.,
        patches: vec![GradePatch {
            center_mm: [3000., 0.],
            half_size_mm: [2000., 1600.],
            rise_mm: 350.,
        }],
    };
    s.commit(model::prepare_ground(&s, s.revision(), actor(), Some(&ground)).unwrap())
        .unwrap();
    let site = model::ground(s.document()).unwrap().unwrap().0;
    let body = EntityId::new();
    let mut path = PavingDefinition {
        output: BodyOutput { body },
        kind: PavingKind::Walkway,
        route: vec![pt(0., 0.), pt(6000., 0.), pt(6000., 3200.)],
        width: length(1200.),
        grade: PathGrade::Ground { site },
    };
    let feature = commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            None,
            "Garden walk",
            &path,
            Some(stone),
        )
        .unwrap()
    });
    let check = |s: &Session, high, low, area, material| {
        let m = compile(s);
        let shape = &m.snapshot().shapes[&feature];
        near(shape.bounds.max[2], high, 1e-4);
        near(shape.bounds.min[2], low - 80., 1e-4);
        near(shape.volume_mm3, area * 80., 0.1);
        assert!(
            matches!(s.document().get(body).unwrap().data,EntityData::Part{material:Some(id),..} if id==material)
        );
    };
    check(&s, 400., 50., 9200. * 1200., stone);
    ground.patches[0].rise_mm = 520.;
    s.commit(model::prepare_ground(&s, s.revision(), actor(), Some(&ground)).unwrap())
        .unwrap();
    check(&s, 570., 50., 9200. * 1200., stone);
    path.kind = PavingKind::Driveway;
    path.grade = PathGrade::Graded {
        start: length(100.),
        end: length(800.),
    };
    path.width = length(3500.);
    path.route = vec![pt(0., 0.), pt(6000., 0.), pt(6000., 4000.)];
    commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            Some(feature),
            "Driveway",
            &path,
            Some(asphalt),
        )
        .unwrap()
    });
    check(&s, 800., 100., 10000. * 3500., asphalt);
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let doc = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap()
    .project
    .document;
    assert_eq!(model::read_paving(&doc, feature).unwrap(), path);
    let mut s = Session::new(doc).unwrap();
    check(&s, 800., 100., 10000. * 3500., asphalt);
    path.route = vec![pt(0., 0.), pt(6000., 8000.)];
    path.grade = PathGrade::Graded {
        start: length(-200.),
        end: length(50.),
    };
    commit(&mut s, |s| {
        model::prepare_paving(
            s,
            s.revision(),
            actor(),
            Some(feature),
            "Garage",
            &path,
            Some(asphalt),
        )
        .unwrap()
    });
    check(&s, 50., -200., 10000. * 3500., asphalt);
    path.route.push(pt(0., 0.));
    assert!(path.resolve(s.document(), s.parameters()).is_err());
}

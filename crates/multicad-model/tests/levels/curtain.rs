use super::*;
use model::{ColumnTop, CurtainWall};

#[test]
fn curtain_grid_is_native_in_plan_and_elevation_after_reopen_and_edit() {
    let mut s = Session::new(Document::new("Glazed facade").unwrap()).unwrap();
    let ground = level(&mut s, "Ground", 0.);
    let top = level(&mut s, "First", 3000.);
    let body = EntityId::new();
    let mut wall = CurtainWall {
        output: BodyOutput { body },
        level: Some(ground),
        start: pt(0., 0.),
        end: pt(3600., 0.),
        offset: length(0.),
        top: ColumnTop::Level(top),
        face_width: length(60.),
        frame_depth: length(140.),
        glass_thickness: length(20.),
        column_spacing: length(1200.),
        row_spacing: length(1500.),
    };
    let feature = commit(&mut s, |s| {
        model::prepare_curtain_wall(s, s.revision(), actor(), None, "Atrium", &wall).unwrap()
    });
    let mut views = vec![];
    for (name, v) in [("Plan", [0., 1., 0.]), ("Elevation", [0., 0., 1.])] {
        let id = EntityId::new();
        let mut page = Page::new(name);
        page.views.push(DrawingView {
            id,
            name: name.into(),
            source: ViewSource::Model {
                entities: vec![body],
            },
            frame: ReferenceFrame {
                origin_mm: [0.; 3],
                u: [1., 0., 0.],
                v,
            },
            kind: ViewKind::Projection,
            position_mm: [30., 40.],
            scale: Scale {
                numerator: 1,
                denominator: 50,
            },
            hidden_lines: false,
            tangent_edges: false,
            paper_chord_tolerance_mm: 0.01,
            guide: None,
            equipment_categories: None,
        });
        let (_, p) = prepare_create(&s, s.revision(), actor(), name, Some(page)).unwrap();
        s.commit(p).unwrap();
        views.push(id);
    }
    let mut bytes = vec![];
    project_file::write(
        &ProjectFile::new(s.document().clone()).unwrap(),
        &mut bytes,
        Default::default(),
    )
    .unwrap();
    let file = project_file::read(
        &mut bytes.as_slice(),
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .unwrap();
    let mut s = Session::new(file.project.document).unwrap();
    assert_eq!(
        model::read_curtain_wall(s.document(), feature).unwrap(),
        wall
    );
    let m = compile(&s);
    assert_eq!(m.solid(feature).unwrap().solid_count().unwrap(), 19);
    let snap = m.snapshot();
    let shape = &snap.shapes[&feature];
    let glass_area = 6. * 1120. * 1410.;
    near(
        shape.volume_mm3,
        (3600. * 3000. - glass_area) * 140. + glass_area * 20.,
        1e-2,
    );
    let tag = format!("component/{body}");
    let faces = shape
        .topology
        .elements
        .iter()
        .filter(|e| {
            e.key.kind == multicad_core::references::TopologyKind::Face
                && e.origins
                    .iter()
                    .any(|o| o.source == feature && o.role == tag)
        })
        .count();
    assert_eq!(faces, 36);
    let eval = m
        .drawings(s.document(), s.revision(), &Default::default())
        .unwrap();
    for (i, id) in views.into_iter().enumerate() {
        let ViewEvaluation::Ready { vectors, .. } = &eval.views[&id] else {
            panic!("view {i}: {:?}", eval.views[&id])
        };
        let points: Vec<_> = vectors
            .iter()
            .filter(|v| {
                v.source == body
                    && v.role
                        == if i == 0 {
                            VectorRole::Section
                        } else {
                            VectorRole::Visible
                        }
            })
            .flat_map(|v| &v.preview_mm)
            .collect();
        let found = |x: f64, y: f64| {
            points
                .iter()
                .any(|p| (p[0] - x).abs() < 0.01 && (p[1] - y).abs() < 0.01)
        };
        if i == 0 {
            assert!(found(60., 10.) && found(1180., 70.), "plan {points:?}")
        } else {
            assert!(
                found(60., 60.) && found(1180., 1470.) && found(1240., 1530.),
                "elevation {points:?}"
            )
        }
    }
    wall.end = pt(4000., 0.);
    wall.top = ColumnTop::Height(length(2400.));
    wall.column_spacing = length(1000.);
    wall.row_spacing = length(800.);
    wall.glass_thickness = length(16.);
    wall.face_width = length(50.);
    assert_eq!(
        commit(&mut s, |s| model::prepare_curtain_wall(
            s,
            s.revision(),
            actor(),
            Some(feature),
            "Atrium",
            &wall
        )
        .unwrap()),
        feature
    );
    let changed = compile(&s);
    assert_eq!(changed.solid(feature).unwrap().solid_count().unwrap(), 33);
    near(
        changed.snapshot().shapes[&feature].bounds.max[2],
        2400.,
        1e-5,
    );
    near(
        changed.snapshot().shapes[&feature].bounds.max[0],
        4000.,
        1e-5,
    );
    let mut coincident = wall.clone();
    coincident.end = coincident.start.clone();
    let mut crowded = wall.clone();
    crowded.row_spacing = length(65.);
    let mut too_thick = wall.clone();
    too_thick.glass_thickness = too_thick.frame_depth.clone();
    for invalid in [coincident, crowded, too_thick] {
        assert!(
            model::prepare_curtain_wall(
                &s,
                s.revision(),
                actor(),
                Some(feature),
                "Atrium",
                &invalid
            )
            .is_err()
        );
    }
    assert_eq!(
        model::read_curtain_wall(s.document(), feature).unwrap(),
        wall
    );
}

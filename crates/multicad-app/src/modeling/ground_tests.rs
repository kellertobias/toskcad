use super::*;
use multicad_core::{
    commands::{Actor, Channel, Session},
    drawings::*,
    model::{self, length},
    project_file::{self, ProjectFile},
    references::ReferenceFrame,
};
fn actor() -> Actor {
    Actor::local(Channel::Ui)
}
#[test]
fn basement_walls_are_pickable_editable_and_sectioned_across_ground_changes() {
    let mut s = Session::new(Document::new("Basement").unwrap()).unwrap();
    let (level, p) = model::prepare_level(
        &s,
        s.revision(),
        actor(),
        "Basement",
        &model::LevelDefinition {
            elevation: length(-3000.),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let (wall_type, p) = model::prepare_wall_type(
        &s,
        s.revision(),
        actor(),
        "Partition",
        &model::WallTypeDefinition {
            thickness: length(200.),
            height: length(2000.),
            justification: model::Justification::Center,
            material: None,
        },
    )
    .unwrap();
    s.commit(p).unwrap();
    let mut walls = vec![];
    for (x, height) in [(-1000., 2000.), (1000., 4500.)] {
        let r = model::WallRequest::new(
            "Basement wall",
            model::WallDefinition {
                output: model::BodyOutput {
                    body: EntityId::new(),
                },
                wall_type,
                layer_placement: None,
                path: vec![[length(x), length(-2000.)], [length(x), length(2000.)]],
                route: None,
                closed: false,
                tilt_deg: 0.,
                automatic_slab: false,
                stair_cut: None,
                level: Some(level),
                base_z: length(0.),
                height: Some(length(height)),
                thickness: None,
                justification: None,
                openings: vec![],
                cutouts: vec![],
            },
        );
        let p = model::prepare_wall(&s, s.revision(), actor(), &r).unwrap();
        s.commit(p.prepared).unwrap();
        walls.push((r, x, height));
    }
    let mut page = Page::new("Section");
    let view = EntityId::new();
    page.views.push(DrawingView {
        id: view,
        name: "Basement section".into(),
        source: ViewSource::Model {
            entities: walls.iter().map(|(r, _, _)| r.body).collect(),
        },
        frame: ReferenceFrame {
            origin_mm: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 0., 1.],
        },
        kind: ViewKind::Section {
            offset_mm: 0.,
            range: SectionRange::SectionOnly,
            window: SectionWindow::default(),
        },
        position_mm: [110., 95.],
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
    let (_, p) = prepare_create(&s, s.revision(), actor(), "Basement section", Some(page)).unwrap();
    s.commit(p).unwrap();
    for elevation_mm in [100., -300.] {
        let source = model::GroundDefinition {
            elevation_mm,
            patches: vec![model::GradePatch {
                center_mm: [0., 0.],
                half_size_mm: [2000., 1000.],
                rise_mm: 350.,
            }],
        };
        let edit = model::prepare_ground(&s, s.revision(), actor(), Some(&source)).unwrap();
        s.commit(edit).unwrap();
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
        s = Session::new(file.project.document).unwrap();
        let (ground, g) = model::ground(s.document()).unwrap().unwrap();
        assert_eq!(g, source);
        let scene = super::curved_wall_tests::publish(&s);
        let model = Compiler::default()
            .compile(s.document(), s.revision())
            .unwrap();
        let snap = model.snapshot();
        let eval = model
            .drawings(s.document(), s.revision(), &Default::default())
            .unwrap();
        let ViewEvaluation::Ready { vectors, .. } = &eval.views[&view] else {
            panic!("{:?}", eval.views[&view])
        };
        assert!(
            vectors
                .iter()
                .filter(|v| v.source == ground)
                .flat_map(|v| &v.preview_mm)
                .any(|p| (p[1] - elevation_mm - 350.).abs() < 1e-6)
        );
        for (r, x, h) in &walls {
            let shape = &snap.shapes[&r.feature];
            assert!((shape.bounds.min[2] + 3000.).abs() < 1e-5);
            assert!((shape.bounds.max[2] + 3000. - h).abs() < 1e-5);
            let hit = scene
                .pick_face(viewport::Ray::new([*x, 0., 3000.], [0., 0., -1.]).unwrap())
                .unwrap();
            assert_eq!(hit.instance, r.body);
            assert!(
                vectors
                    .iter()
                    .any(|v| v.source == r.body && v.role == VectorRole::Section)
            );
        }
    }
    for (r, _, h) in walls {
        let mut wall = model::read_wall(s.document(), r.feature).unwrap();
        wall.height = Some(length(h + 200.));
        let p = model::prepare_wall_edit(&s, s.revision(), actor(), r.feature, &wall).unwrap();
        s.commit(p.prepared).unwrap();
        let m = Compiler::default()
            .compile(s.document(), s.revision())
            .unwrap();
        assert!((m.snapshot().shapes[&r.feature].bounds.max[2] + 2800. - h).abs() < 1e-5);
    }
}

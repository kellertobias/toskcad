use super::{
    curved_wall_tests::{publish, refresh_scene},
    *,
};
use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Entity, Mutation},
    hierarchy::{self, Action},
    model::{
        self, BodyOutput, LevelDefinition, PedestalFootprint, PedestalOptions, SlabDefinition,
        SlabKind, StairDefinition, StairForm, length,
    },
    project_file::ProjectFile,
};
use multicad_ui::{application::DocumentStorage, storage::SaveMode};

const TOP: [u8; 4] = [202, 177, 115, 255];
const SIDE: [u8; 4] = [61, 93, 124, 255];

#[test]
fn live_pedestal_scene_keeps_separate_finishes_on_the_top_sides_and_stair_notch() {
    let actor = || Actor::local(Channel::Ui);
    let material = |name, color| {
        Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                color_rgba: color,
                section_hatch: None,
            },
        )
    };
    let top = material("Buff limestone", TOP);
    let side = material("Blue plaster", SIDE);
    let source = Document::new("Pedestal finishes")
        .unwrap()
        .edited(&[
            Mutation::Insert(top.clone()),
            Mutation::Insert(side.clone()),
        ])
        .unwrap();
    let mut session = Session::new(source).unwrap();
    let (ground, prepared) = model::prepare_level(
        &session,
        0,
        actor(),
        "Ground",
        &LevelDefinition {
            elevation: length(0.),
            height: length(3000.),
            slab_thickness: length(200.),
        },
    )
    .unwrap();
    session.commit(prepared).unwrap();
    let pedestal = SlabDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level: ground,
        kind: SlabKind::Pedestal,
        pedestal: Some(PedestalOptions {
            footprint: Some(PedestalFootprint::Rectangle {
                center: Box::new([1300., 0.].map(length)),
                width: length(1000.),
                depth: length(1400.),
            }),
            top_material: Some(top.id),
            side_material: Some(side.id),
        }),
        outline: vec![],
        room_walls: vec![],
        thickness: Some(length(600.)),
        holes: vec![],
    };
    let prepared = model::prepare_slab(
        &session,
        session.revision(),
        actor(),
        "Limestone platform",
        &pedestal,
        None,
    )
    .unwrap();
    let feature = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    let mut feed = viewport::SceneFeed::default();
    feed.set_backend(Backend::factory(GeometryBackend::default()).unwrap()());
    let above = |scene: &viewport::Scene| {
        scene
            .pick_face(viewport::Ray::new([805., 0., 1000.], [0., 0., -1.]).unwrap())
            .unwrap()
    };
    let before = refresh_scene(&mut feed, &session);
    assert_eq!(above(&before).instance, pedestal.output.body);
    assert_finish(&before, feature, [1400., 0., 1200.], [0., 0., -1.], TOP);
    assert_finish(&before, feature, [1400., -1200., 300.], [0., 1., 0.], SIDE);

    let mut stair = StairDefinition {
        output: BodyOutput {
            body: EntityId::new(),
        },
        level: ground,
        to_level: None,
        to_pedestal: Some(feature),
        slab_thickness: None,
        automatic_stairwell: false,
        form: StairForm::Straight,
        start: [0., 0.].map(length),
        direction_deg: 0.,
        width: length(600.),
        risers: 4,
        going: length(270.),
    };
    let prepared = model::prepare_stair(
        &session,
        session.revision(),
        actor(),
        "Four steps",
        &stair,
        None,
    )
    .unwrap();
    let stair_id = prepared.outputs[0].feature;
    session.commit(prepared.prepared).unwrap();
    let opened = refresh_scene(&mut feed, &session);
    assert_eq!(above(&opened).instance, stair.output.body);
    assert!((above(&opened).point_mm[2] - 450.).abs() < 1e-6);
    assert_finish(&opened, feature, [805., 0., 525.], [0., 1., 0.], SIDE);
    assert_finish(&opened, feature, [1400., 0., 1200.], [0., 0., -1.], TOP);

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("pedestal-finishes.tcd");
    let mut files = crate::files::ProjectStore::default();
    let project = ProjectFile::new(session.document().clone()).unwrap();
    files
        .save_project(&path, &project, SaveMode::Create)
        .unwrap();
    let saved = files.open_project(&path).unwrap().file.document;
    assert_eq!(model::read_slab(&saved, feature).unwrap(), pedestal);
    assert_eq!(
        model::read_stair(&saved, stair_id).unwrap().to_pedestal,
        Some(feature)
    );
    let reopened = publish(&Session::new(saved).unwrap());
    assert_eq!(above(&reopened).instance, stair.output.body);
    assert_finish(&reopened, feature, [805., 0., 525.], [0., 1., 0.], SIDE);
    assert_finish(&reopened, feature, [1400., 0., 1200.], [0., 0., -1.], TOP);

    // The top tread now ends exactly where the platform starts.
    stair.start[0] = length(-280.);
    let moved =
        model::prepare_stair_edit(&session, session.revision(), actor(), stair_id, &stair).unwrap();
    session.commit(moved.prepared).unwrap();
    let touching = refresh_scene(&mut feed, &session);
    assert_eq!(above(&touching).instance, pedestal.output.body);
    session.undo(session.revision(), actor()).unwrap();
    assert_eq!(
        above(&refresh_scene(&mut feed, &session)).instance,
        stair.output.body
    );

    let deleted = hierarchy::prepare(
        &session,
        session.revision(),
        actor(),
        Action::Delete {
            id: stair.output.body,
        },
    )
    .unwrap();
    session.commit(deleted.prepared).unwrap();
    assert_eq!(
        above(&refresh_scene(&mut feed, &session)).instance,
        pedestal.output.body
    );
}

fn assert_finish(
    scene: &viewport::Scene,
    feature: EntityId,
    point: [f64; 3],
    direction: [f64; 3],
    color: [u8; 4],
) {
    let hit = scene
        .pick_face(viewport::Ray::new(point, direction).unwrap())
        .unwrap();
    assert_eq!(hit.geometry, feature);
    assert_eq!(
        scene.geometries()[&feature].face_color(hit.key.ordinal),
        Some(color)
    );
}

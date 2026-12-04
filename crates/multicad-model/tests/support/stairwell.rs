use multicad_core::{
    commands::{Actor, Channel, Session},
    document::{Document, EntityId},
    model::{self, BodyOutput, LevelDefinition, SlabDefinition, SlabKind, length},
};

pub const FLOOR_NAMES: [&str; 3] = ["Ground", "Mezzanine", "Upper floor"];
pub const ELEVATIONS: [f64; 3] = [0., 2850., 5650.];
pub const SLAB_SIZE: [f64; 2] = [10_000., 6000.];
pub const SLAB_DEPTH: f64 = 200.;
pub const START: [f64; 2] = [1800., 2200.];
pub const DIRECTION_POINT: [f64; 2] = [2800., 2200.];
pub const OPENING_POINT: [f64; 2] = [2200., 2200.];

pub fn levels() -> (Session, [EntityId; 3]) {
    let mut session = Session::new(Document::new("Stairwell verification").unwrap()).unwrap();
    let levels = std::array::from_fn(|i| {
        let (id, prepared) = model::prepare_level(
            &session,
            session.revision(),
            Actor::local(Channel::Ui),
            FLOOR_NAMES[i],
            &LevelDefinition {
                elevation: length(ELEVATIONS[i]),
                height: length(3200.),
                slab_thickness: length(SLAB_DEPTH),
            },
        )
        .unwrap();
        session.commit(prepared).unwrap();
        id
    });
    (session, levels)
}

pub fn add_slab(session: &mut Session, level: EntityId, name: &str, x: f64) -> EntityId {
    let body = EntityId::new();
    let [width, depth] = SLAB_SIZE;
    let prepared = model::prepare_slab(
        session,
        session.revision(),
        Actor::local(Channel::Ui),
        name,
        &SlabDefinition {
            output: BodyOutput { body },
            pedestal: None,
            room_walls: vec![],
            level,
            kind: SlabKind::Slab,
            outline: [[x, 0.], [x + width, 0.], [x + width, depth], [x, depth]]
                .map(|point| point.map(length))
                .to_vec(),
            thickness: None,
            holes: vec![],
        },
        None,
    )
    .unwrap();
    session.commit(prepared.prepared).unwrap();
    body
}

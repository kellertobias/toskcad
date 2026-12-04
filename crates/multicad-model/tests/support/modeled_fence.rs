use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Entity, EntityData, EntityId, Mutation},
    model::{
        self, AssemblyRequest, ComponentPlacementRequest, PrimitiveFrame, PrimitiveParameters,
        PrimitiveRequest, length,
    },
};

pub const SECTION_NAME: &str = "Sample fence section";
pub const LENGTH: f64 = 1000.;

/// A source assembly with a full-width rail and an off-center, differently
/// colored post. The run must retain both child shapes in every section.
pub fn modeled_section(session: &mut Session) -> EntityId {
    let actor = || Actor::local(Channel::Ui);
    let mut parts = vec![];
    let mut members = vec![];
    for (name, box_size, position, color) in [
        (
            "Navy rail",
            [LENGTH, 100., 80.],
            [0., -50., 600.],
            [40, 90, 160, 255],
        ),
        (
            "Amber post",
            [120., 160., 600.],
            [320., -80., 0.],
            [170, 95, 40, 255],
        ),
    ] {
        let material = Entity::new(
            name,
            EntityData::Material {
                density_kg_m3: None,
                section_hatch: None,
                color_rgba: color,
            },
        );
        let part = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: box_size.map(length),
                frame: PrimitiveFrame {
                    origin: position.map(length),
                    ..Default::default()
                },
            },
        );
        let prepared =
            model::prepare_primitive(session, session.revision(), actor(), &part).unwrap();
        session.commit(prepared.prepared).unwrap();
        let mut entity = session.document().get(part.body).unwrap().clone();
        let EntityData::Part {
            material: appearance,
            ..
        } = &mut entity.data
        else {
            panic!("the modeled fence member must be a Part");
        };
        *appearance = Some(material.id);
        session
            .apply(Request {
                expected_revision: session.revision(),
                actor: actor(),
                label: "Set the source fence member material".into(),
                edits: vec![Mutation::Insert(material), Mutation::Replace(entity)],
            })
            .unwrap();
        let placement = ComponentPlacementRequest::new(part.body, Default::default());
        let prepared =
            model::prepare_place_component(session, session.revision(), actor(), &placement)
                .unwrap();
        session.commit(prepared.prepared).unwrap();
        parts.push(part.body);
        members.push(placement.instance);
    }
    let assembly = AssemblyRequest::new(SECTION_NAME, members, parts);
    let prepared =
        model::prepare_assembly(session, session.revision(), actor(), &assembly).unwrap();
    session.commit(prepared.prepared).unwrap();
    assembly.assembly
}

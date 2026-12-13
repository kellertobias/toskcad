//! Material definitions and assignments shared by the cabinet and front panel.
use super::{Error, actor};
use multicad_core::{
    commands::Session,
    document::{Entity, EntityData, EntityId},
    materials::{Assignment, TagEdit, prepare_assignment, prepare_library, prepare_tags},
};

pub(super) fn hardware_steel(session: &mut Session, parts: &[EntityId]) -> Result<(), Error> {
    assign_new(
        session,
        parts,
        material("Hardware steel", 7850., [155, 164, 173, 255]),
    )
}

pub(super) fn assign_new(
    session: &mut Session,
    parts: &[EntityId],
    material: Entity,
) -> Result<(), Error> {
    let id = material.id;
    let prepared = prepare_library(session, session.revision(), actor(), &[material])?;
    session.commit(prepared)?;
    assign(session, parts, id)
}

pub(super) fn material(name: &str, density: f64, color: [u8; 4]) -> Entity {
    Entity::new(
        name,
        EntityData::Material {
            density_kg_m3: Some(density),
            color_rgba: color,
            section_hatch: None,
        },
    )
}
pub(super) fn tag(session: &mut Session, parts: &[EntityId], tag: &str) -> Result<(), Error> {
    let prepared = prepare_tags(
        session,
        session.revision(),
        actor(),
        parts,
        &TagEdit::Add([tag.to_string()].into()),
    )?;
    session.commit(prepared)?;
    Ok(())
}
pub(super) fn assign(
    session: &mut Session,
    parts: &[EntityId],
    material: EntityId,
) -> Result<(), Error> {
    let prepared = prepare_assignment(
        session,
        session.revision(),
        actor(),
        parts,
        &Assignment {
            material: Some(material),
            stock: None,
            appearance: None,
            hatch: None,
        },
    )?;
    session.commit(prepared)?;
    Ok(())
}

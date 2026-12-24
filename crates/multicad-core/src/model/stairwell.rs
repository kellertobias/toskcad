//! Stair-owned openings for slabs and raised platforms. Each receiving solid
//! derives its opening from the current stair rather than storing a second
//! copy of the geometry.
use super::{
    SLAB_TYPE, STAIR_TYPE, SlabKind, StairDefinition, common::parameter_links, read_slab,
    read_stair, slabs, stairs,
};
use crate::document::{Document, DocumentError, Entity, EntityData, EntityId};
use std::collections::{BTreeMap, BTreeSet};

fn active_cutting_stairs(
    document: &Document,
) -> impl Iterator<Item = Result<(EntityId, StairDefinition), DocumentError>> {
    stairs(document)
        .filter(|entity| {
            matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
                if definition.data.get("automatic_stairwell").and_then(serde_json::Value::as_bool) == Some(true)
                    || definition.data.get("to_pedestal").is_some_and(|id| !id.is_null()))
        })
        .map(|entity| read_stair(document, entity.id).map(|stair| (entity.id, stair)))
}

fn active_slab(entity: &Entity) -> bool {
    matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
        if definition.type_id == SLAB_TYPE)
}

/// Active stairwell sources whose destination is this exact floor level.
pub fn stairwells_for_level(
    document: &Document,
    level: EntityId,
) -> Result<Vec<(EntityId, StairDefinition)>, DocumentError> {
    active_cutting_stairs(document)
        .filter(|source| match source {
            Ok((_, stair)) => stair.automatic_stairwell && stair.to_level == Some(level),
            Err(_) => true,
        })
        .collect()
}

/// Active stairs explicitly attached to the supplied pedestal feature.
pub fn stairs_for_pedestal(
    document: &Document,
    pedestal: EntityId,
) -> Result<Vec<(EntityId, StairDefinition)>, DocumentError> {
    active_cutting_stairs(document)
        .filter(|source| match source {
            Ok((_, stair)) => stair.to_pedestal == Some(pedestal),
            Err(_) => true,
        })
        .collect()
}

pub(crate) fn stairwell_evaluation_dependencies(
    document: &Document,
    id: EntityId,
) -> Result<Option<BTreeSet<EntityId>>, DocumentError> {
    let Some(entity) = document.get(id) else {
        return Ok(None);
    };
    if matches!(&entity.data, EntityData::Feature { definition, .. }
        if definition.type_id == STAIR_TYPE
            && definition.data.get("to_pedestal").is_some_and(|id| !id.is_null()))
    {
        let stair = read_stair(document, id)?;
        if let Some(target) = stair.to_pedestal {
            let pedestal = read_slab(document, target)?;
            // The stair resolves the authored elevation and height, so it
            // only needs those inputs. The pedestal's evaluated solid can
            // then depend on the stair without forming an evaluation cycle.
            return Ok(Some(
                entity
                    .references()
                    .into_iter()
                    .filter(|link| link.role != "to_pedestal")
                    .map(|link| link.target)
                    .chain(std::iter::once(pedestal.level))
                    .chain(
                        parameter_links(pedestal.thickness.iter().collect())
                            .into_iter()
                            .map(|link| link.target),
                    )
                    .collect(),
            ));
        }
    }
    if !active_slab(entity) {
        return Ok(None);
    }
    let source = read_slab(document, id)?;
    let stairs = match source.kind {
        SlabKind::Slab => stairwells_for_level(document, source.level)?,
        SlabKind::Pedestal => stairs_for_pedestal(document, id)?,
    };
    if stairs.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        entity
            .references()
            .into_iter()
            .map(|link| link.target)
            .chain(stairs.into_iter().map(|(id, _)| id))
            .collect(),
    ))
}

/// Derived (stair, receiver) edges used for transaction invalidation only.
pub(crate) fn stairwell_invalidation_edges(
    document: &Document,
) -> Result<Vec<(EntityId, EntityId)>, DocumentError> {
    let mut by_level = BTreeMap::<EntityId, Vec<EntityId>>::new();
    let mut by_pedestal = BTreeMap::<EntityId, Vec<EntityId>>::new();
    for source in active_cutting_stairs(document) {
        let (stair_id, stair) = source?;
        if let Some(pedestal) = stair.to_pedestal {
            by_pedestal.entry(pedestal).or_default().push(stair_id);
        } else if let Some(level) = stair.to_level {
            by_level.entry(level).or_default().push(stair_id);
        }
    }
    let mut edges = Vec::new();
    let hatch_drivers = crate::equipment::hatch_drivers(document)?;
    if by_level.is_empty() && by_pedestal.is_empty() && hatch_drivers.is_empty() {
        return Ok(edges);
    }
    for entity in slabs(document).filter(|entity| active_slab(entity)) {
        let slab = read_slab(document, entity.id)?;
        let stairs = match slab.kind {
            SlabKind::Slab => {
                edges.extend(hatch_drivers.iter().map(|driver| (*driver, entity.id)));
                by_level.get(&slab.level)
            }
            SlabKind::Pedestal => by_pedestal.get(&entity.id),
        };
        if let Some(stairs) = stairs {
            edges.extend(stairs.iter().map(|&stair| (stair, entity.id)));
        }
    }
    Ok(edges)
}

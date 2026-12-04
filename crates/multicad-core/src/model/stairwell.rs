//! A stair owns its opening. Receiving slabs depend on that source without
//! persisting a second, potentially stale copy of the stair's footprint.
use super::{SLAB_TYPE, SlabKind, StairDefinition, read_slab, read_stair, slabs, stairs};
use crate::document::{Document, DocumentError, Entity, EntityData, EntityId};
use std::collections::{BTreeMap, BTreeSet};

fn active_stairwells(
    document: &Document,
) -> impl Iterator<Item = Result<(EntityId, StairDefinition), DocumentError>> {
    stairs(document)
        .filter(|entity| {
            matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
                if definition.data.get("automatic_stairwell").and_then(serde_json::Value::as_bool) == Some(true))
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
    active_stairwells(document)
        .filter(|source| match source {
            Ok((_, stair)) => stair.to_level == Some(level),
            Err(_) => true,
        })
        .collect()
}

pub(crate) fn stairwell_evaluation_dependencies(
    document: &Document,
    id: EntityId,
) -> Result<Option<BTreeSet<EntityId>>, DocumentError> {
    let Some(slab) = document.get(id).filter(|entity| active_slab(entity)) else {
        return Ok(None);
    };
    let source = read_slab(document, id)?;
    if source.kind != SlabKind::Slab {
        return Ok(None);
    }
    let stairs = stairwells_for_level(document, source.level)?;
    if stairs.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        slab.references()
            .into_iter()
            .map(|link| link.target)
            .chain(stairs.into_iter().map(|(id, _)| id))
            .collect(),
    ))
}

/// Derived (stair, slab) edges used for transaction invalidation only.
pub(crate) fn stairwell_invalidation_edges(
    document: &Document,
) -> Result<Vec<(EntityId, EntityId)>, DocumentError> {
    let mut by_level = BTreeMap::<EntityId, Vec<EntityId>>::new();
    for source in active_stairwells(document) {
        let (stair_id, stair) = source?;
        if let Some(level) = stair.to_level {
            by_level.entry(level).or_default().push(stair_id);
        }
    }
    let mut edges = Vec::new();
    if by_level.is_empty() {
        return Ok(edges);
    }
    for entity in slabs(document).filter(|entity| active_slab(entity)) {
        let slab = read_slab(document, entity.id)?;
        if slab.kind == SlabKind::Slab
            && let Some(stairs) = by_level.get(&slab.level)
        {
            edges.extend(stairs.iter().map(|&stair| (stair, entity.id)));
        }
    }
    Ok(edges)
}

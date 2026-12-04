//! A stair owns its opening. Receiving slabs depend on that source without
//! persisting a second, potentially stale copy of the stair's footprint.
use super::{SLAB_TYPE, SlabKind, StairDefinition, read_slab, read_stair, stairs};
use crate::document::{Document, DocumentError, EntityData, EntityId};
use std::collections::BTreeSet;

/// Active stairwell sources whose destination is this exact floor level.
pub fn stairwells_for_level(
    document: &Document,
    level: EntityId,
) -> Result<Vec<(EntityId, StairDefinition)>, DocumentError> {
    let mut sources = Vec::new();
    for entity in stairs(document) {
        if !matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
            if definition.data.get("automatic_stairwell").and_then(serde_json::Value::as_bool) == Some(true))
        {
            continue;
        }
        let stair = read_stair(document, entity.id)?;
        if stair.to_level == Some(level) {
            sources.push((entity.id, stair));
        }
    }
    Ok(sources)
}

pub(crate) fn stairwell_evaluation_dependencies(
    document: &Document,
    id: EntityId,
) -> Result<Option<BTreeSet<EntityId>>, DocumentError> {
    let Some(slab) = document.get(id).filter(|entity| {
        matches!(&entity.data, EntityData::Feature { definition, suppressed: false, .. }
            if definition.type_id == SLAB_TYPE)
    }) else {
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

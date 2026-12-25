//! A focus is a view into the canonical hierarchy. Definitions, including
//! their walls, sketches and drawing sources, stay in the same Document.
use super::{LEVEL_KIND, SLAB_TYPE};
use crate::{
    document::{Document, Entity, EntityData, EntityId},
    drawings::{self, ViewKind, ViewSource},
};
use std::collections::{BTreeMap, BTreeSet};

pub fn is_submodel(entity: &Entity) -> bool {
    matches!(
        &entity.data,
        EntityData::Group {}
            | EntityData::Assembly { .. }
            | EntityData::Part { .. }
            | EntityData::Instance { .. }
    ) || matches!(&entity.data, EntityData::Extension { definition, .. } if definition.type_id == LEVEL_KIND)
}

/// Physical roots in document coordinates, or local coordinates for a reusable
/// definition. Dependencies are resolved by the compiler, never promoted to
/// extra top-level occurrences. Do not infer membership from names or UUID order.
pub fn submodel_roots(document: &Document, focus: EntityId) -> Result<Vec<EntityId>, String> {
    let source = document
        .get(focus)
        .filter(|e| is_submodel(e))
        .ok_or("Choose a group, level, assembly, instance or part")?;
    let mut pending = if matches!(source.data, EntityData::Extension { .. }) {
        level_sources(document, focus)?
    } else {
        vec![focus]
    };
    let mut visited = BTreeSet::new();
    let mut roots = vec![];
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        let entity = document.get(id).ok_or("Missing sub-model member")?;
        // A tree component is an Assembly with authored children. Its
        // physical instance list is evaluated through the assembly itself.
        if matches!(
            entity.data,
            EntityData::Group {} | EntityData::Assembly { .. }
        ) && let Some(children) = document.hierarchy().members.get(&id)
        {
            pending.extend(children.iter().rev().copied());
        }
        match &entity.data {
            EntityData::Part { features, .. } if !features.is_empty() => roots.push(id),
            EntityData::Assembly { instances } if !instances.is_empty() => roots.push(id),
            EntityData::Instance { .. } => roots.push(id),
            _ => {}
        }
    }
    if roots.is_empty() {
        return Err("This sub-model has no physical members".into());
    }
    Ok(roots)
}

// A level owns its architectural producers. Include furniture and reusable
// occurrences from a horizontal plan anchored by a slab on exactly one
// storey. A vertical view or cross-storey plan cannot expand an edit scope.
fn level_sources(document: &Document, level: EntityId) -> Result<Vec<EntityId>, String> {
    let mut roots = Vec::new();
    let mut slabs = BTreeMap::new();
    let levels: BTreeSet<_> = super::levels(document).map(|e| e.id).collect();
    for entity in document.entities() {
        let EntityData::Part { features, .. } = &entity.data else {
            continue;
        };
        for feature in features {
            let Some(EntityData::Feature {
                definition, inputs, ..
            }) = document.get(*feature).map(|e| &e.data)
            else {
                continue;
            };
            for link in inputs.iter().filter(|l| levels.contains(&l.target)) {
                if link.target == level {
                    roots.push(entity.id);
                }
                if definition.type_id == SLAB_TYPE {
                    slabs.insert(entity.id, link.target);
                }
            }
        }
    }
    let parents: BTreeMap<_, _> = document
        .hierarchy()
        .members
        .iter()
        .flat_map(|(&parent, children)| children.iter().map(move |&id| (id, parent)))
        .collect();
    for id in drawings::books(document) {
        for page in drawings::read(document, id)
            .map_err(|e| e.to_string())?
            .pages
        {
            for view in page.views {
                let ViewSource::Model { entities } = view.source else {
                    continue;
                };
                if !matches!(view.kind, ViewKind::Section { .. } | ViewKind::Projection)
                    || view.frame.u[2].abs() > 1e-8
                    || view.frame.v[2].abs() > 1e-8
                {
                    continue;
                }
                let mut deck = entities.iter().filter_map(|id| slabs.get(id));
                if deck.next() == Some(&level) && deck.all(|id| *id == level) {
                    if let Some(group) = plan_group(document, &parents, &slabs, level, &entities) {
                        roots.push(group);
                    } else {
                        roots.extend(entities);
                    }
                }
            }
        }
    }
    Ok(roots)
}

// A plan may omit services obscured by the slab or show stairs in a second
// projection. Use the smallest authored group containing the plan, provided
// that group has no slab on another storey. Never fall back to the file root.
fn plan_group(
    document: &Document,
    parents: &BTreeMap<EntityId, EntityId>,
    slabs: &BTreeMap<EntityId, EntityId>,
    level: EntityId,
    entities: &[EntityId],
) -> Option<EntityId> {
    if entities.len() < 2 {
        return None;
    }
    let contains = |ancestor, mut child| {
        for _ in 0..parents.len() {
            let Some(&next) = parents.get(&child) else {
                return false;
            };
            if next == ancestor {
                return true;
            }
            child = next;
        }
        false
    };
    let mut entry = entities[0];
    for _ in 0..parents.len() {
        let &parent = parents.get(&entry)?;
        if parent == document.id() {
            return None;
        }
        if matches!(document.get(parent)?.data, EntityData::Group {})
            && entities.iter().all(|&id| contains(parent, id))
        {
            return (!slabs
                .iter()
                .any(|(&id, &owner)| owner != level && contains(parent, id)))
            .then_some(parent);
        }
        entry = parent;
    }
    None
}

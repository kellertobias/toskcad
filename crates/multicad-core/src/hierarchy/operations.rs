use super::*;
use crate::{
    commands::{Actor, CommandError, ErrorCode, Prepared, Request, Session},
    document::{Entity, Mutation},
};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Create {
        kind: ContainerKind,
        name: String,
        parent: Option<EntityId>,
    },
    /// Rename a Part, component or group without changing its identity.
    Rename {
        id: EntityId,
        name: String,
    },
    Move {
        entries: Vec<EntityId>,
        parent: Option<EntityId>,
        before: Option<EntityId>,
    },
    /// Delete one entry. Refused, listing them, when other entries depend on it.
    Delete {
        id: EntityId,
    },
    /// Delete one entry together with every entry that depends on it.
    DeleteWithDependents {
        id: EntityId,
    },
    /// Delete the selected model entries in one transaction.
    DeleteSelection {
        entries: BTreeSet<EntityId>,
        with_dependents: bool,
    },
    SetVisible {
        id: EntityId,
        visible: bool,
    },
    SetActive {
        component: Option<EntityId>,
    },
    /// Explicitly migrate an unshared legacy instance list to ordered membership.
    NormalizeLegacy {
        component: EntityId,
    },
}
#[derive(Debug)]
pub struct HierarchyPrepared {
    pub prepared: Prepared,
    pub created: Option<EntityId>,
}
fn command_error(message: impl Into<String>) -> CommandError {
    CommandError {
        code: ErrorCode::InvalidRequest,
        message: message.into(),
        involved: vec![],
        parameter: None,
    }
}
fn destination(document: &Document, parent: Option<EntityId>) -> Result<EntityId, HierarchyError> {
    let parent = parent.unwrap_or(document.id());
    if parent != document.id()
        && !document
            .get(parent)
            .is_some_and(|entity| container_kind(&entity.data).is_some())
    {
        return Err(invalid("Destination must be a component, group or root"));
    }
    Ok(parent)
}
fn detach_legacy(document: &Document, ids: &BTreeSet<EntityId>) -> Vec<Mutation> {
    document
        .entities()
        .filter_map(|entity| {
            if let EntityData::Assembly { instances } = &entity.data {
                let retained: Vec<_> = instances
                    .iter()
                    .copied()
                    .filter(|id| !ids.contains(id))
                    .collect();
                if retained.len() != instances.len() {
                    let mut replacement = entity.clone();
                    replacement.data = EntityData::Assembly {
                        instances: retained,
                    };
                    return Some(Mutation::Replace(replacement));
                }
            }
            None
        })
        .collect()
}
fn move_members(
    document: &Document,
    state: &mut Hierarchy,
    entries: &[EntityId],
    parent: Option<EntityId>,
    before: Option<EntityId>,
) -> Result<Vec<Mutation>, HierarchyError> {
    let parent = destination(document, parent)?;
    let ids: BTreeSet<_> = entries.iter().copied().collect();
    if ids.is_empty() || ids.len() != entries.len() {
        return Err(invalid("Select one or more distinct model entries to move"));
    }
    for id in entries {
        if !document
            .get(*id)
            .is_some_and(|entity| is_model_entry(&entity.data))
        {
            return Err(invalid(format!("Unsupported model entry {id}")));
        }
    }
    if before.is_some_and(|id| ids.contains(&id)) {
        return Err(invalid(
            "The ordering anchor cannot be one of the moved entries",
        ));
    }
    // Preserve a selected subtree, rather than silently flattening descendants.
    let children = combined_children(document);
    for id in entries {
        let mut pending = children.get(id).cloned().unwrap_or_default();
        let mut seen = BTreeSet::new();
        while let Some(child) = pending.pop() {
            if !seen.insert(child) {
                continue;
            }
            if ids.contains(&child) {
                return Err(invalid("Move a container or its descendants, not both"));
            }
            pending.extend(children.get(&child).into_iter().flatten().copied());
        }
    }
    let root_order = if parent == document.id() {
        Some(Index::new(document)?.children(None)?)
    } else {
        None
    };
    for members in state.members.values_mut() {
        members.retain(|id| !ids.contains(id));
    }
    let target = state.members.entry(parent).or_default();
    if let Some(order) = root_order {
        let mut ordered = order.clone();
        ordered.retain(|id| !ids.contains(id));
        let offset = insertion_offset(&ordered, before)?;
        ordered.splice(offset..offset, entries.iter().copied());
        if ordered == order {
            // Unchanged visual order must leave implicit membership untouched.
            *state = document.hierarchy().clone();
            return Ok(vec![]);
        }
        // Root membership stores a prefix of the visible list. The remaining
        // implicit siblings retain their existing order after the prefix.
        let explicit = target.len().max(offset + entries.len());
        *target = ordered[..explicit].to_vec();
    } else {
        if before.is_some_and(|anchor| {
            matches!(document.get(parent).map(|entity| &entity.data), Some(EntityData::Assembly { instances }) if instances.contains(&anchor))
        }) {
            return Err(invalid(
                "Place this part after the assembly's existing instance members",
            ));
        }
        let offset = insertion_offset(target, before)?;
        target.splice(offset..offset, entries.iter().copied());
    }
    Ok(detach_legacy(document, &ids))
}

fn insertion_offset(
    members: &[EntityId],
    before: Option<EntityId>,
) -> Result<usize, HierarchyError> {
    match before {
        Some(anchor) => members
            .iter()
            .position(|id| *id == anchor)
            .ok_or_else(|| invalid("The ordering anchor must belong to the destination")),
        None => Ok(members.len()),
    }
}

/// Report why a model-tree entry cannot be deleted without its dependents.
/// The transaction runs the same checks again against its current revision
/// before removing any source.
pub fn deletion_available(session: &Session, id: EntityId) -> Result<(), String> {
    let plan = deletion_plan(session, id)?;
    if plan.dependents.is_empty() {
        Ok(())
    } else {
        Err(plan.refusal())
    }
}

/// Everything one Delete of `id` removes, with the dependents it must name.
/// Refused only for entries that cannot be deleted at all.
pub fn deletion_plan(session: &Session, id: EntityId) -> Result<DeletionPlan, String> {
    deletion_plan_for(session, &BTreeSet::from([id]))
}

/// Validate the entire selection before planning a single removal transaction.
pub fn deletion_plan_for(
    session: &Session,
    entries: &BTreeSet<EntityId>,
) -> Result<DeletionPlan, String> {
    let document = session.document();
    let index = Index::new(document).map_err(|error| error.to_string())?;
    for &id in entries {
        validate_deletion_target(document, &index, id)?;
    }
    let plan = closure(document, entries)?;
    let managed =
        crate::symbols::owned_entities_in_session(session).map_err(|error| error.to_string())?;
    if !managed.is_disjoint(&plan.removed) {
        return Err("This source is managed by a linked Library item or architecture type".into());
    }
    Ok(plan)
}

fn validate_deletion_target(
    document: &Document,
    index: &Index<'_>,
    id: EntityId,
) -> Result<(), String> {
    if id == document.id() {
        return Err("The document root cannot be deleted".into());
    }
    let entity = document.get(id).ok_or("The model entry no longer exists")?;
    let automatic_slab =
        |id| crate::model::read_slab(document, id).is_ok_and(|slab| !slab.room_walls.is_empty());
    if automatic_slab(id)
        || matches!(&entity.data, EntityData::Part { features, .. } if features.iter().copied().any(automatic_slab))
    {
        return Err(
            "Turn off Automatic floor slab on one of its boundary walls to remove this floor"
                .into(),
        );
    }
    let parent = index.parent(id).map_err(|error| error.to_string())?;
    match &entity.data {
        EntityData::Instance {
            placement_source, ..
        } => {
            if let Some(parent) = parent
                && matches!(document.get(parent).map(|entity| &entity.data), Some(EntityData::Assembly { instances }) if instances.contains(&id))
                && crate::model::reusable_assemblies(document)
                    .map_err(|error| error.to_string())?
                    .contains(&parent)
            {
                return Err("Edit the reusable assembly to remove this member instance".into());
            }
            let mut seen = BTreeSet::new();
            let mut driver = *placement_source;
            while let Some(source) = driver {
                let placement = crate::model::read_instance_placement(document, source).map_err(
                    |_| "This instance has managed placement. Use its owning tool to remove it",
                )?;
                if placement.owner != id || !seen.insert(source) {
                    return Err("This instance has an invalid or shared placement source".into());
                }
                driver = match placement.base {
                    crate::model::PlacementBase::Previous { driver } => Some(driver),
                    crate::model::PlacementBase::Literal { .. } => None,
                };
            }
        }
        EntityData::Assembly { .. }
        | EntityData::Group {}
        | EntityData::Part { .. }
        | EntityData::Sketch { .. }
        | EntityData::Plane { .. }
        | EntityData::Feature { .. } => {}
        data if crate::model::spatial::is_sketch(data)
            || crate::model::imports::raster::is_image(data) => {}
        _ => return Err("Delete is unavailable for this kind of model entry".into()),
    }
    Ok(())
}

/// Remove `removed` from the document, its hierarchy and the part histories
/// that keep their creating operation.
fn removal_edits(
    document: &Document,
    state: &mut Hierarchy,
    removed: &BTreeSet<EntityId>,
) -> Vec<Mutation> {
    let mut edits = detach_legacy(document, removed);
    for entity in document.entities() {
        if removed.contains(&entity.id) {
            continue;
        }
        if let EntityData::Part { features, .. } = &entity.data
            && features.iter().any(|id| removed.contains(id))
        {
            let mut replacement = entity.clone();
            if let EntityData::Part { features, .. } = &mut replacement.data {
                features.retain(|id| !removed.contains(id));
            }
            edits.push(Mutation::Replace(replacement));
        }
    }
    for id in removed {
        state.members.remove(id);
        state.hidden.remove(id);
    }
    for members in state.members.values_mut() {
        members.retain(|id| !removed.contains(id));
    }
    if state
        .active_component
        .is_some_and(|id| removed.contains(&id))
    {
        state.active_component = None;
    }
    edits.extend(removed.iter().copied().map(Mutation::Remove));
    edits
}

pub fn prepare(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    action: Action,
) -> Result<HierarchyPrepared, CommandError> {
    if expected_revision != session.revision() {
        return Err(CommandError {
            code: ErrorCode::StaleRevision,
            message: format!(
                "Stale revision {expected_revision}; current revision is {}",
                session.revision()
            ),
            involved: vec![],
            parameter: None,
        });
    }
    let document = session.document();
    let mut state = document.hierarchy().clone();
    let mut edits = vec![];
    let mut created = None;
    let label = match action {
        Action::Create { kind, name, parent } => {
            let parent =
                destination(document, parent).map_err(|error| command_error(error.to_string()))?;
            let entity = Entity::new(
                name,
                match kind {
                    ContainerKind::Component => EntityData::Assembly { instances: vec![] },
                    ContainerKind::Group => EntityData::Group {},
                },
            );
            let id = entity.id;
            created = Some(id);
            state.members.entry(id).or_default();
            state.members.entry(parent).or_default().push(id);
            edits.push(Mutation::Insert(entity));
            "Create model container"
        }
        Action::Rename { id, name } => {
            let mut entity = document
                .get(id)
                .ok_or_else(|| command_error("Unknown model container"))?
                .clone();
            let part = matches!(entity.data, EntityData::Part { .. });
            if container_kind(&entity.data).is_none() && !part {
                return Err(command_error("Rename a part, component or group"));
            }
            if name.trim().is_empty() {
                return Err(command_error("Enter a name; names cannot be empty"));
            }
            if name.len() > 1024 {
                return Err(command_error("Enter a name of at most 1024 bytes"));
            }
            // Only the display name changes: identity, references, features
            // and geometry stay with the same entity.
            entity.name = name;
            edits.push(Mutation::Replace(entity));
            if part {
                "Rename part"
            } else {
                "Rename model container"
            }
        }
        Action::Move {
            entries,
            parent,
            before,
        } => {
            edits.extend(
                move_members(document, &mut state, &entries, parent, before)
                    .map_err(|error| command_error(error.to_string()))?,
            );
            "Move model entries"
        }
        Action::Delete { id } => {
            let plan = deletion_plan(session, id).map_err(command_error)?;
            if !plan.dependents.is_empty() {
                let mut error = command_error(plan.refusal());
                error.involved = plan.dependents.iter().map(|d| d.id).collect();
                return Err(error);
            }
            edits.extend(removal_edits(document, &mut state, &plan.removed));
            "Delete model entry"
        }
        Action::DeleteWithDependents { id } => {
            let plan = deletion_plan(session, id).map_err(command_error)?;
            edits.extend(removal_edits(document, &mut state, &plan.removed));
            if plan.dependents.is_empty() {
                "Delete model entry"
            } else {
                "Delete model entry and dependents"
            }
        }
        Action::DeleteSelection {
            entries,
            with_dependents,
        } => {
            let plan = deletion_plan_for(session, &entries).map_err(command_error)?;
            if !with_dependents && !plan.dependents.is_empty() {
                let mut error = command_error(plan.refusal());
                error.involved = plan.dependents.iter().map(|d| d.id).collect();
                return Err(error);
            }
            edits.extend(removal_edits(document, &mut state, &plan.removed));
            if plan.dependents.is_empty() {
                "Delete selected model entries"
            } else {
                "Delete selected model entries and dependents"
            }
        }
        Action::SetVisible { id, visible } => {
            if id != document.id()
                && !document
                    .get(id)
                    .is_some_and(|entity| is_model_entry(&entity.data))
            {
                return Err(command_error("Unknown or unsupported model entry"));
            }
            if visible {
                state.hidden.remove(&id);
            } else {
                state.hidden.insert(id);
            }
            "Change model visibility"
        }
        Action::SetActive { component } => {
            if let Some(id) = component
                && !document
                    .get(id)
                    .is_some_and(|entity| matches!(entity.data, EntityData::Assembly { .. }))
            {
                return Err(command_error("Activate a component or the document root"));
            }
            state.active_component = component;
            "Activate modeling component"
        }
        Action::NormalizeLegacy { component } => {
            let entity = document
                .get(component)
                .ok_or_else(|| command_error("Unknown legacy component"))?;
            let EntityData::Assembly { instances } = &entity.data else {
                return Err(command_error("Normalize an Assembly component"));
            };
            let index = Index::new(document).map_err(|error| command_error(error.to_string()))?;
            for id in instances {
                if !document
                    .get(*id)
                    .is_some_and(|target| matches!(target.data, EntityData::Instance { .. }))
                {
                    return Err(command_error(
                        "Repair legacy instance references before normalization",
                    ));
                }
                index
                    .parent(*id)
                    .map_err(|error| command_error(error.to_string()))?;
            }
            let members = state.members.entry(component).or_default();
            // Existing legacy order is retained before already explicit members.
            let mut normalized = instances.clone();
            normalized.extend(members.iter().filter(|id| !instances.contains(id)).copied());
            *members = normalized;
            let mut replacement = entity.clone();
            replacement.data = EntityData::Assembly { instances: vec![] };
            edits.push(Mutation::Replace(replacement));
            "Normalize legacy component membership"
        }
    };
    if &state != document.hierarchy() {
        edits.push(Mutation::SetHierarchy(state));
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits,
    })?;
    Ok(HierarchyPrepared { prepared, created })
}
/// Attach every newly inserted model entry to the active component in the same
/// transaction. Global parameters/materials and existing linked sources stay put.
pub(crate) fn scope_insertions(
    document: &Document,
    edits: &mut Vec<Mutation>,
) -> Result<(), HierarchyError> {
    if edits
        .iter()
        .any(|edit| matches!(edit, Mutation::SetHierarchy(_)))
    {
        return Err(invalid(
            "Scoped insertion cannot also replace hierarchy state explicitly",
        ));
    }
    let Some(active) = document.hierarchy().active_component else {
        return Ok(());
    };
    let ids: Vec<_> = edits
        .iter()
        .filter_map(|edit| {
            if let Mutation::Insert(entity) = edit {
                is_model_entry(&entity.data).then_some(entity.id)
            } else {
                None
            }
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let mut state = document.hierarchy().clone();
    state.members.entry(active).or_default().extend(ids);
    edits.push(Mutation::SetHierarchy(state));
    Ok(())
}
/// Include affected containment subtrees in shared change notifications without
/// introducing organizational edges into the feature dependency DAG.
pub(crate) fn changed_entries(before: &Document, after: &Document) -> BTreeSet<EntityId> {
    if before.hierarchy() == after.hierarchy() {
        return BTreeSet::new();
    }
    let old = before.hierarchy();
    let new = after.hierarchy();
    let mut seeds = BTreeSet::new();
    for id in old.members.keys().chain(new.members.keys()) {
        if old.members.get(id) != new.members.get(id) {
            seeds.insert(*id);
            seeds.extend(old.members.get(id).into_iter().flatten());
            seeds.extend(new.members.get(id).into_iter().flatten());
        }
    }
    seeds.extend(old.hidden.symmetric_difference(&new.hidden));
    if old.hidden.contains(&before.id()) != new.hidden.contains(&after.id()) {
        seeds.extend(
            before
                .entities()
                .chain(after.entities())
                .filter(|entity| is_model_entry(&entity.data))
                .map(|entity| entity.id),
        );
    }
    if old.active_component != new.active_component {
        seeds.extend(old.active_component);
        seeds.extend(new.active_component);
    }
    let old_children = combined_children(before);
    let new_children = combined_children(after);
    let mut changed = seeds.clone();
    let mut pending: Vec<_> = seeds.into_iter().collect();
    while let Some(id) = pending.pop() {
        for child in old_children
            .get(&id)
            .into_iter()
            .flatten()
            .chain(new_children.get(&id).into_iter().flatten())
        {
            if changed.insert(*child) {
                pending.push(*child);
            }
        }
    }
    changed.retain(|id| before.get(*id).is_some() || after.get(*id).is_some());
    changed
}

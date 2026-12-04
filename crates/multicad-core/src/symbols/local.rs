use super::{SymbolDefinition, SymbolKind, source};
use crate::document::{Document, DocumentError, Entity, EntityData, EntityId, Link};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const PROJECT_LOCAL_TYPE: &str = "symbols.project_local";
pub const PROJECT_LOCAL_CAPABILITY: &str = "symbols.project_local.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectLocalSymbol {
    pub definition: EntityId,
    /// Retain the former stand-alone Part for existing producer dependencies.
    pub archived_part: Option<EntityId>,
}

impl ProjectLocalSymbol {
    fn inputs(&self) -> Vec<Link> {
        let mut inputs = vec![Link::new(self.definition, "definition")];
        if let Some(part) = self.archived_part {
            inputs.push(Link::new(part, "archived_part"));
        }
        inputs
    }

    pub(crate) fn entity(&self) -> Result<Entity, DocumentError> {
        Ok(Entity::new(
            "Project-local symbol source",
            EntityData::Extension {
                definition: source::encode(PROJECT_LOCAL_TYPE, self)?,
                inputs: self.inputs(),
            },
        ))
    }
}

pub(super) fn project_locals(
    document: &Document,
) -> Result<BTreeMap<EntityId, ProjectLocalSymbol>, DocumentError> {
    let mut locals = BTreeMap::new();
    let mut archived = BTreeSet::new();
    for entity in document.entities() {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            continue;
        };
        if definition.type_id != PROJECT_LOCAL_TYPE {
            continue;
        }
        let value: ProjectLocalSymbol = source::decode(definition, PROJECT_LOCAL_TYPE)?;
        if inputs != &value.inputs()
            || !matches!(document.get(value.definition).map(|e| &e.data), Some(EntityData::Extension { definition, .. }) if definition.type_id == super::DEFINITION_TYPE)
            || value.archived_part.is_some_and(|part| {
                !archived.insert(part)
                    || !matches!(
                        document.get(part).map(|e| &e.data),
                        Some(EntityData::Part { .. })
                    )
            })
        {
            return Err(source::invalid("Invalid project-local symbol ownership"));
        }
        if locals.insert(value.definition, value).is_some() {
            return Err(source::invalid(
                "A symbol has more than one project-local source record",
            ));
        }
    }
    Ok(locals)
}

pub(super) fn validate_project_locals(
    document: &Document,
    definitions: &[(EntityId, SymbolDefinition)],
) -> Result<(), DocumentError> {
    for (id, source) in project_locals(document)? {
        if !definitions.iter().any(|(definition, value)| {
            *definition == id
                && value.kind == SymbolKind::Dynamic
                && source.archived_part.is_none_or(|part| value.root == part)
                && matches!(
                    value.template.get(value.root).map(|e| &e.data),
                    Some(EntityData::Part { .. } | EntityData::Assembly { .. })
                )
        }) || super::project_source_of(document, id)?.is_some()
        {
            return Err(source::invalid(
                "Project-local symbols require an editable definition owned by this project",
            ));
        }
    }
    Ok(())
}

pub fn project_local(
    document: &Document,
    definition: EntityId,
) -> Result<Option<ProjectLocalSymbol>, DocumentError> {
    Ok(project_locals(document)?.remove(&definition))
}

pub fn is_project_local(document: &Document, definition: EntityId) -> Result<bool, DocumentError> {
    Ok(project_local(document, definition)?.is_some())
}

pub(crate) fn project_local_archived_parts(
    document: &Document,
) -> Result<impl Iterator<Item = EntityId>, DocumentError> {
    Ok(project_locals(document)?
        .into_values()
        .filter_map(|v| v.archived_part))
}

pub(super) fn archived_source_entities(
    document: &Document,
) -> Result<impl Iterator<Item = EntityId>, DocumentError> {
    Ok(project_local_archived_parts(document)?.flat_map(|part| {
        let features = match document.get(part).map(|e| &e.data) {
            Some(EntityData::Part { features, .. }) => features.as_slice(),
            _ => &[],
        };
        std::iter::once(part).chain(features.iter().copied())
    }))
}

//! Supporting Part histories cloned as inputs must not add free occurrences.
use crate::{
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link},
    model::source::invalid,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const COPY_DEPENDENCIES_TYPE: &str = "model.copy_dependencies";
pub const COPY_DEPENDENCIES_CAPABILITY: &str = "model.copy_dependencies.1";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CopyDependencies {
    output: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assembly: Option<EntityId>,
    parts: Vec<EntityId>,
}

impl CopyDependencies {
    fn inputs(&self) -> Vec<Link> {
        std::iter::once(Link::new(self.output, "copy"))
            .chain(self.assembly.map(|id| Link::new(id, "assembly")))
            .chain(
                self.parts
                    .iter()
                    .enumerate()
                    .map(|(index, id)| Link::new(*id, format!("source/{index}"))),
            )
            .collect()
    }
}

fn owns_assembly(document: &Document, occurrence: EntityId, assembly: EntityId) -> bool {
    let Some(EntityData::Instance { component, .. }) = document.get(occurrence).map(|e| &e.data)
    else {
        return false;
    };
    if !matches!(
        document.get(assembly).map(|e| &e.data),
        Some(EntityData::Assembly { .. })
    ) {
        return false;
    }
    *component == assembly
        || crate::symbols::read_instance(document, occurrence)
            .and_then(|instance| crate::symbols::read_definition(document, instance.definition))
            .is_ok_and(|definition| definition.root == assembly)
}

pub(super) fn record(
    output: EntityId,
    assembly: Option<EntityId>,
    parts: Vec<EntityId>,
) -> Result<Entity, DocumentError> {
    let source = CopyDependencies {
        output,
        assembly,
        parts,
    };
    Ok(Entity::new(
        "Independent copy source histories",
        EntityData::Extension {
            definition: Definition {
                type_id: COPY_DEPENDENCIES_TYPE.into(),
                schema_version: 1,
                data: serde_json::to_value(&source).map_err(|error| invalid(error.to_string()))?,
            },
            inputs: source.inputs(),
        },
    ))
}

fn records(document: &Document) -> Result<Vec<(EntityId, CopyDependencies)>, DocumentError> {
    let mut parts = BTreeSet::new();
    let mut copies = BTreeSet::new();
    let mut records = vec![];
    for entity in document.entities() {
        let EntityData::Extension { definition, inputs } = &entity.data else {
            continue;
        };
        if definition.type_id != COPY_DEPENDENCIES_TYPE {
            continue;
        }
        let source: CopyDependencies = serde_json::from_value(definition.data.clone())
            .map_err(|error| invalid(error.to_string()))?;
        if definition.schema_version != 1
            || inputs != &source.inputs()
            || source.parts.is_empty() && source.assembly.is_none()
            || !copies.insert(source.output)
            || !source.assembly.map_or_else(
                || {
                    matches!(
                        document.get(source.output).map(|e| &e.data),
                        Some(EntityData::Part { .. })
                    )
                },
                |assembly| owns_assembly(document, source.output, assembly),
            )
            || source.parts.iter().any(|part| {
                *part == source.output
                    || !parts.insert(*part)
                    || !matches!(
                        document.get(*part).map(|e| &e.data),
                        Some(EntityData::Part { .. })
                    )
            })
        {
            return Err(invalid("Invalid independent copy source histories"));
        }
        records.push((entity.id, source));
    }
    Ok(records)
}

pub(crate) fn detached_definition_parts(
    document: &Document,
) -> Result<BTreeSet<EntityId>, DocumentError> {
    Ok(records(document)?
        .into_iter()
        .flat_map(|(_, source)| source.parts)
        .collect())
}

pub(crate) fn detached_copy_ownership(
    document: &Document,
) -> Result<BTreeMap<EntityId, Vec<EntityId>>, DocumentError> {
    Ok(records(document)?
        .into_iter()
        .map(|(record, source)| {
            let owned = std::iter::once(record)
                .chain(source.assembly)
                .chain(source.parts)
                .collect();
            (source.output, owned)
        })
        .collect())
}

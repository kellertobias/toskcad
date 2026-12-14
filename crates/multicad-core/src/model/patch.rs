//! A free boundary is addressed by an authored surface and a semantic
//! border edge. The native evaluator follows its unique oriented loop.
use super::{Continuity, CreatedBody, ModelPrepared, imports::read_step_surface, source::invalid};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation},
};
use serde::{Deserialize, Serialize};

pub const PATCH_TYPE: &str = "model.patch";
pub const PATCH_CAPABILITY: &str = "model.patch.1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchDefinition {
    pub surface: EntityId,
    pub edge: String,
    pub continuity: Continuity,
    /// Absent for an inspectable open sheet. Only a closed shell can be a Part.
    pub body: Option<EntityId>,
}
impl PatchDefinition {
    fn check(&self, document: &Document) -> Result<(), DocumentError> {
        read_step_surface(document, self.surface)?;
        if self.edge.trim().is_empty()
            || self.edge.len() > 1024
            || self
                .body
                .is_some_and(|id| id.is_nil() || id == self.surface)
        {
            return Err(invalid("Choose an open boundary on a surface"));
        }
        Ok(())
    }
    fn inputs(&self) -> Vec<Link> {
        vec![Link::new(self.surface, "patch.boundary")]
    }
}
pub fn read_patch(document: &Document, id: EntityId) -> Result<PatchDefinition, DocumentError> {
    let (definition, inputs, solid) = match document.get(id).map(|e| &e.data) {
        Some(EntityData::Feature {
            definition, inputs, ..
        }) => (definition, inputs, true),
        Some(EntityData::Extension { definition, inputs }) => (definition, inputs, false),
        _ => return Err(invalid("Choose a patch")),
    };
    if definition.type_id != PATCH_TYPE || definition.schema_version != 1 {
        return Err(invalid("Unsupported patch definition"));
    }
    let patch: PatchDefinition =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    patch.check(document)?;
    if patch.body.is_some()!=solid || *inputs!=patch.inputs() || patch.body.is_some_and(|b|!matches!(document.get(b).map(|e|&e.data),Some(EntityData::Part{features,..}) if features.first()==Some(&id))){
        return Err(invalid("Patch output or boundary source changed"));
    }
    Ok(patch)
}

pub fn prepare_patch(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    patch: &PatchDefinition,
) -> Result<ModelPrepared, CommandError> {
    super::common::revision(session, expected_revision)?;
    patch.check(session.document())?;
    let definition = Definition {
        type_id: PATCH_TYPE.into(),
        schema_version: 1,
        data: serde_json::to_value(patch).map_err(|e| invalid(e.to_string()))?,
    };
    let inputs = patch.inputs();
    let mut edits = vec![];
    let mut outputs = vec![];
    let data = if let Some(body) = patch.body {
        let mut part = Entity::new(
            "Joined patch",
            EntityData::Part {
                features: vec![id],
                material: None,
                tags: Default::default(),
            },
        );
        part.id = body;
        edits.push(Mutation::Insert(part));
        outputs.push(CreatedBody { feature: id, body });
        EntityData::Feature {
            definition,
            inputs,
            suppressed: false,
        }
    } else {
        EntityData::Extension { definition, inputs }
    };
    let mut patch = Entity::new("Patch", data);
    patch.id = id;
    edits.insert(0, Mutation::Insert(patch));
    let prepared = session.prepare_scoped(Request {
        actor,
        expected_revision,
        label: "Patch surface".into(),
        edits,
    })?;
    Ok(ModelPrepared { prepared, outputs })
}

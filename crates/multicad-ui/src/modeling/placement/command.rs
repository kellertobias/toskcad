use multicad_core::{
    commands::{Actor, Session},
    document::{Document, EntityData, EntityId},
    model::imports::{MeshReference, mesh_file::MeshUnit},
    model::{self, ModelPrepared, ModelingCopyMode, NumericTransform, PlacementBatchRequest},
};
use std::sync::Arc;
/// Local form intent. Canonical source is authored through the shared core API.
#[derive(Clone, Debug)]
pub enum PlacementCommand {
    Batch(PlacementBatchRequest),
    Paste {
        source: Document,
        parts: Arc<[model::PastedModelPart]>,
    },
    Mesh {
        id: EntityId,
        name: String,
        reference: Arc<MeshReference>,
        unit: MeshUnit,
        parameters: NumericTransform,
    },
    Reshape {
        request: Box<model::ReshapeRequest>,
        editing: bool,
    },
    EditPart {
        feature: EntityId,
        parameters: NumericTransform,
    },
    EditInstance {
        driver: EntityId,
        instance: EntityId,
        parameters: NumericTransform,
    },
}
impl PlacementCommand {
    pub(crate) fn edit_id(&self) -> Option<EntityId> {
        match self {
            Self::Reshape { request, editing } => editing.then_some(request.feature),
            Self::EditPart { feature, .. } => Some(*feature),
            Self::EditInstance { driver, .. } => Some(*driver),
            _ => None,
        }
    }

    pub(super) fn is_copy(&self) -> bool {
        matches!(self, Self::Paste { .. })
            || matches!(self, Self::Batch(batch) if !batch.copies.is_empty() || !batch.model_copies.is_empty())
    }
    pub(super) fn set_copy_mode(&mut self, mode: ModelingCopyMode) {
        if let Self::Batch(batch) = self {
            for target in &mut batch.model_copies {
                target.mode = mode;
            }
        }
    }
    pub(crate) fn with_parameters(&self, parameters: NumericTransform) -> Self {
        let mut result = self.clone();
        match &mut result {
            Self::Paste { .. } => {}
            Self::Batch(batch) => {
                for target in &mut batch.transforms {
                    target.parameters = parameters.clone();
                }
                for target in &mut batch.instances {
                    target.parameters = parameters.clone();
                }
                for target in &mut batch.copies {
                    target.parameters = parameters.clone();
                }
                for target in &mut batch.model_copies {
                    target.parameters = parameters.clone();
                }
                for target in &mut batch.surfaces {
                    target.parameters = parameters.clone();
                }
                for target in &mut batch.meshes {
                    target.parameters = parameters.clone();
                }
            }
            Self::Reshape { request, .. } => request.displacement = parameters.translation,
            Self::Mesh {
                parameters: target, ..
            } => *target = parameters,
            Self::EditPart {
                parameters: target, ..
            }
            | Self::EditInstance {
                parameters: target, ..
            } => *target = parameters,
        }
        result
    }
    pub(crate) fn prepare(&self, session: &Session, actor: Actor) -> Result<ModelPrepared, String> {
        let revision = session.revision();
        match self {
            Self::Paste { source, parts } => {
                model::prepare_pasted_model_parts(session, revision, actor, source, parts)
            }
            Self::Batch(request) => {
                model::prepare_placement_batch(session, revision, actor, request).map(|result| {
                    ModelPrepared {
                        prepared: result.prepared,
                        outputs: result.outputs,
                    }
                })
            }
            Self::Mesh {
                id,
                name,
                reference,
                unit,
                parameters,
            } => {
                let mut reference = reference.as_ref().clone();
                reference.source_unit = *unit;
                reference.placement = vec![parameters.clone()];
                model::imports::prepare_mesh_reference(
                    session,
                    revision,
                    actor,
                    *id,
                    name.clone(),
                    &reference,
                )
            }
            Self::Reshape {
                request,
                editing: false,
            } => model::prepare_reshape(session, revision, actor, request),
            Self::Reshape {
                request,
                editing: true,
            } => model::prepare_reshape_edit(session, revision, actor, request),
            Self::EditPart {
                feature,
                parameters,
            } => model::prepare_transform_edit(session, revision, actor, *feature, parameters),
            Self::EditInstance {
                driver,
                instance,
                parameters,
            } => {
                let source = model::read_instance_placement(session.document(), *driver)
                    .map_err(|e| e.to_string())?;
                if source.owner != *instance {
                    return Err("Placement driver belongs to another Instance".into());
                }
                model::prepare_instance_placement_edit(
                    session, revision, actor, *driver, parameters,
                )
                .map(|result| ModelPrepared {
                    prepared: result.prepared,
                    outputs: vec![],
                })
            }
        }
        .map_err(|e| e.to_string())
    }
    pub(crate) fn instances(&self, document: &Document) -> Vec<EntityId> {
        match self {
            Self::Batch(batch) => batch
                .instances
                .iter()
                .map(|r| r.instance)
                .chain(batch.instance_alignments.iter().map(|r| r.instance))
                .chain(batch.copies.iter().map(|r| r.instance))
                .chain(batch.model_copies.iter().filter_map(|copy| {
                    let output = document.get(copy.output)?;
                    matches!(output.data, EntityData::Instance { .. }).then_some(output.id)
                }))
                .chain(batch.meshes.iter().map(|r| r.reference))
                .collect(),
            Self::Mesh { id, .. } => vec![*id],
            Self::Paste { parts, .. } => parts
                .iter()
                .filter_map(|part| {
                    let id = part.request.output;
                    matches!(document.get(id)?.data, EntityData::Instance { .. }).then_some(id)
                })
                .collect(),
            Self::EditInstance { instance, .. } => vec![*instance],
            _ => vec![],
        }
    }
    pub(crate) fn editable(document: &Document, id: EntityId) -> bool {
        model::read_transform(document, id).is_ok()
            || model::read_instance_placement(document, id).is_ok()
            || model::ReshapeRequest::existing(document, id).is_ok()
    }
}

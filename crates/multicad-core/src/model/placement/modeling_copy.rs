//! Move / Copy creates editable Parts or explicitly shared symbol occurrences.
use super::{
    InstanceCopyRequest, InstanceCopySource, InstancePlacementDefinition, PlacementBase,
    prepare::driver_entity, prepare_instance_copies,
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Document, Entity, EntityData, EntityId, Mutation, Placement},
    hierarchy,
    model::{
        self, BodyInput, CreatedBody, ModelPrepared, NumericTransform, RigidPose, TransformRequest,
        boolean::available,
        common::{error, revision},
    },
    symbols::{self, SymbolDefinition, SymbolValue},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelingCopyMode {
    #[default]
    Independent,
    Linked,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelingCopyRequest {
    pub source: InstanceCopySource,
    #[serde(default)]
    pub mode: ModelingCopyMode,
    /// The new Part or occurrence, chosen before preview.
    pub output: EntityId,
    /// A Part-placement feature or an Instance-placement driver.
    pub feature: EntityId,
    pub name: String,
    pub parameters: NumericTransform,
}

impl ModelingCopyRequest {
    pub fn new(source: InstanceCopySource, parameters: NumericTransform) -> Self {
        Self {
            source,
            mode: ModelingCopyMode::Independent,
            output: EntityId::new(),
            feature: EntityId::new(),
            name: "Placed copy".into(),
            parameters,
        }
    }
}

pub(super) struct ModelingCopyPrepared {
    pub document: Document,
    pub output: Option<CreatedBody>,
    pub instance: Option<EntityId>,
}

pub(super) fn prepare_modeling_copy(
    session: &Session,
    actor: Actor,
    request: &ModelingCopyRequest,
) -> Result<ModelingCopyPrepared, CommandError> {
    let document = session.document();
    check_copy_request(session, request)?;
    match request.mode {
        ModelingCopyMode::Independent => {
            let input = detached_input(session, &request.source, None)?;
            let parent = copy_parent(document, input.selected)?;
            independent(session, actor, request, input, parent)
        }
        ModelingCopyMode::Linked => Ok(ModelingCopyPrepared {
            document: linked(session, actor, request)?,
            output: None,
            instance: Some(request.output),
        }),
    }
}

fn check_copy_request(
    session: &Session,
    request: &ModelingCopyRequest,
) -> Result<(), CommandError> {
    let document = session.document();
    if request.output == request.feature
        || [request.output, request.feature]
            .into_iter()
            .any(|id| id.is_nil() || id == document.id() || document.get(id).is_some())
    {
        return Err(error(
            "Copy output and placement identities must be new and distinct",
        ));
    }
    if request.name.trim().is_empty() || request.name.len() > 1000 {
        return Err(error("Copy name must contain 1–1000 bytes"));
    }
    request.parameters.resolve(session.parameters())?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct PastedModelPart {
    pub request: ModelingCopyRequest,
    pub occurrence_pose: Option<RigidPose>,
}

/// Paste the source as it was at Copy time. Occurrence poses come from that
/// same native scene, including placements resolved from topology.
pub fn prepare_pasted_model_parts(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    source: &Document,
    copies: &[PastedModelPart],
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    if !(1..=model::MAX_TRANSFORM_TARGETS).contains(&copies.len()) {
        return Err(error("Choose 1–128 native Parts or Instances to copy"));
    }
    let captured = Session::new(source.clone())?;
    let original = session.document();
    let mut candidate = original.clone();
    let mut outputs = Vec::new();
    for PastedModelPart {
        request,
        occurrence_pose,
    } in copies
    {
        if request.mode != ModelingCopyMode::Independent
            || request.parameters != NumericTransform::default()
        {
            return Err(error(
                "Pasting uses independent copies at the captured positions",
            ));
        }
        let input = detached_input(&captured, &request.source, *occurrence_pose)?;
        let parent = if source.id() == original.id() {
            copy_parent(source, input.selected)?.filter(|id| original.get(*id).is_some())
        } else {
            original.hierarchy().active_component
        };
        let stage = Session::new(candidate)?;
        check_copy_request(&stage, request)?;
        let copied = independent(&stage, actor.clone(), request, input, parent)?;
        candidate = copied.document;
        outputs.extend(copied.output);
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: "Paste parts".into(),
        edits: model::extrude_boolean::delta(original, &candidate)?,
    })?;
    if prepared.document() != &candidate {
        return Err(error("Pasting changed the derived source candidate"));
    }
    Ok(ModelPrepared { prepared, outputs })
}

fn copy_parent(document: &Document, selected: EntityId) -> Result<Option<EntityId>, CommandError> {
    hierarchy::Index::new(document)
        .and_then(|index| index.parent(selected))
        .map_err(|why| error(why.to_string()))
}

struct DetachedInput {
    definition: SymbolDefinition,
    overrides: BTreeMap<EntityId, SymbolValue>,
    root: DetachedRoot,
    pose: RigidPose,
    selected: EntityId,
}

enum DetachedRoot {
    Part(EntityId),
    Assembly,
}

fn editable_root(document: &Document, root: EntityId) -> Result<DetachedRoot, CommandError> {
    match document.get(root).map(|e| &e.data) {
        Some(EntityData::Part { features, .. }) => features
            .iter()
            .rev()
            .find(|id| {
                matches!(
                    document.get(**id).map(|e| &e.data),
                    Some(EntityData::Feature {
                        suppressed: false,
                        ..
                    })
                )
            })
            .map(|&head| DetachedRoot::Part(head))
            .ok_or_else(|| error("An independent copy requires a current Part producer")),
        Some(EntityData::Assembly { .. }) => Ok(DetachedRoot::Assembly),
        _ => Err(error(
            "This symbol uses a construction path. Copy an editable Part or Assembly instead.",
        )),
    }
}

fn detached_input(
    session: &Session,
    source: &InstanceCopySource,
    captured_pose: Option<RigidPose>,
) -> Result<DetachedInput, CommandError> {
    let document = session.document();
    match source {
        InstanceCopySource::Part { source } => {
            available(document, source, true)?;
            Ok(DetachedInput {
                definition: symbols::capture_copy_source(document, source.body)?,
                overrides: BTreeMap::new(),
                root: DetachedRoot::Part(source.producer),
                pose: RigidPose::default(),
                selected: source.body,
            })
        }
        InstanceCopySource::Instance { instance } => {
            let Some(EntityData::Instance { component, .. }) =
                document.get(*instance).map(|e| &e.data)
            else {
                return Err(error("Choose an existing Instance to copy"));
            };
            let (definition, overrides) =
                if let Ok(value) = symbols::read_instance(document, *instance) {
                    (
                        symbols::read_definition(document, value.definition)?,
                        value.overrides,
                    )
                } else {
                    (
                        symbols::capture_copy_source(document, *component)?,
                        BTreeMap::new(),
                    )
                };
            let root = editable_root(&definition.template, definition.root)?;
            let pose = match captured_pose {
                Some(pose) => {
                    pose.validate()?;
                    pose
                }
                None => model::resolve_instance_pose_with_snapshots(
                    document,
                    *instance,
                    session.parameters(),
                    session.revision(),
                    &BTreeMap::new(),
                ).map_err(|error_value| error(format!("Cannot copy the current position of this relationship-driven instance: {error_value}")))?,
            };
            Ok(DetachedInput {
                definition,
                overrides,
                root,
                pose,
                selected: *instance,
            })
        }
    }
}

fn independent(
    session: &Session,
    actor: Actor,
    request: &ModelingCopyRequest,
    input: DetachedInput,
    parent: Option<EntityId>,
) -> Result<ModelingCopyPrepared, CommandError> {
    let root = match input.root {
        DetachedRoot::Part(_) => request.output,
        DetachedRoot::Assembly => EntityId::new(),
    };
    let detached = symbols::detached_copy_source(&input.definition, root, &input.overrides)?;
    let mut entities = detached.entities;
    entities
        .get_mut(&root)
        .expect("mapped copy root")
        .name
        .clone_from(&request.name);
    let original = session.document();
    let mut hierarchy = original.hierarchy().clone();
    if let Some(parent) = parent {
        hierarchy
            .members
            .entry(parent)
            .or_default()
            .push(request.output);
    }
    let dependencies = entities
        .values()
        .filter(|entity| entity.id != root && matches!(entity.data, EntityData::Part { .. }))
        .map(|entity| entity.id)
        .collect::<Vec<_>>();
    let mut edits = entities
        .into_values()
        .map(Mutation::Insert)
        .collect::<Vec<_>>();
    edits.push(Mutation::SetHierarchy(hierarchy));
    if root != request.output || !dependencies.is_empty() {
        edits.push(Mutation::Insert(super::copy_dependencies::record(
            request.output,
            (root != request.output).then_some(root),
            dependencies,
        )?));
    }
    let DetachedRoot::Part(head) = input.root else {
        let mut instance = Entity::new(
            &request.name,
            EntityData::Instance {
                component: root,
                placement: Placement::default(),
                placement_source: Some(request.feature),
            },
        );
        instance.id = request.output;
        edits.push(Mutation::Insert(instance));
        edits.push(Mutation::Insert(driver_entity(
            request.feature,
            &InstancePlacementDefinition {
                owner: request.output,
                base: PlacementBase::Literal { pose: input.pose },
                parameters: request.parameters.clone(),
            },
        )?));
        return Ok(ModelingCopyPrepared {
            document: original.edited(&edits)?,
            output: None,
            instance: Some(request.output),
        });
    };
    let mut document = original.edited(&edits)?;
    let mut producer = detached.ids[&head];
    if input.pose != RigidPose::default() {
        let stage = Session::new(document)?;
        let pose = TransformRequest::new(
            BodyInput {
                body: request.output,
                producer,
            },
            model::numeric_transform(input.pose)?,
        );
        let placed = model::prepare_transform(&stage, stage.revision(), actor.clone(), &pose)?;
        producer = pose.feature;
        document = placed.prepared.document().clone();
    }
    let stage = Session::new(document)?;
    let result = model::prepare_transform(
        &stage,
        stage.revision(),
        actor,
        &TransformRequest {
            feature: request.feature,
            name: "Move / rotate copy".into(),
            input: BodyInput {
                body: request.output,
                producer,
            },
            parameters: request.parameters.clone(),
        },
    )?;
    Ok(ModelingCopyPrepared {
        document: result.prepared.document().clone(),
        output: result.outputs.into_iter().next(),
        instance: None,
    })
}

fn promote(
    session: &Session,
    actor: &Actor,
    selected: EntityId,
    root: EntityId,
    archived_part: Option<EntityId>,
) -> Result<(Session, EntityId), CommandError> {
    let document = session.document();
    let original = document.get(selected).expect("checked source");
    let definition = symbols::capture_copy_source(document, root)?;
    if let Some(part) = archived_part {
        check_archive(document, part, &definition)?;
    }
    let definition_id = EntityId::new();
    let authored = symbols::prepare_import_at(
        session,
        session.revision(),
        actor.clone(),
        &definition,
        definition_id,
    )?;
    let stage = Session::new(authored.prepared.document().clone())?;
    let mut place = symbols::SymbolPlaceRequest::from_definition(
        definition_id,
        &definition,
        &original.name,
        BTreeMap::new(),
        Placement::default(),
    )?;
    let placed = if archived_part.is_some() {
        let index = hierarchy::Index::new(document).map_err(|e| error(e.to_string()))?;
        let parent = index.parent(selected).map_err(|e| error(e.to_string()))?;
        symbols::prepare_place_in(&stage, stage.revision(), actor.clone(), &place, parent)?
    } else {
        place.instance = selected;
        symbols::prepare_local_place_existing(&stage, actor.clone(), &place)?
    };
    let stage = Session::new(placed.prepared.document().clone())?;
    let marked = stage.prepare(Request {
        expected_revision: stage.revision(),
        actor: actor.clone(),
        label: "Use a project-local symbol".into(),
        edits: vec![Mutation::Insert(
            symbols::ProjectLocalSymbol {
                definition: definition_id,
                archived_part,
            }
            .entity()?,
        )],
    })?;
    Ok((Session::new(marked.document().clone())?, place.instance))
}

fn check_archive(
    document: &Document,
    part: EntityId,
    definition: &SymbolDefinition,
) -> Result<(), CommandError> {
    let EntityData::Part { features, .. } = &document.get(part).expect("checked Part").data else {
        unreachable!()
    };
    let replaced = BTreeSet::from_iter(std::iter::once(part).chain(features.iter().copied()));
    let copy_ownership = super::detached_copy_ownership(document)?;
    // The pinned template owns its copies of captured inputs. Other geometry
    // would still read the old Part and diverge from the visible occurrence.
    // Keep an explicit refusal until those external bindings can be migrated.
    if let Some(dependent) = document.entities().find(|entity| {
        definition.template.get(entity.id).is_none()
            && !copy_ownership
                .get(&part)
                .is_some_and(|sources| sources.contains(&entity.id))
            && entity
                .references()
                .iter()
                .any(|link| replaced.contains(&link.target))
    }) {
        return Err(error(format!(
            "{} still uses this Part or its features. Use an independent copy to retain that relationship.",
            dependent.name
        )));
    }
    Ok(())
}

fn linked(
    session: &Session,
    actor: Actor,
    request: &ModelingCopyRequest,
) -> Result<Document, CommandError> {
    let document = session.document();
    let (promoted, source) = match &request.source {
        InstanceCopySource::Part { source } => {
            available(document, source, true)?;
            if symbols::project_local_archived_parts(document)?.any(|part| part == source.body) {
                return Err(error(
                    "Choose the symbol occurrence instead of its archived source Part",
                ));
            }
            let (stage, source) =
                promote(session, &actor, source.body, source.body, Some(source.body))?;
            (Some(stage), source)
        }
        InstanceCopySource::Instance { instance }
            if symbols::read_instance(document, *instance).is_ok() =>
        {
            (None, *instance)
        }
        InstanceCopySource::Instance { instance } => {
            let Some(EntityData::Instance { component, .. }) =
                document.get(*instance).map(|e| &e.data)
            else {
                return Err(error("Choose an existing Instance to copy"));
            };
            let (stage, source) = promote(session, &actor, *instance, *component, None)?;
            (Some(stage), source)
        }
    };
    let stage = promoted.as_ref().unwrap_or(session);
    let result = prepare_instance_copies(
        stage,
        stage.revision(),
        actor,
        &[InstanceCopyRequest {
            source: InstanceCopySource::Instance { instance: source },
            instance: request.output,
            driver: request.feature,
            name: request.name.clone(),
            parameters: request.parameters.clone(),
        }],
    )?;
    Ok(result.prepared.document().clone())
}

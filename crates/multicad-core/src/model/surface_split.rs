//! Cut one solid with a surface body (CAD-366). A dedicated typed feature,
//! not a Boolean: the cutter is an `import.step_surface` reference body
//! with no volume, used as it is. Each kept side is its own feature and
//! Part with a persistent identity; the target is consumed and the surface
//! stays available for reuse. A native service must evaluate every kept
//! side before the transaction can be applied.
use super::{
    BodyInput, BodyOutput, CreatedBody, ModelPrepared,
    boolean::available,
    common::{error, revision},
    imports::read_step_surface,
    source::invalid,
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation},
    hierarchy,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const SURFACE_SPLIT_TYPE: &str = "model.surface_split";
pub const SURFACE_SPLIT_SCHEMA: u32 = 1;
pub const SURFACE_SPLIT_CAPABILITY: &str = "model.surface_split.1";

/// A side of the cutting surface. Front is where its face normal points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceSide {
    Front,
    Back,
}

impl SurfaceSide {
    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "Front",
            Self::Back => "Back",
        }
    }
}

/// Which sides of the cut remain as solids.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SurfaceSplitKeep {
    #[default]
    Both,
    Front,
    Back,
}

impl SurfaceSplitKeep {
    pub fn sides(self) -> &'static [SurfaceSide] {
        match self {
            Self::Both => &[SurfaceSide::Front, SurfaceSide::Back],
            Self::Front => &[SurfaceSide::Front],
            Self::Back => &[SurfaceSide::Back],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Both => "Both sides",
            Self::Front => "Front side",
            Self::Back => "Back side",
        }
    }
}

/// One kept side of a surface cut.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSplitDefinition {
    pub output: BodyOutput,
    pub target: BodyInput,
    /// The `import.step_surface` reference body used as the cutter.
    pub cutter: EntityId,
    pub side: SurfaceSide,
    /// The sides the cut keeps; the target's other side is discarded.
    pub keep: SurfaceSplitKeep,
}

impl SurfaceSplitDefinition {
    pub fn validate(&self) -> Result<(), DocumentError> {
        let ids = [
            self.output.body,
            self.target.body,
            self.target.producer,
            self.cutter,
        ];
        if ids.iter().any(EntityId::is_nil)
            || ids.into_iter().collect::<BTreeSet<_>>().len() != ids.len()
        {
            return Err(invalid(
                "Surface cut output, target and cutter need distinct non-nil identities",
            ));
        }
        if !self.keep.sides().contains(&self.side) {
            return Err(invalid("A surface cut side must be one of its kept sides"));
        }
        Ok(())
    }

    pub fn inputs(&self) -> Result<Vec<Link>, DocumentError> {
        self.validate()?;
        Ok(vec![
            Link::new(
                self.target.producer,
                format!("target/{}/producer", self.target.body),
            ),
            Link::new(self.cutter, "cutter"),
        ])
    }

    pub fn definition(&self) -> Result<Definition, DocumentError> {
        self.validate()?;
        Ok(Definition {
            type_id: SURFACE_SPLIT_TYPE.into(),
            schema_version: SURFACE_SPLIT_SCHEMA,
            data: serde_json::to_value(self).map_err(|e| invalid(e.to_string()))?,
        })
    }

    pub fn from_definition(definition: &Definition) -> Result<Self, DocumentError> {
        if definition.type_id != SURFACE_SPLIT_TYPE
            || definition.schema_version != SURFACE_SPLIT_SCHEMA
        {
            return Err(invalid("Unsupported surface cut provider/version"));
        }
        let source: Self =
            serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
        source.validate()?;
        Ok(source)
    }

    /// The target is consumed; the cutting surface is not.
    pub fn consumed_inputs(&self) -> Vec<BodyInput> {
        vec![self.target.clone()]
    }
}

/// Read a surface cut and check its links, target and cutter. A cutter
/// that is gone or is not a surface body needs explicit repair.
pub fn read_surface_split(
    document: &Document,
    feature: EntityId,
) -> Result<SurfaceSplitDefinition, DocumentError> {
    let Some(EntityData::Feature {
        definition, inputs, ..
    }) = document.get(feature).map(|e| &e.data)
    else {
        return Err(invalid("Choose a surface cut feature"));
    };
    let source = SurfaceSplitDefinition::from_definition(definition)?;
    let expected = source.inputs()?;
    if inputs.len() != expected.len() || expected.iter().any(|link| !inputs.contains(link)) {
        return Err(invalid(
            "Surface cut source and canonical input links disagree",
        ));
    }
    if let Some(entity) = document.get(source.target.body) {
        let EntityData::Part { features, .. } = &entity.data else {
            return Err(invalid("A surface cut target must identify a Part"));
        };
        if !features.contains(&source.target.producer) {
            return Err(invalid(
                "A surface cut producer must belong to its target's history",
            ));
        }
    }
    if document
        .get(source.target.producer)
        .is_some_and(|e| !matches!(e.data, EntityData::Feature { .. }))
    {
        return Err(invalid(
            "A surface cut target must identify a Feature producer",
        ));
    }
    read_step_surface(document, source.cutter).map_err(|cause| {
        invalid(format!(
            "The surface cut's cutting surface needs repair: {cause}. Choose a replacement surface"
        ))
    })?;
    if let Some(entity) = document.get(source.output.body) {
        let EntityData::Part { features, .. } = &entity.data else {
            return Err(invalid("A surface cut output must identify a Part"));
        };
        if !features.contains(&feature) {
            return Err(invalid(
                "A surface cut output Part must contain its producing feature",
            ));
        }
    }
    Ok(source)
}

/// The persistent identity of one kept side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSplitOutput {
    pub feature: EntityId,
    pub body: EntityId,
    pub name: String,
    pub side: SurfaceSide,
}

impl SurfaceSplitOutput {
    /// A fresh identity for `side`, named after it.
    pub fn new(side: SurfaceSide, name: impl Into<String>) -> Self {
        Self {
            feature: EntityId::new(),
            body: EntityId::new(),
            name: name.into(),
            side,
        }
    }
}

/// One transactional surface cut of one target.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSplitRequest {
    pub target: BodyInput,
    pub cutter: EntityId,
    pub keep: SurfaceSplitKeep,
    /// One output per kept side, in any order.
    pub outputs: Vec<SurfaceSplitOutput>,
}

impl SurfaceSplitRequest {
    /// Allocate identities once per tool session. Side identity follows the
    /// surface's normal, never fragment order, volume or position.
    pub fn new(target: BodyInput, cutter: EntityId, keep: SurfaceSplitKeep) -> Self {
        Self {
            target,
            cutter,
            keep,
            outputs: keep
                .sides()
                .iter()
                .map(|&side| {
                    SurfaceSplitOutput::new(
                        side,
                        match side {
                            SurfaceSide::Front => "Surface cut front",
                            SurfaceSide::Back => "Surface cut back",
                        },
                    )
                })
                .collect(),
        }
    }
}

/// Source-only, atomic creation of every kept side. A native preview must
/// additionally prove the cut before Apply.
pub fn prepare_surface_split(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &SurfaceSplitRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let sides: BTreeSet<_> = request.outputs.iter().map(|o| o.side).collect();
    if request.outputs.len() != sides.len()
        || sides != request.keep.sides().iter().copied().collect()
    {
        return Err(error(
            "A surface cut needs exactly one output for each kept side",
        ));
    }
    read_step_surface(document, request.cutter).map_err(|cause| {
        error(format!(
            "Choose an existing surface body as the cutter: {cause}"
        ))
    })?;
    available(document, &request.target, true)?;
    let target = document.get(request.target.body).expect("validated target");
    let index = hierarchy::Index::new(document).map_err(|e| error(e.to_string()))?;
    let parent = index
        .parent(request.target.body)
        .map_err(|e| error(e.to_string()))?;
    let mut hierarchy = document.hierarchy().clone();
    let mut ids = BTreeSet::new();
    let mut edits = vec![];
    let mut outputs = vec![];
    for output in &request.outputs {
        for id in [output.feature, output.body] {
            if id.is_nil() || id == document.id() || document.get(id).is_some() || !ids.insert(id) {
                return Err(error(
                    "Surface cut outputs require new, distinct non-nil identities",
                ));
            }
        }
        if output.name.trim().is_empty() || output.name.len() > 1000 {
            return Err(error("A surface cut output name must contain 1–1000 bytes"));
        }
        let source = SurfaceSplitDefinition {
            output: BodyOutput { body: output.body },
            target: request.target.clone(),
            cutter: request.cutter,
            side: output.side,
            keep: request.keep,
        };
        let mut feature = Entity::new(
            &output.name,
            EntityData::Feature {
                definition: source.definition()?,
                inputs: source.inputs()?,
                suppressed: false,
            },
        );
        feature.id = output.feature;
        let mut part = target.clone();
        part.id = output.body;
        part.name = output.name.clone();
        let EntityData::Part { features, .. } = &mut part.data else {
            unreachable!("available target is a Part")
        };
        *features = vec![output.feature];
        edits.extend([Mutation::Insert(feature), Mutation::Insert(part)]);
        if let Some(parent) = parent {
            hierarchy
                .members
                .entry(parent)
                .or_default()
                .extend([output.feature, output.body]);
        }
        outputs.push(CreatedBody {
            feature: output.feature,
            body: output.body,
        });
    }
    if hierarchy != *document.hierarchy() {
        edits.push(Mutation::SetHierarchy(hierarchy));
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: "Cut with surface".into(),
        edits,
    })?;
    Ok(ModelPrepared { prepared, outputs })
}

/// Point a surface cut, and every kept side created with it, at another
/// cutting surface: the repair for a cutter that went missing, or a choice
/// of a different surface. Output identities stay the same.
pub fn prepare_surface_split_cutter(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    feature: EntityId,
    cutter: EntityId,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let Some(EntityData::Feature { definition, .. }) = document.get(feature).map(|e| &e.data)
    else {
        return Err(error("Choose a surface cut feature"));
    };
    let source = SurfaceSplitDefinition::from_definition(definition)?;
    read_step_surface(document, cutter).map_err(|cause| {
        error(format!(
            "Choose an existing surface body as the cutter: {cause}"
        ))
    })?;
    // Siblings share the target producer, the old cutter and the kept sides.
    let mut edits = vec![];
    let mut outputs = vec![];
    for entity in document.entities() {
        let EntityData::Feature {
            definition,
            suppressed,
            ..
        } = &entity.data
        else {
            continue;
        };
        if definition.type_id != SURFACE_SPLIT_TYPE {
            continue;
        }
        let Ok(sibling) = SurfaceSplitDefinition::from_definition(definition) else {
            continue;
        };
        if sibling.target != source.target
            || sibling.cutter != source.cutter
            || sibling.keep != source.keep
        {
            continue;
        }
        let edited = SurfaceSplitDefinition {
            cutter,
            ..sibling.clone()
        };
        let mut replaced = entity.clone();
        replaced.data = EntityData::Feature {
            definition: edited.definition()?,
            inputs: edited.inputs()?,
            suppressed: *suppressed,
        };
        edits.push(Mutation::Replace(replaced));
        outputs.push(CreatedBody {
            feature: entity.id,
            body: sibling.output.body,
        });
    }
    if source.cutter == cutter {
        return Err(error("The surface cut already uses this surface"));
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: "Change cutting surface".into(),
        edits,
    })?;
    Ok(ModelPrepared { prepared, outputs })
}

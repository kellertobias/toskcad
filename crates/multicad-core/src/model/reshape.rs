//! Authored displacement of one captured solid face, edge or vertex.
use super::{
    BodyInput, BodyOutput, CreatedBody, ModelPrepared,
    boolean::available,
    common::{error, number, parameter_links, prepare_edit, revision},
    source::{check_dimension, invalid},
};
use crate::{
    commands::{Actor, CommandError, Request, Session},
    constraint_sketch::Dimension,
    document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link, Mutation},
    hierarchy,
    parameters::{EvaluatedParameters, Unit},
    references::{GeometryIntent, TopologyKind},
};
use serde::{Deserialize, Serialize};

pub const RESHAPE_TYPE: &str = "model.reshape";
pub const RESHAPE_SCHEMA: u32 = 1;
pub const RESHAPE_CAPABILITY: &str = "model.reshape.1";
const SELECTION_ROLE: &str = "selection";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReshapeDefinition {
    pub input: BodyInput,
    pub output: BodyOutput,
    /// World-space displacement of the captured face, edge or vertex.
    pub displacement: [Dimension; 3],
}

impl ReshapeDefinition {
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.input.body.is_nil()
            || self.input.producer.is_nil()
            || self.input.body == self.input.producer
            || self.output.body != self.input.body
        {
            return Err(invalid(
                "A reshape must retain its Part and name an explicit upstream producer",
            ));
        }
        for component in &self.displacement {
            check_dimension(component, Unit::Millimeter)?;
        }
        if self
            .displacement
            .iter()
            .all(|component| matches!(component, Dimension::Literal { value, .. } if *value == 0.))
        {
            return Err(invalid(
                "Move the selected face, edge or vertex by a nonzero distance",
            ));
        }
        Ok(())
    }

    pub fn resolve_displacement(
        &self,
        parameters: &EvaluatedParameters,
    ) -> Result<[f64; 3], DocumentError> {
        self.validate()?;
        let [x, y, z] = &self.displacement;
        let resolve = |component| number(component, Unit::Millimeter, parameters);
        let displacement = [resolve(x)?, resolve(y)?, resolve(z)?];
        if displacement == [0.; 3] {
            return Err(invalid(
                "Move the selected face, edge or vertex by a nonzero distance",
            ));
        }
        Ok(displacement)
    }

    pub fn definition(&self) -> Result<Definition, DocumentError> {
        self.validate()?;
        Ok(Definition {
            type_id: RESHAPE_TYPE.into(),
            schema_version: RESHAPE_SCHEMA,
            data: serde_json::to_value(self).map_err(|error| invalid(error.to_string()))?,
        })
    }

    pub fn from_definition(definition: &Definition) -> Result<Self, DocumentError> {
        if definition.type_id != RESHAPE_TYPE || definition.schema_version != RESHAPE_SCHEMA {
            return Err(invalid("Unsupported solid reshape provider or schema"));
        }
        let source: Self = serde_json::from_value(definition.data.clone())
            .map_err(|error| invalid(error.to_string()))?;
        source.validate()?;
        Ok(source)
    }

    pub fn inputs(&self, selection: &GeometryIntent) -> Result<Vec<Link>, DocumentError> {
        self.validate()?;
        selection.validate().map_err(invalid)?;
        if selection.attachment.is_some() {
            return Err(invalid("Choose one captured solid face, edge or vertex"));
        }
        let mut links = vec![Link {
            target: self.input.producer,
            role: SELECTION_ROLE.into(),
            geometry: Some(selection.clone()),
        }];
        links.extend(parameter_links(self.displacement.iter().collect()));
        Ok(links)
    }
}

pub fn read_reshape(
    document: &Document,
    feature: EntityId,
) -> Result<(ReshapeDefinition, GeometryIntent), DocumentError> {
    let Some(EntityData::Feature {
        definition, inputs, ..
    }) = document.get(feature).map(|entity| &entity.data)
    else {
        return Err(invalid("Choose a saved solid reshape feature"));
    };
    let source = ReshapeDefinition::from_definition(definition)?;
    let selection = inputs
        .iter()
        .find(|link| link.role == SELECTION_ROLE)
        .and_then(|link| link.geometry.as_ref())
        .ok_or_else(|| invalid("The reshape needs one saved face, edge or vertex reference"))?;
    let expected = source.inputs(selection)?;
    if inputs.len() != expected.len() || expected.iter().any(|link| !inputs.contains(link)) {
        return Err(invalid(
            "Reshape source and canonical geometry links disagree",
        ));
    }
    if inputs
        .iter()
        .filter(|link| link.role.starts_with("parameter/"))
        .any(|link| {
            document
                .get(link.target)
                .is_some_and(|entity| !matches!(entity.data, EntityData::Parameter { .. }))
        })
    {
        return Err(invalid(
            "A reshape parameter dependency has the wrong entity kind",
        ));
    }
    source.input.resolve_producer(document)?;
    let EntityData::Part { features, .. } = &document
        .get(source.output.body)
        .expect("resolved reshape Part")
        .data
    else {
        unreachable!()
    };
    let output = features
        .iter()
        .position(|id| *id == feature)
        .ok_or_else(|| invalid("The reshape feature is absent from its Part history"))?;
    if !features[..output].contains(&source.input.producer) {
        return Err(invalid(
            "The reshape input must precede its output in Part history",
        ));
    }
    Ok((source, selection.clone()))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReshapeRequest {
    pub feature: EntityId,
    pub input: BodyInput,
    pub selection: GeometryIntent,
    pub displacement: [Dimension; 3],
}

impl ReshapeRequest {
    pub fn new(input: BodyInput, selection: GeometryIntent, displacement: [Dimension; 3]) -> Self {
        Self {
            feature: EntityId::new(),
            input,
            selection,
            displacement,
        }
    }

    pub fn existing(document: &Document, feature: EntityId) -> Result<Self, DocumentError> {
        let (source, selection) = read_reshape(document, feature)?;
        Ok(Self {
            feature,
            input: source.input,
            selection,
            displacement: source.displacement,
        })
    }
}

pub fn prepare_reshape(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &ReshapeRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    if request.feature.is_nil()
        || request.feature == document.id()
        || document.get(request.feature).is_some()
    {
        return Err(error("A reshape needs a fresh non-nil feature identity"));
    }
    available(document, &request.input, true)?;
    let source = ReshapeDefinition {
        input: request.input.clone(),
        output: BodyOutput {
            body: request.input.body,
        },
        displacement: request.displacement.clone(),
    };
    source.resolve_displacement(session.parameters())?;
    let inputs = source.inputs(&request.selection)?;
    let title = match request.selection.kind {
        TopologyKind::Face => "Move face",
        TopologyKind::Edge => "Move edge",
        TopologyKind::Vertex => "Move vertex",
    };
    let mut feature = Entity::new(
        title,
        EntityData::Feature {
            definition: source.definition()?,
            inputs,
            suppressed: false,
        },
    );
    feature.id = request.feature;
    let mut part = document
        .get(request.input.body)
        .expect("validated Part")
        .clone();
    let EntityData::Part { features, .. } = &mut part.data else {
        unreachable!()
    };
    features.push(feature.id);
    let mut edits = vec![Mutation::Insert(feature), Mutation::Replace(part)];
    let index = hierarchy::Index::new(document).map_err(|error| invalid(error.to_string()))?;
    if let Some(parent) = index
        .parent(request.input.body)
        .map_err(|error| invalid(error.to_string()))?
    {
        let mut hierarchy = document.hierarchy().clone();
        hierarchy
            .members
            .entry(parent)
            .or_default()
            .push(request.feature);
        edits.push(Mutation::SetHierarchy(hierarchy));
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: title.into(),
        edits,
    })?;
    Ok(ModelPrepared {
        prepared,
        outputs: vec![CreatedBody {
            body: request.input.body,
            feature: request.feature,
        }],
    })
}

pub fn prepare_reshape_edit(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &ReshapeRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let (mut source, selection) = read_reshape(document, request.feature)?;
    if source.input != request.input || selection != request.selection {
        return Err(error(
            "A reshape edit must retain its saved target and upstream producer",
        ));
    }
    if matches!(
        document.get(request.feature).map(|feature| &feature.data),
        Some(EntityData::Feature {
            suppressed: true,
            ..
        })
    ) {
        return Err(error("Unsuppress the reshape feature before editing it"));
    }
    source.displacement = request.displacement.clone();
    source.resolve_displacement(session.parameters())?;
    prepare_edit(
        session,
        expected_revision,
        actor,
        "Edit solid reshape",
        CreatedBody {
            body: source.output.body,
            feature: request.feature,
        },
        source.definition()?,
        source.inputs(&selection)?,
    )
}

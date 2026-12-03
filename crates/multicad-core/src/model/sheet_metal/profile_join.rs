//! A live extension through the stock thickness of one folded sheet face.
//! The sketch depends on an upstream producer, never the extended Part.
use super::{
    BodyOutput, CutoutFace, Definition, Document, DocumentError, Entity, EntityData, EntityId,
    Link, ProfileSource, developed_sheet_sketch, invalid,
    profile_cut::{compatible_producer, prepare_profile_continuation, validate_profile_history},
    read_sheet, sheet_feature, sheet_profile_head, validate_region,
};
use crate::{
    commands::{Actor, CommandError, Session},
    model::{
        BodyInput, ModelPrepared,
        common::{error, revision},
    },
    references::TopologyKind,
    sketch_regions::supporting_face,
};
use serde::{Deserialize, Serialize};

pub const SHEET_PROFILE_JOIN_TYPE: &str = "model.sheet_profile_join";
pub const SHEET_PROFILE_JOIN_SCHEMA: u32 = 1;
pub const SHEET_PROFILE_JOIN_CAPABILITY: &str = "model.sheet_profile_join.1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetProfileJoinDefinition {
    pub output: BodyOutput,
    pub input: BodyInput,
    pub profile: ProfileSource,
    pub face: CutoutFace,
}

impl SheetProfileJoinDefinition {
    fn validate(&self) -> Result<(), DocumentError> {
        if self.output.body != self.input.body
            || [self.input.body, self.input.producer, self.profile.sketch]
                .iter()
                .any(EntityId::is_nil)
            || self.input.body == self.input.producer
        {
            return Err(invalid(
                "A sheet profile join requires an upstream producer and a sketch and keeps the same Part",
            ));
        }
        validate_region(&self.profile.region)
    }

    pub fn definition(&self) -> Result<Definition, DocumentError> {
        self.validate()?;
        Ok(Definition {
            type_id: SHEET_PROFILE_JOIN_TYPE.into(),
            schema_version: SHEET_PROFILE_JOIN_SCHEMA,
            data: serde_json::to_value(self).map_err(|error| invalid(error.to_string()))?,
        })
    }

    pub fn from_definition(definition: &Definition) -> Result<Self, DocumentError> {
        if definition.type_id != SHEET_PROFILE_JOIN_TYPE
            || definition.schema_version != SHEET_PROFILE_JOIN_SCHEMA
        {
            return Err(invalid("Choose a supported sheet profile join feature"));
        }
        let value: Self = serde_json::from_value(definition.data.clone())
            .map_err(|error| invalid(error.to_string()))?;
        value.validate()?;
        Ok(value)
    }

    pub fn inputs(&self) -> [Link; 2] {
        [
            Link::new(self.input.producer, "source"),
            Link::new(self.profile.sketch, "profile"),
        ]
    }

    fn validate_sources(&self, document: &Document) -> Result<(), DocumentError> {
        self.input.resolve_producer(document)?;
        if !compatible_producer(document, self.input.producer) {
            return Err(invalid(
                "A sheet profile join needs a developable sheet producer",
            ));
        }
        if developed_sheet_sketch(document, self.profile.sketch)?.is_some() {
            return Err(invalid("Draw the extension on a folded sheet face"));
        }
        let (_, anchor) = supporting_face(document, self.profile.sketch)
            .filter(|(_, link)| {
                link.geometry
                    .as_ref()
                    .is_some_and(|intent| intent.kind == TopologyKind::Face)
            })
            .ok_or_else(|| invalid("Draw the extension on a folded sheet face"))?;
        let Some(EntityData::Part { features, .. }) =
            document.get(self.input.body).map(|entity| &entity.data)
        else {
            return Err(invalid("Choose an existing sheet-metal Part"));
        };
        let receiver_or_earlier = anchor.target == self.input.producer
            || features
                .iter()
                .take_while(|&&feature| feature != self.input.producer)
                .any(|&feature| feature == anchor.target);
        if !receiver_or_earlier || !compatible_producer(document, anchor.target) {
            return Err(invalid(
                "The extension sketch must be attached to a face of the same upstream sheet Part",
            ));
        }
        let forming = sheet_feature(document, self.input.body)
            .ok_or_else(|| invalid("Choose an existing sheet-metal Part"))?;
        let sheet = read_sheet(document, forming)?;
        if matches!(self.face, CutoutFace::Flange { index } if index as usize >= sheet.flanges.len())
        {
            return Err(invalid("The extension's selected flange no longer exists"));
        }
        Ok(())
    }
}

pub fn read_sheet_profile_join(
    document: &Document,
    feature: EntityId,
) -> Result<SheetProfileJoinDefinition, DocumentError> {
    let Some(EntityData::Feature {
        definition,
        inputs,
        suppressed,
    }) = document.get(feature).map(|entity| &entity.data)
    else {
        return Err(invalid("Choose a sheet profile join feature"));
    };
    let source = SheetProfileJoinDefinition::from_definition(definition)?;
    let expected = source.inputs();
    if inputs.len() != expected.len() || expected.iter().any(|link| !inputs.contains(link)) {
        return Err(invalid(
            "Sheet profile join source and canonical input links disagree",
        ));
    }
    source.validate_sources(document)?;
    validate_profile_history(
        document,
        feature,
        &source.input,
        *suppressed,
        "Sheet profile join",
    )?;
    Ok(source)
}

/// Prepare the source continuation. Callers must verify both the folded body
/// and its flat pattern before committing the candidate.
pub fn prepare_sheet_profile_join(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    feature: EntityId,
    source: &SheetProfileJoinDefinition,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    if feature.is_nil() || feature == document.id() || document.get(feature).is_some() {
        return Err(error(
            "Choose a new feature identity for the sheet profile join",
        ));
    }
    let definition = source.definition()?;
    source.validate_sources(document)?;
    let body = source.output.body;
    if sheet_profile_head(document, body) != Some(source.input.producer) {
        return Err(error(
            "The sheet's current producer changed; reopen Extrude Join",
        ));
    }
    let mut join = Entity::new(
        "Sheet profile join",
        EntityData::Feature {
            definition,
            inputs: source.inputs().into(),
            suppressed: false,
        },
    );
    join.id = feature;
    prepare_profile_continuation(
        session,
        expected_revision,
        actor,
        body,
        join,
        "Join sheet extension",
    )
}

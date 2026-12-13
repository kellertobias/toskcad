//! In-place Extrude along local cylinder normals. Legacy straight Extrude
//! remains a separate provider with unchanged profile and extent semantics.
use super::{
    BodyInput, CreatedBody, ModelPrepared, ModelProfile, ProfileSource,
    boolean::available,
    common::{append_in_place, error, number, parameter_links, prepare_edit, revision},
    source::{check_dimension, invalid},
};
use crate::{
    commands::{Actor, CommandError, Session},
    constraint_sketch::Dimension,
    document::{Definition, Document, DocumentError, EntityData, EntityId, Link},
    parameters::{EvaluatedParameters, Unit},
    references::{GeometryIntent, TopologyKind},
};
use serde::{Deserialize, Serialize};

pub const SURFACE_EXTRUDE_TYPE: &str = "model.surface_extrude";
pub const SURFACE_EXTRUDE_CAPABILITY: &str = "model.surface_extrude.1";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceExtrudeRequest {
    pub feature: EntityId,
    pub input: BodyInput,
    pub profile: ProfileSource,
    pub face: GeometryIntent,
    pub angle: Dimension,
    pub axial_offset: Dimension,
    pub depth: Dimension,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Source {
    input: BodyInput,
    profile: ProfileSource,
    face: EntityId,
    angle: Dimension,
    axial_offset: Dimension,
    depth: Dimension,
}

impl SurfaceExtrudeRequest {
    pub fn resolve(&self, p: &EvaluatedParameters) -> Result<[f64; 3], DocumentError> {
        let depth = number(&self.depth, Unit::Millimeter, p)?;
        if depth == 0. {
            return Err(invalid(
                "Enter a positive depth to emboss or a negative depth to deboss",
            ));
        }
        Ok([
            number(&self.angle, Unit::Radian, p)?,
            number(&self.axial_offset, Unit::Millimeter, p)?,
            depth,
        ])
    }
    fn links(&self) -> Result<Vec<Link>, DocumentError> {
        if self.feature.is_nil()
            || self.input.body.is_nil()
            || self.input.producer.is_nil()
            || [self.input.body, self.input.producer].contains(&self.feature)
            || self.face.kind != TopologyKind::Face
            || self.face.attachment.is_some()
        {
            return Err(invalid(
                "Surface Normal needs the curved side of one cylinder",
            ));
        }
        ModelProfile::Sketch(self.profile.clone()).validate()?;
        self.face.validate().map_err(invalid)?;
        check_dimension(&self.angle, Unit::Radian)?;
        check_dimension(&self.axial_offset, Unit::Millimeter)?;
        check_dimension(&self.depth, Unit::Millimeter)?;
        let mut links = vec![
            Link::new(self.profile.sketch, "profile"),
            Link {
                target: self.input.producer,
                role: "surface/face".into(),
                geometry: Some(self.face.clone()),
            },
        ];
        links.extend(parameter_links(vec![
            &self.angle,
            &self.axial_offset,
            &self.depth,
        ]));
        Ok(links)
    }
}

pub fn read_surface_extrude(
    doc: &Document,
    feature: EntityId,
) -> Result<SurfaceExtrudeRequest, DocumentError> {
    let Some(EntityData::Feature {
        definition, inputs, ..
    }) = doc.get(feature).map(|e| &e.data)
    else {
        return Err(invalid("Select a Surface Normal extrusion"));
    };
    if definition.type_id != SURFACE_EXTRUDE_TYPE || definition.schema_version != 1 {
        return Err(invalid("Unsupported Surface Normal feature"));
    }
    let s: Source =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    let face = inputs
        .iter()
        .filter_map(|l| l.geometry.as_ref())
        .find(|g| g.id == s.face)
        .cloned()
        .ok_or_else(|| invalid("Repair the cylindrical face reference"))?;
    let req = SurfaceExtrudeRequest {
        feature,
        input: s.input,
        profile: s.profile,
        face,
        angle: s.angle,
        axial_offset: s.axial_offset,
        depth: s.depth,
    };
    let expected = req.links()?;
    if expected.len() != inputs.len() || !expected.iter().all(|l| inputs.contains(l)) {
        return Err(invalid(
            "Surface Normal extrusion source and links disagree",
        ));
    }
    let Some(EntityData::Part { features, .. }) = doc.get(req.input.body).map(|e| &e.data) else {
        return Err(invalid("Surface Normal needs a target Part"));
    };
    if !features
        .iter()
        .position(|&id| id == feature)
        .is_some_and(|i| features[..i].contains(&req.input.producer))
    {
        return Err(invalid(
            "Surface Normal must follow its cylinder in the Part history",
        ));
    }
    Ok(req)
}

pub fn prepare_surface_extrude(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    r: &SurfaceExtrudeRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let doc = session.document();
    let inputs = r.links()?;
    r.resolve(session.parameters())?;
    if !matches!(
        doc.get(r.profile.sketch).map(|e| &e.data),
        Some(EntityData::Sketch { .. })
    ) {
        return Err(error("Select one closed sketch region"));
    }
    let definition = Definition {
        type_id: SURFACE_EXTRUDE_TYPE.into(),
        schema_version: 1,
        data: serde_json::to_value(Source {
            input: r.input.clone(),
            profile: r.profile.clone(),
            face: r.face.id,
            angle: r.angle.clone(),
            axial_offset: r.axial_offset.clone(),
            depth: r.depth.clone(),
        })
        .map_err(|e| error(e.to_string()))?,
    };
    let output = CreatedBody {
        feature: r.feature,
        body: r.input.body,
    };
    if let Some(existing) = doc.get(r.feature) {
        if read_surface_extrude(doc, r.feature)?.input != r.input
            || matches!(
                existing.data,
                EntityData::Feature {
                    suppressed: true,
                    ..
                }
            )
        {
            return Err(error(
                "Edit an active Surface Normal extrusion on its original cylinder",
            ));
        }
        prepare_edit(
            session,
            expected_revision,
            actor,
            "Edit Surface Normal extrusion",
            output,
            definition,
            inputs,
        )
    } else {
        available(doc, &r.input, true)?;
        append_in_place(
            session,
            expected_revision,
            actor,
            "Surface Normal extrusion",
            output,
            definition,
            inputs,
        )
    }
}

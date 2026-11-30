//! Surface bodies of a STEP import. Each open sheet of the file is one
//! `import.step_surface` entity: a reference body beside the Parts, never a
//! Part itself, so no solid-only workflow (mass, Booleans, print) can take
//! one. Its geometry is the import source's stored STEP text; its identity
//! (`surface-1`, `surface-2`…) is stable within the source across reimports.
use super::{StepEncoding, StepSource, compact, finite, invalid};
use crate::document::{Definition, Document, DocumentError, Entity, EntityData, EntityId, Link};
use crate::model::{NumericTransform, RigidPose, common::parameter_links};
use crate::parameters::EvaluatedParameters;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const STEP_SURFACE_KIND: &str = "import.step_surface";
pub const STEP_SURFACE_CAPABILITY: &str = "import.step_surface.1";
/// A surface body with a rigid placement of its own (CAD-454).
pub const STEP_SURFACE_PLACEMENT_CAPABILITY: &str = "import.step_surface.2";
/// The schema of a surface body that has been moved.
pub const STEP_SURFACE_PLACED_SCHEMA: u32 = 2;
/// The most rigid moves one surface body records.
pub const MAX_SURFACE_MOVES: usize = 256;
/// A Rust STEP source that also records surfaces.
pub const RUST_STEP_SURFACE_SOURCE_CAPABILITY: &str = "import.step_source.4";
/// The STEP source schema that records surfaces.
pub(super) const SURFACE_SOURCE_SCHEMA: u32 = 4;
/// The most surfaces one source may hold.
pub const MAX_STEP_SURFACES: usize = 1024;

/// Area and bounds of a sheet in millimetres, used to match sheets on
/// reimport and to check a rebuilt sheet against what was imported.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceSignature {
    pub area_mm2: f64,
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl SurfaceSignature {
    /// Area within one part per million and bounds within 0.001 mm.
    pub fn same_shape(&self, other: &Self) -> bool {
        let close = |a: f64, b: f64, t: f64| (a - b).abs() <= t;
        close(
            self.area_mm2,
            other.area_mm2,
            1e-6 * self.area_mm2.abs().max(1.),
        ) && (0..3).all(|i| {
            close(self.min[i], other.min[i], 1e-3) && close(self.max[i], other.max[i], 1e-3)
        })
    }

    fn valid(&self) -> bool {
        finite(self.area_mm2)
            && self.area_mm2 > 0.
            && self
                .min
                .into_iter()
                .zip(self.max)
                // A planar sheet is flat along its normal.
                .all(|(lo, hi)| finite(lo) && finite(hi) && lo <= hi)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportedSurface {
    /// Stable within the source across reimports.
    pub id: String,
    pub name: String,
    pub signature: SurfaceSignature,
    /// Not found in the latest reimport; the surface body keeps its last
    /// geometry so references to it survive.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
    /// The stored text a missing surface was last read from, in the
    /// source's encoding, kept because the source's own text changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_text: Option<String>,
}

impl ImportedSurface {
    /// Mark the surface missing, keeping the text it was read from.
    pub(super) fn kept_missing(&self, text: Option<&str>) -> Self {
        Self {
            missing: true,
            retained_text: self
                .retained_text
                .clone()
                .or_else(|| text.map(str::to_owned)),
            ..self.clone()
        }
    }
}

/// One surface body: which sheet of which source, and where it was moved.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepSurfaceDefinition {
    pub source: EntityId,
    pub surface: String,
    /// Rigid moves of the imported sheet, applied in order to its exact
    /// geometry (CAD-454). Each is a rotation about a pivot, then a
    /// translation: no scale or mirror. Empty keeps the imported position.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placement: Vec<NumericTransform>,
}

impl StepSurfaceDefinition {
    pub(super) fn inputs(&self) -> Vec<Link> {
        let mut links = vec![Link::new(self.source, "source")];
        links.extend(parameter_links(
            self.placement
                .iter()
                .flat_map(NumericTransform::dimensions)
                .collect(),
        ));
        links
    }

    /// Schema 1 without a placement, 2 with one, so a reader without
    /// placements refuses a moved surface instead of dropping its move.
    pub fn schema_version(&self) -> u32 {
        if self.placement.is_empty() {
            1
        } else {
            STEP_SURFACE_PLACED_SCHEMA
        }
    }

    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.placement.len() > MAX_SURFACE_MOVES {
            return Err(invalid(format!(
                "A surface body records at most {MAX_SURFACE_MOVES} moves"
            )));
        }
        for transform in &self.placement {
            transform.validate()?;
        }
        Ok(())
    }

    pub(super) fn data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: Definition {
                type_id: STEP_SURFACE_KIND.into(),
                schema_version: self.schema_version(),
                data: serde_json::to_value(self).map_err(|e| invalid(e.to_string()))?,
            },
            inputs: self.inputs(),
        })
    }

    pub(super) fn entity(&self, name: impl Into<String>) -> Result<Entity, DocumentError> {
        Ok(Entity::new(name, self.data()?))
    }

    /// The rigid pose of every move together, imported position first.
    pub fn pose(&self, parameters: &EvaluatedParameters) -> Result<RigidPose, DocumentError> {
        self.placement
            .iter()
            .try_fold(RigidPose::default(), |pose, transform| {
                pose.then(transform.resolve(parameters)?)
            })
    }
}

impl StepSource {
    /// Schema 4 once a source records surfaces; otherwise its encoding's.
    pub(super) fn schema_version(&self) -> u32 {
        if self.surfaces.is_empty() {
            self.encoding.schema_version()
        } else {
            SURFACE_SOURCE_SCHEMA
        }
    }

    pub fn surface(&self, id: &str) -> Option<&ImportedSurface> {
        self.surfaces.iter().find(|s| s.id == id)
    }

    /// The stored text the source's current surfaces are read from: the
    /// solid's text, or the surface-only text.
    pub fn surface_geometry(&self) -> Option<&str> {
        self.surface_text.as_deref().or_else(|| {
            self.solids
                .iter()
                .find(|solid| !solid.missing)
                .map(|solid| solid.brep.as_str())
        })
    }

    /// The stored text one surface is read from: its retained text when it
    /// went missing, else the source's.
    pub fn surface_text_of<'a>(&'a self, surface: &'a ImportedSurface) -> Option<&'a str> {
        surface
            .retained_text
            .as_deref()
            .or_else(|| self.surface_geometry())
    }

    pub(super) fn surface_bytes(&self) -> usize {
        self.surface_text.as_ref().map_or(0, String::len)
            + self
                .surfaces
                .iter()
                .filter_map(|s| s.retained_text.as_ref())
                .map(String::len)
                .sum::<usize>()
    }

    pub(super) fn validate_surfaces(&self) -> Result<(), DocumentError> {
        if self.surfaces.is_empty() {
            return match self.surface_text {
                None => Ok(()),
                Some(_) => Err(invalid("STEP surface text needs surfaces")),
            };
        }
        if !self.encoding.is_rust() {
            return Err(invalid("STEP surfaces need Rust STEP geometry"));
        }
        if self.surfaces.len() > MAX_STEP_SURFACES {
            return Err(invalid(format!(
                "A STEP import holds at most {MAX_STEP_SURFACES} surfaces"
            )));
        }
        // At most one current text: the solid's, or the surface-only text.
        // A source whose current file has no surfaces left keeps only
        // missing ones, each with its retained text.
        let current = match &self.surface_text {
            Some(text) if text.is_empty() => {
                return Err(invalid("STEP surface text cannot be empty"));
            }
            Some(_) => true,
            None => self.solids.iter().any(|solid| !solid.missing),
        };
        let compact = self.encoding == StepEncoding::RustStepCompact;
        for surface in &self.surfaces {
            let text = self.surface_text_of(surface);
            if (!current && surface.retained_text.is_none())
                || (surface.retained_text.is_some() && !surface.missing)
                || text.is_none_or(|t| t.is_empty() || compact && !compact::is_compact_step_text(t))
            {
                return Err(invalid(
                    "Each STEP surface needs stored text in the source's encoding",
                ));
            }
        }
        let mut ids = BTreeSet::new();
        if self
            .surfaces
            .iter()
            .any(|s| s.id.is_empty() || !ids.insert(&s.id) || !s.signature.valid())
        {
            return Err(invalid(
                "STEP surfaces need distinct identities and a finite, positive signature",
            ));
        }
        Ok(())
    }
}

/// Every surface body of the document.
pub fn step_surfaces(document: &Document) -> impl Iterator<Item = &Entity> {
    document.entities().filter(|e| {
        matches!(&e.data, EntityData::Extension { definition, .. }
            if definition.type_id == STEP_SURFACE_KIND)
    })
}

/// Read one surface body and check it against its source.
pub fn read_step_surface(
    document: &Document,
    id: EntityId,
) -> Result<StepSurfaceDefinition, DocumentError> {
    let Some(EntityData::Extension { definition, inputs }) = document.get(id).map(|e| &e.data)
    else {
        return Err(match document.get(id) {
            None => DocumentError::Missing(id),
            Some(_) => invalid(format!("{id} is not a STEP surface")),
        });
    };
    if definition.type_id != STEP_SURFACE_KIND
        || !(1..=STEP_SURFACE_PLACED_SCHEMA).contains(&definition.schema_version)
    {
        return Err(invalid(format!(
            "Expected {STEP_SURFACE_KIND} schema 1 or 2"
        )));
    }
    let value: StepSurfaceDefinition =
        serde_json::from_value(definition.data.clone()).map_err(|e| invalid(e.to_string()))?;
    value.validate()?;
    if value.schema_version() != definition.schema_version {
        return Err(invalid(
            "A surface body's schema must say whether it has a placement",
        ));
    }
    if inputs.as_slice() != value.inputs().as_slice() {
        return Err(invalid(
            "STEP surface source and canonical input links disagree",
        ));
    }
    let source = super::read_step_source(document, value.source)?;
    if source.surface(&value.surface).is_none() {
        return Err(invalid(format!(
            "The STEP import has no surface {}",
            value.surface
        )));
    }
    Ok(value)
}

/// One relative rigid move of a surface body, composed after its current
/// placement, as a Part's Move adds a transform after its history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceMoveRequest {
    pub surface: EntityId,
    pub parameters: NumericTransform,
}

/// The surface bodies of `requests`, each with its move appended. Nothing
/// else changes; the surface keeps its identity, so features that use it
/// rebuild from the placed geometry.
pub fn surface_moves(
    document: &Document,
    parameters: &EvaluatedParameters,
    requests: &[SurfaceMoveRequest],
) -> Result<Vec<Entity>, DocumentError> {
    let mut seen = std::collections::BTreeSet::new();
    let mut moved = vec![];
    for request in requests {
        if !seen.insert(request.surface) {
            return Err(invalid("A surface body can be moved once per action"));
        }
        let mut body = read_step_surface(document, request.surface)?;
        request.parameters.validate()?;
        request.parameters.resolve(parameters)?;
        body.placement.push(request.parameters.clone());
        body.pose(parameters)?;
        let mut entity = document.get(request.surface).expect("read surface").clone();
        entity.data = body.data()?;
        moved.push(entity);
    }
    Ok(moved)
}

/// The surface body back at its imported position.
pub fn surface_reset(document: &Document, surface: EntityId) -> Result<Entity, DocumentError> {
    let mut body = read_step_surface(document, surface)?;
    if body.placement.is_empty() {
        return Err(invalid(
            "The surface body is already at its imported position",
        ));
    }
    body.placement.clear();
    let mut entity = document.get(surface).expect("read surface").clone();
    entity.data = body.data()?;
    Ok(entity)
}

//! Canonical options for a raised platform with independently finished surfaces.
use super::{
    ResolvedWallRoute, SlabDefinition, SlabKind, WallRoute, common::number,
    compound_cutout::resolve_closed_outline, resolve_level, source::invalid,
};
use crate::{
    constraint_sketch::Dimension,
    document::{Document, DocumentError, EntityData, EntityId, Link},
    parameters::{EvaluatedParameters, Unit},
    sketch::{Frame, Geometry},
};
use serde::{Deserialize, Serialize};

pub const PEDESTAL_CAPABILITY: &str = "architecture.pedestal.1";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PedestalOptions {
    /// Absent for older pedestals and outlines drawn directly on the plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<PedestalFootprint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_material: Option<EntityId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_material: Option<EntityId>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PedestalFootprint {
    /// Parameterized rectangle with its center in world X/Y millimeters.
    Rectangle {
        center: Box<[Dimension; 2]>,
        width: Dimension,
        depth: Dimension,
    },
    /// A closed outline from the current solved horizontal sketch.
    Sketch {
        sketch: EntityId,
        curves: Vec<EntityId>,
    },
}

impl PedestalFootprint {
    pub(super) fn dimensions(&self) -> impl Iterator<Item = &Dimension> {
        match self {
            Self::Rectangle {
                center,
                width,
                depth,
            } => Some([&center[0], &center[1], width, depth]),
            Self::Sketch { .. } => None,
        }
        .into_iter()
        .flatten()
    }

    pub(super) fn validate(&self) -> Result<(), DocumentError> {
        if let Self::Sketch { sketch, curves } = self {
            WallRoute::Sketch {
                sketch: *sketch,
                curves: curves.clone(),
            }
            .validate()?;
        }
        Ok(())
    }

    pub(super) fn sketch(&self) -> Option<EntityId> {
        match self {
            Self::Sketch { sketch, .. } => Some(*sketch),
            Self::Rectangle { .. } => None,
        }
    }
}

impl PedestalOptions {
    pub(super) fn inputs(&self) -> impl Iterator<Item = Link> {
        self.footprint
            .as_ref()
            .and_then(PedestalFootprint::sketch)
            .map(|id| Link::new(id, "pedestal_sketch"))
            .into_iter()
            .chain(self.top_material.map(|id| Link::new(id, "top_material")))
            .chain(self.side_material.map(|id| Link::new(id, "side_material")))
    }

    pub(super) fn check_source(&self, document: &Document) -> Result<(), DocumentError> {
        if let Some(PedestalFootprint::Sketch { sketch, curves }) = &self.footprint {
            WallRoute::Sketch {
                sketch: *sketch,
                curves: curves.clone(),
            }
            .check_source(document)
            .map_err(|_| invalid("Choose an existing horizontal sketch for the pedestal"))?;
        }
        for (face, material) in [("top", self.top_material), ("side", self.side_material)] {
            if let Some(id) = material
                && !matches!(
                    document.get(id).map(|entity| &entity.data),
                    Some(EntityData::Material { .. })
                )
            {
                return Err(invalid(format!("The pedestal {face} material is missing")));
            }
        }
        Ok(())
    }
}

/// A pedestal's authored top elevation, independent of any stair or cutout.
pub fn resolve_pedestal_top(
    document: &Document,
    parameters: &EvaluatedParameters,
    pedestal: &SlabDefinition,
) -> Result<f64, DocumentError> {
    if pedestal.kind != SlabKind::Pedestal {
        return Err(invalid("The stair destination must be a pedestal"));
    }
    let base = resolve_level(document, parameters, pedestal.level)?.elevation_mm;
    let height = pedestal_height(parameters, pedestal)?;
    Ok(base + height)
}

pub(super) fn pedestal_height(
    parameters: &EvaluatedParameters,
    pedestal: &SlabDefinition,
) -> Result<f64, DocumentError> {
    let source = pedestal
        .thickness
        .as_ref()
        .ok_or_else(|| invalid("A pedestal needs a height"))?;
    let height = number(source, Unit::Millimeter, parameters)?;
    if height <= 1e-3 {
        return Err(invalid("Pedestal height must be positive"));
    }
    Ok(height)
}

/// Resolve the exact, selected closed loop in world X/Y millimeters.
pub fn resolve_pedestal_sketch_outline(
    sketch: EntityId,
    curves: &[EntityId],
    solved: &[Geometry],
    frame: Frame,
) -> Result<ResolvedWallRoute, DocumentError> {
    resolve_closed_outline(
        &WallRoute::Sketch {
            sketch,
            curves: curves.to_vec(),
        },
        solved,
        Some(frame),
        "pedestal",
    )
}

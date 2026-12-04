//! Canonical plant occurrences and their below-ground planning overlays.
use crate::{Model, ModelError, compiler::error};
use multicad_core::{
    document::{Document, EntityData, EntityId},
    parameters::EvaluatedParameters,
    plants::{self, PlantRootSpace},
    symbols,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct PlantOverlays {
    pub(crate) instances: BTreeSet<EntityId>,
    pub(crate) root_spaces: BTreeMap<EntityId, PlantRootSpace>,
}

pub(crate) fn evaluated(
    model: &Model,
    document: &Document,
    parameters: &EvaluatedParameters,
) -> Result<PlantOverlays, ModelError> {
    let records: Vec<_> = document
        .entities()
        .filter_map(|entity| {
            let EntityData::Extension { definition, .. } = &entity.data else {
                return None;
            };
            (definition.type_id == symbols::INSTANCE_TYPE).then_some(entity.id)
        })
        .collect();
    let mut overlays = PlantOverlays::default();
    if records.is_empty() {
        return Ok(overlays);
    }
    let resolver =
        plants::Resolver::new(document, parameters).map_err(|cause| error(None, cause))?;
    for record in records {
        let Some(plant) = resolver
            .resolve(record)
            .map_err(|cause| error(Some(record), cause))?
        else {
            continue;
        };
        let Some(occurrence) = model.snapshot().occurrences.get(&plant.instance) else {
            continue;
        };
        overlays.instances.insert(plant.instance);
        if let Some(tree) = plant.tree_dimensions {
            overlays.root_spaces.insert(
                plant.instance,
                PlantRootSpace {
                    pose: occurrence.pose,
                    diameter_mm: tree.root_diameter_mm,
                    depth_mm: tree.root_depth_mm,
                },
            );
        }
    }
    Ok(overlays)
}

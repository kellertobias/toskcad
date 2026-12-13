//! Resolve the captured topology on the exact producer being reshaped.
use crate::{ModelError, error};
use multicad_core::{
    document::{Document, EntityId},
    model,
    parameters::EvaluatedParameters,
    references::{self, Resolution, TopologySnapshot},
};
use multicad_kernel::{GeometryPolicy, Solid};
use std::collections::BTreeMap;

pub(crate) struct Inputs<'a> {
    pub document: &'a Document,
    pub revision: u64,
    pub parameters: &'a EvaluatedParameters,
    pub solids: &'a BTreeMap<EntityId, Solid>,
    pub topologies: &'a BTreeMap<EntityId, TopologySnapshot>,
    pub policy: GeometryPolicy,
    pub interrupt: Option<&'a dyn Fn() -> bool>,
}

pub(crate) fn build(inputs: Inputs<'_>, feature: EntityId) -> Result<Solid, ModelError> {
    let (source, intent) = model::read_reshape(inputs.document, feature)
        .map_err(|cause| error(Some(feature), cause))?;
    let producer = source
        .input
        .resolve_producer(inputs.document)
        .map_err(|cause| error(Some(feature), cause))?;
    let solid = inputs
        .solids
        .get(&producer)
        .ok_or_else(|| error(Some(feature), "Move source solid is unavailable"))?;
    let topology = inputs
        .topologies
        .get(&producer)
        .ok_or_else(|| error(Some(feature), "Move source topology is unavailable"))?;
    let target = match references::resolve(&intent, topology, inputs.revision) {
        Resolution::Resolved { key, .. } => key,
        cause => {
            return Err(error(
                Some(feature),
                format!("The moved face, edge or vertex needs repair: {cause:?}"),
            ));
        }
    };
    let delta = source
        .resolve_displacement(inputs.parameters)
        .map_err(|cause| error(Some(feature), cause))?;
    solid
        .rust_reshape_planar(
            topology,
            target,
            delta,
            feature,
            inputs.policy,
            inputs.interrupt,
        )
        .map_err(|cause| error(Some(feature), cause))
}

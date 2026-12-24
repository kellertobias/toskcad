//! Native shaft additions belong to the private base of the placed symbol.
//! Keeping one canonical Part path per authored member lets the same compound
//! drive the viewport, leaf renders, sections, native bounds and export.
use super::*;
use multicad_core::{document::Placement, equipment};
use std::collections::BTreeMap;

pub(crate) type Runs = BTreeMap<EntityId, equipment::VerticalBlocks>;

/// Each placed symbol owns a private wrapper and a private assembly. Its
/// first solid is the cab floor or a service shaft frame member. It shares
/// the symbol's coordinates, so only the outer instance applies the world pose.
fn base_producer(
    document: &Document,
    bodies: &BTreeMap<EntityId, EntityId>,
    instance: EntityId,
) -> Option<EntityId> {
    let EntityData::Instance { component, .. } = &document.get(instance)?.data else {
        return None;
    };
    let mut component = *component;
    for _ in 0..2 {
        let EntityData::Assembly { instances } = &document.get(component)?.data else {
            return None;
        };
        let EntityData::Instance {
            component: next,
            placement,
            placement_source: None,
        } = &document.get(*instances.first()?)?.data
        else {
            return None;
        };
        if *placement != Placement::default() {
            return None;
        }
        component = *next;
    }
    bodies.get(&component).copied()
}

pub(crate) fn runs(
    document: &Document,
    parameters: &EvaluatedParameters,
    bodies: &BTreeMap<EntityId, EntityId>,
) -> Result<Runs, ModelError> {
    let mut result = BTreeMap::new();
    for (instance, blocks) in
        equipment::vertical_instances(document, parameters).map_err(|e| error(None, e))?
    {
        let id = base_producer(document, bodies, instance).ok_or_else(|| {
            error(
                Some(instance),
                "Vertical equipment needs a private base in its local frame",
            )
        })?;
        if blocks.len() >= Solid::MAX_COMPOUND_SOLIDS as usize {
            return Err(error(
                Some(instance),
                "Reduce the number of storeys to fit the shaft solid budget",
            ));
        }
        if result.insert(id, blocks).is_some() {
            return Err(error(
                Some(instance),
                "Vertical equipment cannot share its private base",
            ));
        }
    }
    Ok(result)
}

pub(crate) fn extend(
    base: Solid,
    blocks: &equipment::VerticalBlocks,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let mut solids = Vec::with_capacity(blocks.len() + 1);
    solids.push(base);
    for (name, min, max) in blocks {
        crate::compiler::checkpoint(interrupt)?;
        let w = max[0] - min[0];
        let d = max[1] - min[1];
        let h = max[2] - min[2];
        if ![w, d, h].into_iter().all(|v| v.is_finite() && v > 0.) {
            return Err(error(
                Some(id),
                format!("Invalid shaft dimensions for {name}"),
            ));
        }
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: *min,
                ..Default::default()
            },
            outer: closed(&[[0., 0.], [w, 0.], [w, d], [0., d]]),
            holes: vec![],
        };
        let roles = named(id, &format!("shaft.{name}"), 4);
        let solid = slab_stock(&profile, &roles, h, id, policy, backend, interrupt)?;
        solids.push(
            solid
                .with_compound_member_origin(id, solids.len() as u32)
                .map_err(|e| error(Some(id), e))?,
        );
    }
    compound(solids, id, policy, interrupt)
}

#[cfg(test)]
mod tests;

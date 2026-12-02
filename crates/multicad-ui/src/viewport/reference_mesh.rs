use super::{Geometry, Instance, Transform};
use multicad_core::document::{Document, EntityId};
use std::{collections::BTreeMap, sync::Arc};

/// Add selectable visual references to a full model scene. These meshes
/// carry no analytic topology and are never native model bodies.
pub fn append_mesh_references(
    document: &Document,
    geometries: &mut Vec<Arc<Geometry>>,
    instances: &mut Vec<Instance>,
) -> Result<BTreeMap<EntityId, [[f64; 3]; 2]>, String> {
    let mut references = multicad_core::model::imports::mesh_references(document).peekable();
    let mut mesh_bounds = BTreeMap::new();
    if references.peek().is_none() {
        return Ok(mesh_bounds);
    }
    let parameters =
        multicad_core::parameters::evaluate(document).map_err(|error| error.to_string())?;
    for entity in references {
        let id = entity.id;
        let reference = multicad_core::model::imports::read_mesh_reference(document, id)
            .map_err(|error| error.to_string())?;
        let pose = reference
            .pose(&parameters)
            .map_err(|error| error.to_string())?;
        let mesh = reference.geometry_mm().map_err(|error| error.to_string())?;
        let mut world = mesh
            .triangles
            .iter()
            .flatten()
            .map(|&index| pose.point(mesh.vertices[index as usize]));
        let first = world.next().expect("validated mesh triangles");
        let bounds = world.fold([first; 2], |[mut low, mut high], point| {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
            [low, high]
        });
        mesh_bounds.insert(id, bounds);
        let face_ordinals = vec![0; mesh.triangles.len()];
        // Empty topology exposes no analytic faces or edges, while the
        // triangle hit still selects the reference as one object.
        geometries.push(Arc::new(
            Geometry::new_deferred(
                id,
                mesh.vertices,
                mesh.triangles.into_iter().flatten().collect(),
                face_ordinals,
                Default::default(),
            )?
            .with_mesh_reference(),
        ));
        instances.push(Instance {
            id,
            geometry: id,
            transform: Transform::from_rigid_pose(pose)?,
            color: [128, 163, 187, 255],
        });
    }
    Ok(mesh_bounds)
}

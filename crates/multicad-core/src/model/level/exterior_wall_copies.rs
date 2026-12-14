use super::{CreatedBody, DocumentError, EntityData, EntityId, Mutation, Session};
use crate::{model, sketch::Geometry};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct LevelAdditions {
    pub(super) edits: Vec<Mutation>,
    pub(super) outputs: Vec<CreatedBody>,
}

impl LevelAdditions {
    pub(super) fn copy_walls(
        &mut self,
        session: &Session,
        source: EntityId,
        destination: EntityId,
    ) -> Result<(), DocumentError> {
        let document = session.document();
        let mut copies = BTreeMap::new();
        for id in model::exterior_walls(document, session.parameters(), source) {
            let mut wall = model::read_wall(document, id)?;
            let part = document
                .get(wall.output.body)
                .ok_or(DocumentError::Missing(wall.output.body))?;
            let EntityData::Part { material, .. } = &part.data else {
                return Err(model::source::invalid(
                    "Exterior wall does not have an output Part",
                ));
            };
            wall.level = Some(destination);
            // No corresponding stair is copied to the new storey.
            wall.stair_cut = None;
            for opening in &mut wall.openings {
                opening.id = EntityId::new();
            }
            for cutout in &mut wall.cutouts {
                cutout.id = EntityId::new();
            }
            if let Some(model::WallRoute::Drawn { curves }) = &mut wall.route {
                for curve in curves {
                    let id = match curve {
                        Geometry::Line { id, .. }
                        | Geometry::Arc { id, .. }
                        | Geometry::Circle { id, .. }
                        | Geometry::BSpline { id, .. }
                        | Geometry::Rectangle { id, .. } => id,
                    };
                    *id = EntityId::new();
                }
            }
            copies.insert(
                id,
                (model::WallRequest::new(part.name.clone(), wall), *material),
            );
        }
        let features: BTreeMap<_, _> = copies
            .iter()
            .map(|(&source, (request, _))| (source, request.feature))
            .collect();
        for (mut request, material) in copies.into_values() {
            if let Some(placement) = &mut request.wall.layer_placement {
                placement.junctions.retain_mut(|junction| {
                    let Some(&host) = features.get(&junction.host_wall) else {
                        return false;
                    };
                    junction.host_wall = host;
                    true
                });
            }
            self.edits.extend(request.insertions(material)?);
            self.outputs.push(CreatedBody {
                feature: request.feature,
                body: request.body,
            });
        }
        Ok(())
    }
}

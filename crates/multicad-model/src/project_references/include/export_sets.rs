//! Project-wide selectors belong to the incoming file. Preserve that boundary
//! after inclusion, even when the host already contains parts and drawings.
use super::{CommandError, Document, Entity, EntityData, EntityId, Remap, invalid};
use multicad_core::{
    drawings,
    exchange::{self, PLANAR_FACE_ROLE, PageRef, Pages, ScopeRoot, SetDefinition},
};

pub(super) fn confine(
    document: &Document,
    ids: &Remap,
    group: EntityId,
    copy: &mut Entity,
) -> Result<(), CommandError> {
    let EntityData::ExportSet { definition, inputs } = &copy.data else {
        return Ok(());
    };
    // Print plates already identify each placement explicitly. Their source
    // IDs were remapped by the ordinary entity pass.
    if definition.type_id == exchange::PRINT_PLATE_TYPE {
        return Ok(());
    }
    if definition.type_id != exchange::TYPE_ID || !matches!(definition.schema_version, 1 | 2) {
        return Err(invalid(
            "Cannot confine an unknown export-set provider to the included group",
        ));
    }
    let mut set: SetDefinition =
        serde_json::from_value(definition.data.clone()).map_err(invalid)?;
    if matches!(set.scope.root, ScopeRoot::Project) {
        set.scope.root = ScopeRoot::Explicit {
            entities: vec![group],
        };
    }
    if matches!(set.pages, Pages::Project) {
        let mut pages = Vec::new();
        for book in drawings::books(document) {
            for page in drawings::read(document, book).map_err(invalid)?.pages {
                let page = *ids
                    .get(&page.id)
                    .ok_or_else(|| invalid("Missing copied sheet identity"))?;
                pages.push(PageRef {
                    book: ids[&book],
                    page,
                });
            }
        }
        set.pages = if pages.is_empty() {
            Pages::None
        } else {
            Pages::Selected { pages }
        };
    }
    // Regenerate dependent links from the new selectors while retaining the
    // already remapped face references for explicit planar DXF recipes.
    let geometry = inputs
        .iter()
        .filter(|link| link.role == PLANAR_FACE_ROLE)
        .cloned()
        .collect::<Vec<_>>();
    copy.data = set
        .entity_with_geometry(copy.id, &copy.name, &geometry)
        .map_err(invalid)?
        .data;
    Ok(())
}

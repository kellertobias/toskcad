//! A referenced flat blank shares the sheet's base recipe. Its evaluation
//! uses that recipe's inputs without depending on the formed sheet.
use super::*;
use crate::references::TopologyKind;
use std::collections::{BTreeMap, BTreeSet};

pub const SHEET_FLAT_SUPPORT_TYPE: &str = "sheet_metal.flat_support";
pub const SHEET_FLAT_SUPPORT_CAPABILITY: &str = "sheet_metal.flat_support.1";
const SOURCE_ROLE: &str = "flat_sheet_source";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FlatSupport {
    sheet: EntityId,
}

pub fn sheet_flat_support_owner(
    document: &Document,
    id: EntityId,
) -> Result<EntityId, DocumentError> {
    let Some(EntityData::Feature {
        definition,
        inputs,
        suppressed: false,
    }) = document.get(id).map(|entity| &entity.data)
    else {
        return Err(invalid("Choose an active flat sheet support"));
    };
    if definition.type_id != SHEET_FLAT_SUPPORT_TYPE || definition.schema_version != 1 {
        return Err(invalid("Choose a flat sheet support"));
    }
    let support: FlatSupport = serde_json::from_value(definition.data.clone())
        .map_err(|error| invalid(error.to_string()))?;
    if support.sheet == id || inputs.as_slice() != [Link::new(support.sheet, SOURCE_ROLE)] {
        return Err(invalid(
            "Flat sheet support and its canonical source link disagree",
        ));
    }
    read_sheet(document, support.sheet)?;
    Ok(support.sheet)
}

/// Read the live stock and base of the referenced sheet, without any formed
/// geometry. Openings and legacy fasteners on the flat base still belong to it.
pub fn flat_sheet_source(
    document: &Document,
    sheet: EntityId,
) -> Result<SheetDefinition, DocumentError> {
    let mut definition = read_sheet(document, sheet)?;
    definition.flanges.clear();
    definition.etchings.clear();
    definition.welds.clear();
    definition
        .cutouts
        .retain(|cut| cut.face == CutoutFace::Base);
    definition
        .fasteners
        .retain(|mount| mount.face == CutoutFace::Base);
    Ok(definition)
}

pub(crate) fn sheet_flat_support_dependencies(
    document: &Document,
    id: EntityId,
) -> Result<Option<BTreeSet<EntityId>>, DocumentError> {
    if !matches!(document.get(id).map(|entity| &entity.data),
        Some(EntityData::Feature { definition, .. }) if definition.type_id == SHEET_FLAT_SUPPORT_TYPE)
    {
        return Ok(None);
    }
    let sheet = sheet_flat_support_owner(document, id)?;
    let source = flat_sheet_source(document, sheet)?;
    Ok(Some(
        source
            .inputs()
            .into_iter()
            .map(|link| link.target)
            .collect(),
    ))
}

/// Move direct captures of the original flat cap and its coplanar edge and
/// vertex references to the blank. Downstream dependencies still enter the
/// ordinary cycle check.
pub(super) fn attach_bend_sketches_to_flat_source(
    document: &Document,
    feature: EntityId,
    previous: &SheetDefinition,
    edited: &SheetDefinition,
) -> Result<Vec<crate::document::Mutation>, DocumentError> {
    use crate::document::Mutation;
    if !previous.flanges.is_empty() {
        return Ok(vec![]);
    }
    let mut bindings = BTreeMap::<EntityId, BTreeSet<EntityId>>::new();
    for flange in &edited.flanges {
        let FlangeReference::SketchLine { sketch, .. } = flange.reference() else {
            continue;
        };
        let Some((plane, link)) = crate::sketch_regions::supporting_face(document, sketch) else {
            continue;
        };
        let Some(intent) = &link.geometry else {
            continue;
        };
        if link.target == feature
            && intent.kind == TopologyKind::Face
            && intent.origins.iter().any(|origin| {
                origin.source == feature && matches!(origin.role.as_str(), "cap.start" | "cap.end")
            })
        {
            bindings.entry(plane).or_default().insert(sketch);
        }
    }
    if bindings.is_empty() {
        return Ok(vec![]);
    }
    let mut edits = Vec::new();
    let support = document.entities().find_map(|entity| {
        (sheet_flat_support_owner(document, entity.id).ok() == Some(feature)).then_some(entity.id)
    });
    let support = match support {
        Some(support) => support,
        None => {
            let entity = Entity::new(
                "Flat sheet support",
                EntityData::Feature {
                    definition: definition(
                        SHEET_FLAT_SUPPORT_TYPE,
                        &FlatSupport { sheet: feature },
                    )?,
                    inputs: vec![Link::new(feature, SOURCE_ROLE)],
                    suppressed: false,
                },
            );
            let id = entity.id;
            edits.push(Mutation::Insert(entity));
            id
        }
    };
    let mut projected = BTreeSet::new();
    for (plane, sketches) in bindings {
        for &sketch in &sketches {
            for binding in crate::sketch_external::bindings(document, sketch)? {
                if binding.source == feature
                    && binding.definition.method == crate::sketch_external::Method::Coplanar
                    && matches!(
                        binding.intent.kind,
                        TopologyKind::Edge | TopologyKind::Vertex
                    )
                    && projected.insert(binding.reference)
                {
                    let mut reference = document
                        .get(binding.reference)
                        .cloned()
                        .ok_or(DocumentError::Missing(binding.reference))?;
                    let EntityData::Extension { inputs, .. } = &mut reference.data else {
                        return Err(invalid("The bend sketch has lost its projected flat edge"));
                    };
                    inputs[0].target = support;
                    edits.push(Mutation::Replace(reference));
                }
            }
        }
        let mut entity = document
            .get(plane)
            .cloned()
            .ok_or(DocumentError::Missing(plane))?;
        let EntityData::Plane {
            anchor: Some(link), ..
        } = &mut entity.data
        else {
            return Err(invalid("The bend sketch has lost its flat face attachment"));
        };
        link.target = support;
        if document.entities().any(|other| {
            !sketches.contains(&other.id)
                && other
                    .references()
                    .into_iter()
                    .any(|link| link.target == plane)
        }) {
            entity.id = EntityId::new();
            let new_plane = entity.id;
            edits.push(Mutation::Insert(entity));
            for sketch in sketches {
                let mut entity = document
                    .get(sketch)
                    .cloned()
                    .ok_or(DocumentError::Missing(sketch))?;
                let EntityData::Sketch { plane, .. } = &mut entity.data else {
                    return Err(invalid("The bend sketch is missing"));
                };
                *plane = new_plane;
                edits.push(Mutation::Replace(entity));
            }
        } else {
            edits.push(Mutation::Replace(entity));
        }
    }
    Ok(edits)
}

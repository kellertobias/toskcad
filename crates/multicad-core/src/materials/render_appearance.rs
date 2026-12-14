//! A render edit changes only the Part's effective appearance. Keep the
//! original manufacturing bindings, including unacknowledged library edits.
use super::{
    Appearance, Assignment, LibraryDefinition, LibraryRef, PartProperties, Resolver, fingerprint,
    part_properties, read,
};
use crate::{
    commands::{Actor, CommandError, Prepared, Request, Session},
    document::{Document, DocumentError, EntityId, Mutation},
    project_file::ContentHash,
};

// Tie an automatically created finish to its owning Part and its initial
// name. A renamed or manually changed library entry is no longer private.
fn finish_id(part: EntityId, name: &str) -> EntityId {
    let hash = ContentHash::of(format!("materials.render/{part}/{name}").as_bytes());
    EntityId::from_uuid_bits(u128::from_be_bytes(hash.0[..16].try_into().unwrap()))
}

fn finish(
    doc: &Document,
    owner: EntityId,
    props: &PartProperties,
    value: &Appearance,
    edits: &mut Vec<Mutation>,
) -> Result<LibraryRef, DocumentError> {
    let definition = LibraryDefinition::Appearance(value.clone());
    let shared = |id| {
        doc.entities()
            .any(|e| e.id != owner && e.references().iter().any(|link| link.target == id))
    };
    if let Some(binding) = &props.appearance
        && let Some(old) = doc.get(binding.id)
        && let Some(LibraryDefinition::Appearance(current)) = read(old)?
    {
        if current == *value {
            return LibraryRef::capture(doc, old.id);
        }
        if old.id == finish_id(props.part, &old.name)
            && old.description.is_empty()
            && fingerprint(old)? == binding.content
            && !shared(old.id)
        {
            let updated = definition.entity(old.id, &old.name)?;
            let content = fingerprint(&updated)?;
            edits.push(Mutation::Replace(updated));
            return Ok(LibraryRef {
                id: old.id,
                content,
            });
        }
    }

    // Fork shared definitions, including defaults used by other materials.
    // A dangling reference elsewhere must not silently acquire this finish.
    let part = doc
        .get(props.part)
        .ok_or(DocumentError::Missing(props.part))?;
    let base: String = part.name.chars().take(128).collect();
    let mut index = 1;
    loop {
        let name = format!("{base} · Render {index}");
        let id = finish_id(props.part, &name);
        if doc.get(id).is_none() && !doc.entities().any(|e| e.name == name) && !shared(id) {
            let created = definition.entity(id, name)?;
            let content = fingerprint(&created)?;
            edits.push(Mutation::Insert(created));
            return Ok(LibraryRef { id, content });
        }
        index += 1;
    }
}

/// Prepare one undoable appearance override for a Part and its occurrences.
/// Both GLB export and the Blender handoff consume the same resolved value.
pub fn prepare_render_appearance(
    session: &Session,
    revision: u64,
    actor: Actor,
    part: EntityId,
    appearance: &Appearance,
) -> Result<Prepared, CommandError> {
    let doc = session.document();
    let (id, mut props) = match part_properties(doc, part)? {
        Some(entry) => entry,
        None => {
            // Legacy Parts may carry only a manufacturing material.
            let assignment = Assignment::from_part(doc, part)?;
            let material = assignment
                .material
                .map(|id| LibraryRef::capture(doc, id))
                .transpose()?;
            (
                EntityId::new(),
                PartProperties {
                    part,
                    material,
                    stock: None,
                    appearance: None,
                    hatch: None,
                },
            )
        }
    };
    let mut edits = Vec::new();
    props.appearance = Some(finish(doc, id, &props, appearance, &mut edits)?);
    let mut properties =
        LibraryDefinition::PartProperties(props).entity(id, "Part manufacturing properties")?;
    edits.push(if let Some(old) = doc.get(id) {
        properties.name.clone_from(&old.name);
        properties.description.clone_from(&old.description);
        Mutation::Replace(properties)
    } else {
        Mutation::Insert(properties)
    });
    let prepared = session.prepare(Request {
        expected_revision: revision,
        actor,
        label: "Edit render appearance".into(),
        edits,
    })?;
    Resolver::new(prepared.document())?.resolve(part)?;
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        commands::Channel,
        document::{Entity, EntityData},
        materials::{
            Grain, HatchStyle, Stock, StockKind, prepare_assignment, prepare_library, resolve,
        },
        model::{self, PrimitiveParameters, PrimitiveRequest, length},
        project_file::{self, ProjectFile},
    };

    fn actor() -> Actor {
        Actor::local(Channel::Ui)
    }

    fn add_part(s: &mut Session, name: &str) -> EntityId {
        let part = PrimitiveRequest::new(
            name,
            PrimitiveParameters::Box {
                size: [600., 400., 18.].map(length),
                frame: Default::default(),
            },
        );
        let prepared = model::prepare_primitive(s, s.revision(), actor(), &part).unwrap();
        s.commit(prepared.prepared).unwrap();
        part.body
    }

    fn paint(s: &mut Session, part: EntityId, roughness: f64) -> EntityId {
        let appearance = Appearance {
            color_rgba: [45, 80, 120, 255],
            metallic: 0.7,
            roughness,
        };
        let prepared =
            prepare_render_appearance(s, s.revision(), actor(), part, &appearance).unwrap();
        assert_eq!(
            resolve(prepared.document(), part).unwrap().appearance,
            appearance
        );
        s.commit(prepared).unwrap();
        Assignment::from_part(s.document(), part)
            .unwrap()
            .appearance
            .unwrap()
    }

    #[test]
    fn render_edit_preserves_manufacturing_bindings_and_round_trips_as_one_undo() {
        let mut s = Session::new(Document::new("Render finish").unwrap()).unwrap();
        let part = add_part(&mut s, "Shelf");
        let material = Entity::new(
            "Plywood",
            EntityData::Material {
                density_kg_m3: Some(650.),
                color_rgba: [215, 187, 120, 255],
                section_hatch: None,
            },
        );
        let stock = LibraryDefinition::Stock(Stock {
            material: material.id,
            paneling: None,
            specification: StockKind::Panel {
                thickness_mm: 18.,
                length_mm: 2440.,
                width_mm: 1220.,
                grain: Grain::AlongLength,
            },
        })
        .entity(EntityId::new(), "Birch sheet")
        .unwrap();
        let hatch = LibraryDefinition::Hatch(HatchStyle::default())
            .entity(EntityId::new(), "Wood hatch")
            .unwrap();
        let assignment = Assignment {
            material: Some(material.id),
            stock: Some(stock.id),
            hatch: Some(hatch.id),
            appearance: None,
        };
        let prepared =
            prepare_library(&s, s.revision(), actor(), &[material, stock, hatch]).unwrap();
        s.commit(prepared).unwrap();
        let prepared = prepare_assignment(&s, s.revision(), actor(), &[part], &assignment).unwrap();
        s.commit(prepared).unwrap();
        // A live library update still requires separate acknowledgement.
        let changed = LibraryDefinition::Hatch(HatchStyle {
            spacing_mm: 6.,
            ..Default::default()
        })
        .entity(assignment.hatch.unwrap(), "Wood hatch")
        .unwrap();
        let prepared = prepare_library(&s, s.revision(), actor(), &[changed]).unwrap();
        s.commit(prepared).unwrap();
        let before = s.document().clone();
        let first = paint(&mut s, part, 0.3);
        let once = s.document().clone();
        let prior = resolve(&before, part).unwrap();
        let after = resolve(&once, part).unwrap();
        assert_eq!(prior.diagnostics.len(), 1);
        assert_eq!(after.diagnostics, prior.diagnostics);
        assert_eq!(after.stock, prior.stock);
        assert_eq!(after.hatch, prior.hatch);
        assert_eq!(once.get(part), before.get(part));
        assert_eq!(
            Assignment::from_part(&once, part).unwrap(),
            Assignment {
                appearance: Some(first),
                ..assignment
            }
        );
        assert_eq!(paint(&mut s, part, 0.45), first);
        assert_eq!(s.document().entities().count(), once.entities().count());
        let mut bytes = vec![];
        let file = ProjectFile::new(s.document().clone()).unwrap();
        project_file::write(&file, &mut bytes, Default::default()).unwrap();
        let reopened = project_file::read(
            &mut bytes.as_slice(),
            Default::default(),
            &project_file::supported_capabilities(),
        )
        .unwrap();
        assert_eq!(&reopened.project.document, s.document());
        s.undo(s.revision(), actor()).unwrap();
        assert_eq!(s.document(), &once);
        s.undo(s.revision(), actor()).unwrap();
        assert_eq!(s.document(), &before);
    }

    #[test]
    fn user_appearances_and_shared_finishes_are_never_overwritten() {
        let mut s = Session::new(Document::new("Shared render finishes").unwrap()).unwrap();
        let first = add_part(&mut s, "First");
        let other = add_part(&mut s, "Other");
        let user = LibraryDefinition::Appearance(Appearance::default())
            .entity(EntityId::new(), "First · Render 1")
            .unwrap();
        let prepared =
            prepare_library(&s, s.revision(), actor(), std::slice::from_ref(&user)).unwrap();
        s.commit(prepared).unwrap();
        let assign = |s: &mut Session, part, id| {
            let assignment = Assignment {
                appearance: Some(id),
                ..Assignment::from_part(s.document(), part).unwrap()
            };
            let prepared =
                prepare_assignment(s, s.revision(), actor(), &[part], &assignment).unwrap();
            s.commit(prepared).unwrap();
        };
        assign(&mut s, first, user.id);
        let shared = paint(&mut s, first, 0.2);
        assert_ne!(shared, user.id);
        assert_eq!(s.document().get(user.id), Some(&user));
        assign(&mut s, other, shared);
        let fork = paint(&mut s, first, 0.4);
        assert_ne!(fork, shared);
        assert_eq!(paint(&mut s, first, 0.8), fork);
        let resolver = Resolver::new(s.document()).unwrap();
        assert_eq!(resolver.resolve(other).unwrap().appearance.roughness, 0.2);
        let invalid = Appearance {
            metallic: 1.5,
            ..Default::default()
        };
        assert!(prepare_render_appearance(&s, s.revision(), actor(), first, &invalid).is_err());
        assert!(
            prepare_render_appearance(&s, s.revision(), actor(), user.id, &Appearance::default())
                .is_err()
        );
    }
}

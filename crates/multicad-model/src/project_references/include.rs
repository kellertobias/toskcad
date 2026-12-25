//! Include a validated native project as independent, editable source.
//! No links to the original file, tessellated replacements or symbol pins
//! are created. The host retains its settings, history and active component.
use super::{
    Actor, CommandError, Compiler, Document, EntityId, ErrorCode, Path, Placement, Session, failed,
};
use multicad_core::{
    commands::{Prepared, Request},
    document::{Entity, EntityData, Mutation},
    hierarchy::{Hierarchy, Index},
    model::{self, AssemblyDefinition},
    project_file::{self, ProjectFile, ProjectResources},
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Commit the prepared edit and its complete resource set together.
pub struct IncludedProject {
    pub prepared: Prepared,
    pub resources: ProjectResources,
    pub group: EntityId,
}

pub fn prepare_include_file(
    session: &Session,
    revision: u64,
    actor: Actor,
    resources: &ProjectResources,
    source_file: &Path,
    name: impl Into<String>,
    placement: Placement,
) -> Result<IncludedProject, CommandError> {
    let mut file = std::fs::File::open(source_file)
        .map_err(|e| failed(format!("Cannot open {}: {e}", source_file.display())))?;
    let opened = project_file::read(
        &mut file,
        Default::default(),
        &project_file::supported_capabilities(),
    )
    .map_err(failed)?;
    prepare_include_project(
        session,
        revision,
        actor,
        resources,
        &opened.project,
        name,
        placement,
    )
}

fn invalid(error: impl std::fmt::Display) -> CommandError {
    failed(format!("Cannot include project: {error}"))
}

mod export_sets;

type Remap = BTreeMap<EntityId, EntityId>;

/// Native feature data is versioned JSON. In addition to document entities,
/// owned records such as sketch curves, slab holes and drawing views have
/// their own IDs. Do not invent replacements for external catalog IDs.
fn collect_local_ids(value: &Value, ids: &mut Remap) {
    match value {
        Value::Array(values) => {
            for value in values {
                collect_local_ids(value, ids);
            }
        }
        Value::Object(object) => {
            for (key, value) in object {
                if key == "id"
                    && let Some(s) = value.as_str()
                    && let Ok(id) = EntityId::parse(s)
                    && !id.is_nil()
                {
                    ids.entry(id).or_default();
                } else if !literal(key) {
                    collect_local_ids(value, ids);
                }
            }
        }
        _ => {}
    }
}

// A symbol template is a separate, self-contained document. Instance map
// keys refer to that original template. Only the values belong to the host.
fn embedded_template(entity: &Entity) -> bool {
    matches!(&entity.data, EntityData::Extension { definition, .. }
        if definition.type_id == multicad_core::symbols::DEFINITION_TYPE)
}

fn literal(key: &str) -> bool {
    matches!(
        key,
        "name"
            | "description"
            | "label"
            | "title"
            | "text"
            | "tags"
            | "note"
            | "provenance"
            | "url"
            | "metadata"
    )
}

fn mapped_token(token: &str, ids: &Remap) -> Option<String> {
    if token.len() != 36 {
        return None;
    }
    ids.get(&EntityId::parse(token).ok()?)
        .map(ToString::to_string)
}

fn remap(value: &mut Value, ids: &Remap) {
    match value {
        Value::String(s) => {
            if let Some(new) = mapped_token(s, ids) {
                *s = new;
            } else if s.len() > 36 && s.contains('/') {
                // Source origin roles can contain slash-delimited UUIDs.
                *s = s
                    .split('/')
                    .map(|part| mapped_token(part, ids).unwrap_or_else(|| part.to_owned()))
                    .collect::<Vec<_>>()
                    .join("/");
            }
        }
        Value::Array(values) => {
            for value in values {
                remap(value, ids);
            }
        }
        Value::Object(object) => {
            let mut keys = vec![];
            for (key, value) in object.iter_mut() {
                if !literal(key) {
                    remap(value, ids);
                }
                if let Some(new) = mapped_token(key, ids) {
                    keys.push((key.clone(), new));
                }
            }
            for (old, new) in keys {
                if let Some(value) = object.remove(&old) {
                    object.insert(new, value);
                }
            }
        }
        _ => {}
    }
}

fn copy_resources(
    target: &ProjectResources,
    source: &ProjectResources,
    ids: &Remap,
) -> ProjectResources {
    let mut result = target.clone();
    result
        .required_capabilities
        .extend(source.required_capabilities.iter().cloned());
    for (id, payload) in &source.payloads {
        let mut copy = payload.clone();
        copy.descriptor.id = ids[id];
        copy.descriptor.owner = copy
            .descriptor
            .owner
            .map(|old| ids.get(&old).copied().unwrap_or(old));
        result.payloads.insert(copy.descriptor.id, copy);
    }
    result
}

fn copy_tree(
    host: &Document,
    source: &Document,
    group: EntityId,
    ids: &Remap,
) -> Result<Hierarchy, CommandError> {
    let mut tree = host.hierarchy().clone();
    tree.members
        .entry(tree.active_component.unwrap_or(host.id()))
        .or_default()
        .push(group);
    let source_tree = source.hierarchy();
    for (parent, children) in &source_tree.members {
        if *parent != source.id() {
            tree.members
                .insert(ids[parent], children.iter().map(|id| ids[id]).collect());
        }
    }
    // Include implicit root entries as well as explicitly ordered entries.
    let roots = Index::new(source)
        .map_err(invalid)?
        .children(None)
        .map_err(invalid)?;
    tree.members
        .insert(group, roots.into_iter().map(|id| ids[&id]).collect());
    tree.hidden
        .extend(source_tree.hidden.iter().map(|id| ids[id]));
    Ok(tree)
}

fn copied_ids(
    document: &Document,
    resources: &ProjectResources,
    group: EntityId,
) -> Result<(Remap, BTreeSet<EntityId>), CommandError> {
    let mut symbol_owned = BTreeSet::new();
    let mut ids = Remap::new();
    for id in resources.payloads.keys() {
        ids.insert(*id, EntityId::new());
    }
    for entity in document.entities() {
        ids.insert(entity.id, EntityId::new());
        if embedded_template(entity) {
            continue;
        }
        for reference in entity
            .references()
            .into_iter()
            .filter_map(|link| link.geometry)
        {
            ids.entry(reference.id).or_default();
        }
        if let EntityData::Feature { definition, .. }
        | EntityData::Sketch { definition, .. }
        | EntityData::Drawing { definition, .. }
        | EntityData::Extension { definition, .. }
        | EntityData::ExportSet { definition, .. } = &entity.data
        {
            collect_local_ids(&definition.data, &mut ids);
            if definition.type_id == multicad_core::symbols::INSTANCE_TYPE {
                // Some instance-owned IDs refer to local topology records,
                // rather than being top-level entities themselves.
                for local in multicad_core::symbols::read_instance(document, entity.id)
                    .map_err(invalid)?
                    .ids
                    .values()
                {
                    symbol_owned.insert(*local);
                    ids.entry(*local).or_default();
                }
            }
        }
    }
    // Several providers canonicalize dependencies by UUID order. Preserve
    // this ordering while assigning fresh, independent identities.
    let mut fresh: Vec<_> = ids.values().copied().collect();
    fresh.sort_unstable();
    for (slot, new) in ids.values_mut().zip(fresh) {
        *slot = new;
    }
    ids.insert(document.id(), group);

    Ok((ids, symbol_owned))
}

fn unique_label(existing: &mut BTreeSet<String>, base: &str, max_bytes: usize) -> String {
    if existing.insert(base.to_owned()) {
        return base.to_owned();
    }
    for n in 2u64.. {
        let suffix = format!("_{n}");
        let boundary = base.floor_char_boundary(max_bytes - suffix.len());
        let next = format!("{}{suffix}", &base[..boundary]);
        if existing.insert(next.clone()) {
            return next;
        }
    }
    unreachable!("The document budget limits the number of conflicting labels")
}

fn avoid_weld_collision(
    marks: &mut BTreeSet<String>,
    entity: &mut Entity,
) -> Result<(), CommandError> {
    if let EntityData::Extension { definition, .. } = &mut entity.data
        && definition.type_id == model::WELD_KIND
    {
        let mark = definition.data["mark"]
            .as_str()
            .ok_or_else(|| failed("Missing weld mark"))?;
        let unique = unique_label(marks, mark.trim(), 32);
        if mark.trim() != unique {
            if entity.name == format!("Weld {mark}") {
                entity.name = format!("Weld {unique}");
            }
            definition.data["mark"] = Value::String(unique);
        }
    }
    Ok(())
}

/// These providers are unique by contract. A repeated inclusion may reuse
/// an identical pin or terrain, but must never overwrite a host definition.
fn shared_sources(host: &Document, source: &Document) -> Result<Remap, CommandError> {
    use multicad_core::symbols;
    let mut matched = Remap::new();
    if let (Some((existing, ground)), Some((incoming, other))) = (
        model::ground(host).map_err(invalid)?,
        model::ground(source).map_err(invalid)?,
    ) {
        if ground != other {
            return Err(failed(
                "The included project has different terrain. A project can use only one ground definition.",
            ));
        }
        matched.insert(incoming, existing);
    }
    let definitions = symbols::definitions(host).map_err(invalid)?;
    if definitions.is_empty() {
        return Ok(matched);
    }
    let by_revision: BTreeMap<_, _> = definitions
        .iter()
        .map(|(id, def)| ((def.symbol, &def.revision), (*id, def)))
        .collect();
    for (incoming, definition) in symbols::definitions(source).map_err(invalid)? {
        if let Some((existing, pinned)) =
            by_revision.get(&(definition.symbol, &definition.revision))
        {
            if *pinned != &definition {
                return Err(failed(format!(
                    "The host has different content for symbol {} revision {}",
                    definition.name, definition.revision
                )));
            }
            matched.insert(incoming, *existing);
        }
    }
    let project_sources: BTreeMap<_, _> = symbols::project_sources(host)
        .map_err(invalid)?
        .into_iter()
        .map(|(id, source)| (source.definition, (id, source)))
        .collect();
    for (incoming, mut record) in symbols::project_sources(source).map_err(invalid)? {
        if let Some(host_definition) = matched.get(&record.definition)
            && let Some((existing, pinned)) = project_sources.get(host_definition)
        {
            record.definition = *host_definition;
            if pinned != &record {
                return Err(failed(
                    "The host already links this symbol to a different project source",
                ));
            }
            matched.insert(incoming, *existing);
        }
    }
    Ok(matched)
}

pub fn prepare_include_project(
    session: &Session,
    revision: u64,
    actor: Actor,
    resources: &ProjectResources,
    source: &ProjectFile,
    name: impl Into<String>,
    placement: Placement,
) -> Result<IncludedProject, CommandError> {
    if revision != session.revision() {
        return Err(CommandError {
            code: ErrorCode::StaleRevision,
            ..failed("Document changed before inclusion")
        });
    }
    let host = session.document();
    let document = &source.document;
    if document.id() == host.id() {
        return Err(failed("Cannot include a project in itself"));
    }
    if placement != Placement::default() && !supports_include_placement(document) {
        return Err(failed(
            "This project requires inclusion at its original coordinates",
        ));
    }
    source.validate().map_err(invalid)?;
    // Bind raw formulas in the source namespace before resolving name
    // conflicts. Otherwise an alias can bind to a host parameter by accident.
    let normalized = multicad_core::parameters::evaluate(document)?;
    let document = &normalized.document;
    let name = name.into();
    let owner = Entity::new(name.trim(), EntityData::Group {});
    let group = owner.id;
    let mut edits = vec![Mutation::Insert(owner)];

    let (mut ids, symbol_owned) = copied_ids(document, &source.resources, group)?;
    let shared = shared_sources(host, document)?;
    ids.extend(&shared);
    let mut welds = model::welds(host)
        .map(|weld| model::read_weld(host, weld.id).map(|w| w.mark.trim().to_owned()))
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(invalid)?;
    let mut parameters: BTreeSet<_> = host
        .entities()
        .filter(|e| matches!(e.data, EntityData::Parameter { .. }))
        .map(|e| e.name.clone())
        .collect();
    for entity in document.entities() {
        if shared.contains_key(&entity.id) {
            continue;
        }
        // The host has one file card and parameter ordering preference.
        // Parameter entities and values are independent of their UI order.
        if matches!(&entity.data, EntityData::Extension { definition, .. }
            if matches!(definition.type_id.as_str(), project_file::info::FILE_INFO_TYPE | "core.parameter_table"))
        {
            continue;
        }
        let mut data = serde_json::to_value(&entity.data).map_err(invalid)?;
        if !embedded_template(entity) {
            remap(&mut data, &ids);
        }
        let mut copy = Entity {
            id: ids[&entity.id],
            name: entity.name.clone(),
            description: entity.description.clone(),
            data: serde_json::from_value(data).map_err(invalid)?,
        };

        if matches!(copy.data, EntityData::Parameter { .. }) {
            if symbol_owned.contains(&entity.id) {
                // Pinned symbols derive their private parameter labels from
                // the new identity. The symbol validator enforces this rule.
                copy.name = format!("s{:032x}", copy.id.uuid_bits());
            }
            copy.name = unique_label(&mut parameters, &copy.name, 1024);
        }
        avoid_weld_collision(&mut welds, &mut copy)?;
        export_sets::confine(document, &ids, group, &mut copy)?;
        edits.push(Mutation::Insert(copy));
    }
    let mut tree = copy_tree(host, document, group, &ids)?;
    if placement != Placement::default() {
        place_copy(document, &ids, &mut edits, &mut tree, group, placement)?;
    }
    edits.push(Mutation::SetHierarchy(tree));
    let prepared = session.prepare_inclusion(Request {
        expected_revision: revision,
        actor,
        label: format!("Include {}", name.trim()),
        edits,
    })?;
    let resources = copy_resources(resources, &source.resources, &ids);
    // Reject over-budget or invalid combined files before the host changes.
    let mut candidate = ProjectFile {
        document: prepared.document().clone(),
        resources,
        recovery: None,
    };
    candidate.resources.required_capabilities = candidate.capabilities();
    project_file::write(&candidate, &mut std::io::sink(), Default::default()).map_err(invalid)?;
    Ok(IncludedProject {
        prepared,
        resources: candidate.resources,
        group,
    })
}

/// A location other than the original is represented by a native outer
/// occurrence. Architectural levels and drawings retain their local coordinates
/// and remain editable. Non-solid references cannot follow this occurrence.
pub fn supports_include_placement(document: &Document) -> bool {
    let mut has_part = false;
    for entity in document.entities() {
        match &entity.data {
            EntityData::Part { .. } => has_part = true,
            EntityData::Feature { definition, .. } | EntityData::Extension { definition, .. }
                if definition.type_id.starts_with("import.") =>
            {
                return false;
            }
            _ => {}
        }
    }
    has_part
}

fn place_copy(
    source: &Document,
    ids: &Remap,
    edits: &mut Vec<Mutation>,
    tree: &mut Hierarchy,
    group: EntityId,
    placement: Placement,
) -> Result<(), CommandError> {
    model::RigidPose::from_placement(placement).map_err(invalid)?;
    let model = Compiler::default().compile(source, 0).map_err(invalid)?;
    let snapshot = model.snapshot();

    let mut members = vec![];
    let mut definitions = vec![];
    let mut adopted = BTreeSet::new();
    let mut solids = 0;
    for id in snapshot.bodies.keys().chain(snapshot.occurrences.keys()) {
        let entity = source
            .get(*id)
            .ok_or_else(|| failed("Missing physical source"))?;
        let count = model
            .solid(*id)
            .ok_or_else(|| failed("Missing native solid in included project"))?
            .solid_count()
            .map_err(invalid)?;
        // A placed project can have thousands of roots. Keep each outer
        // assembly inside the exact kernel's member and solid budgets.
        if members.len() >= 128 || solids + count > multicad_kernel::Solid::MAX_COMPOUND_SOLIDS {
            add_placement(
                edits,
                tree,
                group,
                placement,
                std::mem::take(&mut members),
                std::mem::take(&mut definitions),
            )?;
            solids = 0;
        }
        solids += count;
        if matches!(entity.data, EntityData::Instance { .. }) {
            adopted.insert(ids[id]);
            members.push(ids[id]);
        } else {
            if snapshot.bodies.contains_key(id) {
                definitions.push(ids[id]);
            }
            let member = Entity::new(
                entity.name.clone(),
                EntityData::Instance {
                    component: ids[id],
                    placement: Placement::default(),
                    placement_source: None,
                },
            );
            members.push(member.id);
            edits.push(Mutation::Insert(member));
        }
    }
    // Existing instances become members of the outer assembly exactly once.
    for children in tree.members.values_mut() {
        children.retain(|id| !adopted.contains(id));
    }
    add_placement(edits, tree, group, placement, members, definitions)
}

fn add_placement(
    edits: &mut Vec<Mutation>,
    tree: &mut Hierarchy,
    group: EntityId,
    placement: Placement,
    members: Vec<EntityId>,
    definition_parts: Vec<EntityId>,
) -> Result<(), CommandError> {
    if members.is_empty() {
        return Err(failed(
            "The included project has no placeable physical parts within the native compound budget",
        ));
    }
    let assembly = Entity::new(
        "Included components",
        EntityData::Assembly { instances: members },
    );
    let definition = AssemblyDefinition {
        assembly: assembly.id,
        definition_parts,
    };
    let placement = Entity::new(
        "Included placement",
        EntityData::Instance {
            component: assembly.id,
            placement,
            placement_source: None,
        },
    );
    tree.members
        .entry(group)
        .or_default()
        .extend([assembly.id, placement.id]);
    edits.push(Mutation::Insert(assembly));
    edits.push(Mutation::Insert(Entity::new(
        "Included definition",
        EntityData::Extension {
            definition: definition.definition().map_err(invalid)?,
            inputs: definition.included_project_inputs().map_err(invalid)?,
        },
    )));
    edits.push(Mutation::Insert(placement));
    Ok(())
}

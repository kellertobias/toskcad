//! Canonical Model tree organization for the bundled demo builders.
use multicad_core::{
    commands::{Actor, Channel, Request, Session},
    document::{Document, Entity, EntityData, EntityId, Mutation, Placement},
    hierarchy::{self, Action, ContainerKind, Index},
    model,
};
use std::collections::BTreeSet;

type Error = Box<dyn std::error::Error>;

pub fn organize(session: &mut Session, file: &str) -> Result<(), Error> {
    match file {
        "welded-workbench.tcd" => workbench(session),
        "drill-guide.tcd" => drill_guide(session),
        "cabinet.tcd" => cabinet(session),
        "front-panel.tcd" => front_panel(session),
        "apartment.tcd" => apartment(session),
        _ => Err(format!("Unknown example {file}").into()),
    }
}

fn actor() -> Actor {
    Actor::local(Channel::CommandLine)
}

fn apply(session: &mut Session, action: Action) -> Result<Option<EntityId>, Error> {
    let update = hierarchy::prepare(session, session.revision(), actor(), action)?;
    session.commit(update.prepared)?;
    Ok(update.created)
}

pub(super) fn container(
    session: &mut Session,
    parent: Option<EntityId>,
    name: &str,
    kind: ContainerKind,
) -> Result<EntityId, Error> {
    let index = Index::new(session.document())?;
    if let Some(id) = index.children(parent)?.into_iter().find(|id| {
        session.document().get(*id).is_some_and(|entity| {
            entity.name == name && hierarchy::container_kind(&entity.data) == Some(kind)
        })
    }) {
        return Ok(id);
    }
    apply(
        session,
        Action::Create {
            kind,
            name: name.into(),
            parent,
        },
    )?
    .ok_or_else(|| format!("No container created for {name}").into())
}

fn move_under(
    session: &mut Session,
    parent: EntityId,
    entries: Vec<EntityId>,
) -> Result<(), Error> {
    let index = Index::new(session.document())?;
    let entries = entries
        .into_iter()
        .filter(|id| index.parent(*id) != Ok(Some(parent)))
        .collect::<Vec<_>>();
    if !entries.is_empty() {
        apply(
            session,
            Action::Move {
                entries,
                parent: Some(parent),
                before: None,
            },
        )?;
    }
    Ok(())
}

pub(super) fn group(
    session: &mut Session,
    parent: Option<EntityId>,
    name: &str,
    entries: Vec<EntityId>,
) -> Result<(), Error> {
    let id = container(session, parent, name, ContainerKind::Group)?;
    move_under(session, id, entries)
}

fn named(
    document: &Document,
    name: &str,
    predicate: impl Fn(&EntityData) -> bool,
) -> Result<EntityId, Error> {
    let mut matched = document
        .entities()
        .filter(|entity| entity.name == name && predicate(&entity.data));
    let entity = matched.next().ok_or_else(|| format!("Missing {name}"))?;
    if matched.next().is_some() {
        return Err(format!("Ambiguous example entry {name}").into());
    }
    Ok(entity.id)
}

fn part(data: &EntityData) -> bool {
    matches!(data, EntityData::Part { .. })
}
fn instance(data: &EntityData) -> bool {
    matches!(data, EntityData::Instance { .. })
}
fn assembly(data: &EntityData) -> bool {
    matches!(data, EntityData::Assembly { .. })
}

fn entries(document: &Document, predicate: impl Fn(&Entity) -> bool) -> Vec<EntityId> {
    let mut found = document
        .entities()
        .filter(|entity| predicate(entity))
        .collect::<Vec<_>>();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found.into_iter().map(|entity| entity.id).collect()
}

fn physical_parts(session: &Session) -> Result<(BTreeSet<EntityId>, Vec<EntityId>), Error> {
    let evaluated = multicad_model::Compiler {
        omit_display: true,
        ..Default::default()
    }
    .compile(session.document(), session.revision())?;
    Ok((
        evaluated.snapshot().bodies.keys().copied().collect(),
        evaluated
            .snapshot()
            .consumed_bodies
            .iter()
            .copied()
            .collect(),
    ))
}

fn workbench(session: &mut Session) -> Result<(), Error> {
    let (bodies, tools) = physical_parts(session)?;
    let root = container(session, None, "Workbench", ContainerKind::Component)?;
    let frame = container(session, Some(root), "Frame", ContainerKind::Component)?;
    let vise = container(session, Some(root), "Vise", ContainerKind::Component)?;
    for (parent, name, prefixes) in [
        (frame, "Top rails", &["Top rail"][..]),
        (frame, "Legs and feet", &["Leg ", "Foot plate"][..]),
        (
            frame,
            "Stretchers",
            &["Long stretcher", "Side stretcher"][..],
        ),
        (frame, "Mounting tabs", &["Mounting tab"][..]),
        (vise, "Jaws", &["Vise fixed jaw", "Vise moving jaw"][..]),
        (
            vise,
            "Mounting and guides",
            &[
                "Vise underside mounting",
                "Vise guide housing",
                "Vise left",
                "Vise right",
            ][..],
        ),
        (
            vise,
            "Screw and handle",
            &[
                "Vise lead screw",
                "Vise handle hub",
                "Vise sliding handle",
                "Vise upper",
                "Vise lower",
            ][..],
        ),
    ] {
        let members = entries(session.document(), |entity| {
            bodies.contains(&entity.id)
                && prefixes
                    .iter()
                    .any(|prefix| entity.name.starts_with(prefix))
        });
        group(session, Some(parent), name, members)?;
    }
    let top = named(session.document(), "Worktop", part)?;
    move_under(session, root, vec![top])?;
    group(session, None, "Construction tools", tools)
}

fn drill_guide(session: &mut Session) -> Result<(), Error> {
    let (bodies, tools) = physical_parts(session)?;
    let root = container(session, None, "Drill guide", ContainerKind::Component)?;
    let body = container(session, Some(root), "Body", ContainerKind::Component)?;
    let fence = container(
        session,
        Some(root),
        "Sliding fence",
        ContainerKind::Component,
    )?;
    let guide_parts = entries(session.document(), |entity| {
        bodies.contains(&entity.id)
            && (entity.name == "Printed drill-guide body"
                || entity.name.starts_with("Steel drill bushing"))
    });
    move_under(session, body, guide_parts)?;
    let panel = named(session.document(), "Printed sliding fence", part)?;
    move_under(session, fence, vec![panel])?;
    for (name, prefix, knob) in [
        ("Left clamp", "Left M6", "Printed thumb knob 1"),
        ("Right clamp", "Right M6", "Printed thumb knob 2"),
    ] {
        let members = entries(session.document(), |entity| {
            bodies.contains(&entity.id) && (entity.name.starts_with(prefix) || entity.name == knob)
        });
        group(session, Some(fence), name, members)?;
    }
    group(session, None, "Construction tools", tools)
}

fn cabinet(session: &mut Session) -> Result<(), Error> {
    let carcass = model::carcasses(session.document())
        .next()
        .ok_or("Missing cabinet carcass")?
        .id;
    let carcass = model::read_carcass(session.document(), carcass)?
        .group
        .ok_or("Missing cabinet carcass group")?;
    apply(
        session,
        Action::Rename {
            id: carcass,
            name: "Carcass".into(),
        },
    )?;
    let root = container(session, None, "Cabinet", ContainerKind::Component)?;
    move_under(session, root, vec![carcass])?;
    let tenons = entries(session.document(), |entity| {
        part(&entity.data) && entity.name.starts_with("Carcass Dominos tenons ")
    });
    group(session, Some(carcass), "Loose tenons", tenons)?;
    for (group_name, names) in [
        ("Doors", ["Left door", "Right door"]),
        ("Drawers", ["Drawer 1", "Drawer 2"]),
    ] {
        let mut members = vec![];
        for name in names {
            members.push(named(session.document(), name, assembly)?);
            members.push(named(session.document(), name, instance)?);
        }
        group(session, Some(root), group_name, members)?;
    }
    let shelves = entries(session.document(), |entity| {
        part(&entity.data) && entity.name.starts_with("Adjustable shelf,")
    });
    let shelves_group = container(
        session,
        Some(root),
        "Adjustable shelves",
        ContainerKind::Group,
    )?;
    move_under(session, shelves_group, shelves)?;
    let pins = entries(session.document(), |entity| {
        (part(&entity.data) || instance(&entity.data))
            && entity.name.starts_with("Shelf support pin ")
    });
    group(session, Some(shelves_group), "Support pins", pins)?;
    let fixed = entries(session.document(), |entity| {
        instance(&entity.data)
            && ((entity.name.contains(" door hinge plate,"))
                || entity.name.ends_with("cabinet member"))
    });
    group(session, Some(root), "Fixed hardware", fixed)?;
    group_definition_parts(session, "Reusable parts")
}

fn group_definition_parts(session: &mut Session, name: &str) -> Result<(), Error> {
    let definition_parts = model::assembly_definition_parts(session.document())?;
    let symbol_parts = multicad_core::symbols::owned_entities(session.document())?;
    let index = Index::new(session.document())?;
    let definitions = entries(session.document(), |entity| {
        definition_parts.contains(&entity.id)
            && !symbol_parts.contains(&entity.id)
            && index.parent(entity.id) == Ok(None)
    });
    if !definitions.is_empty() {
        group(session, None, name, definitions)?;
    }
    Ok(())
}

fn front_panel(session: &mut Session) -> Result<(), Error> {
    let parent = named(session.document(), "Front panel assembly", assembly)?;
    if named(session.document(), "Controls", assembly).is_err() {
        let mut top = session
            .document()
            .get(parent)
            .ok_or("Missing front panel assembly")?
            .clone();
        let EntityData::Assembly { instances } = &mut top.data else {
            return Err("Expected assembly".into());
        };
        let mut edits = vec![];
        let mut hierarchy = session.document().hierarchy().clone();
        let tree_members = hierarchy.members.entry(parent).or_default();
        for (name, member_names) in [
            (
                "Controls",
                &[
                    "16×2 display module",
                    "Push button 1",
                    "Push button 2",
                    "Push button 3",
                    "Push button 4",
                    "Push button 5",
                    "Push button 6",
                ][..],
            ),
            (
                "Mounting hardware",
                &[
                    "Display standoffs (M3)",
                    "Top flange screws (M3)",
                    "Bottom flange screws (M3)",
                ][..],
            ),
        ] {
            let children = member_names
                .iter()
                .map(|name| named(session.document(), name, instance))
                .collect::<Result<Vec<_>, _>>()?;
            if !children.iter().all(|id| instances.contains(id)) {
                return Err(format!("The front panel does not own every {name} member").into());
            }
            instances.retain(|id| !children.contains(id));
            tree_members.retain(|id| !children.contains(id));
            let definition = Entity::new(
                name,
                EntityData::Assembly {
                    instances: children,
                },
            );
            let placement = Entity::new(
                name,
                EntityData::Instance {
                    component: definition.id,
                    placement: Placement::default(),
                    placement_source: None,
                },
            );
            instances.push(placement.id);
            tree_members.push(definition.id);
            edits.extend([Mutation::Insert(definition), Mutation::Insert(placement)]);
        }
        // Change the legacy ownership and introduce the child assemblies in
        // one transaction so every member keeps exactly one physical parent.
        edits.push(Mutation::Replace(top));
        edits.push(Mutation::SetHierarchy(hierarchy));
        let update = session.prepare(Request {
            expected_revision: session.revision(),
            actor: actor(),
            label: "Nest front panel controls and mounting hardware".into(),
            edits,
        })?;
        session.commit(update)?;
    }
    let placed = named(session.document(), "Assembled front panel", instance)?;
    group(session, None, "Front panel", vec![parent, placed])?;
    group_definition_parts(session, "Reusable parts")?;
    let (_, tools) = physical_parts(session)?;
    group(session, None, "Construction tools", tools)
}

fn apartment(session: &mut Session) -> Result<(), Error> {
    let rooms = container(session, None, "Rooms", ContainerKind::Group)?;
    for (name, items, is_placed) in [
        ("Living room", ["Sofa", "Coffee table"], false),
        ("Kitchen", ["Kitchen counter", "Dining table"], false),
        ("Bedroom", ["Bed", "Wardrobe"], false),
        ("Workshop", ["Workbench", "Cabinet"], true),
    ] {
        let members = items
            .into_iter()
            .map(|item| {
                named(
                    session.document(),
                    item,
                    if is_placed { instance } else { part },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        group(session, Some(rooms), name, members)?;
    }
    let envelope = [
        "Exterior walls",
        "Partition living / bedroom / workshop",
        "Partition living / kitchen",
        "Partition bedroom / workshop",
        "Floor slab",
    ]
    .into_iter()
    .map(|name| named(session.document(), name, part))
    .collect::<Result<Vec<_>, _>>()?;
    group(session, None, "Building envelope", envelope)
}

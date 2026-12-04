//! Transactions creating and editing weldment members. They are source-only:
//! a native evaluator must still solve sketch paths and build every member
//! solid before the transaction is offered for Apply.
use super::weld::{WeldScheduleOrder, schedule_order_record};
use super::*;
use crate::model::read_sheet_stock;
use crate::{
    commands::{Actor, CommandError, Request, Session},
    document::Mutation,
    materials::{LibraryRef, PartProperties},
    model::{
        CreatedBody, ModelPrepared,
        common::{error, revision},
    },
};
use std::collections::BTreeMap;

fn check_name(name: &str, what: &str) -> Result<(), CommandError> {
    if name.trim().is_empty() || name.len() > 1000 {
        return Err(error(format!("{what} name must contain 1–1000 bytes")));
    }
    Ok(())
}
/// The container new model entries go into: the active component or the root.
pub(super) fn insertion_parent(document: &Document) -> EntityId {
    document
        .hierarchy()
        .active_component
        .unwrap_or(document.id())
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemberRequest {
    pub feature: EntityId,
    pub body: EntityId,
    pub name: String,
    pub member: MemberDefinition,
}
impl MemberRequest {
    pub fn new(name: impl Into<String>, mut member: MemberDefinition) -> Self {
        let body = EntityId::new();
        member.output.body = body;
        Self {
            feature: EntityId::new(),
            body,
            name: name.into(),
            member,
        }
    }
}

/// Check what can be checked without solving: stock kind, sketch line
/// existence, and the resolved geometry of point paths.
fn check_member(
    document: &Document,
    parameters: &crate::parameters::EvaluatedParameters,
    member: &MemberDefinition,
) -> Result<(), CommandError> {
    member.validate()?;
    read_profile_stock(document, member.stock)?;
    match &member.path {
        MemberPath::SketchLine { sketch, line } => check_sketch_line(document, *sketch, *line)?,
        MemberPath::FrameMember { frame, member: id } => {
            let segment = frame_member_path(document, parameters, *frame, *id)?;
            resolve_member(document, parameters, member, segment)?;
        }
        path => {
            if let Some(segment) = point_path(path, parameters)? {
                resolve_member(document, parameters, member, segment)?;
            }
        }
    }
    Ok(())
}
/// Feature, Part and manufacturing properties of one new member. The Part
/// takes the stock's material and records the stock assignment.
fn member_entities(
    document: &Document,
    request: &MemberRequest,
) -> Result<Vec<Mutation>, CommandError> {
    check_name(&request.name, "Member")?;
    let (feature_id, body_id) = (request.feature, request.body);
    if request.member.output.body != body_id {
        return Err(error("Member output must name the requested Part"));
    }
    for id in [feature_id, body_id] {
        if id.is_nil() || document.get(id).is_some() || feature_id == body_id {
            return Err(error("Member identities must be new, distinct and non-nil"));
        }
    }
    let spec = read_profile_stock(document, request.member.stock)?;
    let mut feature = Entity::new(
        format!("{} feature", request.name),
        EntityData::Feature {
            definition: request.member.definition()?,
            inputs: request.member.inputs(),
            suppressed: false,
        },
    );
    feature.id = feature_id;
    let mut body = Entity::new(
        request.name.clone(),
        EntityData::Part {
            features: vec![feature_id],
            material: Some(spec.material),
            tags: BTreeSet::new(),
        },
    );
    body.id = body_id;
    let properties = LibraryDefinition::PartProperties(PartProperties {
        part: body_id,
        material: Some(LibraryRef::capture(document, spec.material)?),
        stock: Some(LibraryRef::capture(document, request.member.stock)?),
        appearance: None,
        hatch: None,
    })
    .entity(
        EntityId::new(),
        format!("{} manufacturing properties", request.name),
    )?;
    Ok(vec![
        Mutation::Insert(feature),
        Mutation::Insert(body),
        Mutation::Insert(properties),
    ])
}

/// Create members as one transaction, each with its own Part. With a group
/// name, the members are held by a new model group of that name.
pub fn prepare_members(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    requests: &[MemberRequest],
    group: Option<&str>,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    if requests.is_empty() || requests.len() > MAX_FRAME_MEMBERS {
        return Err(error(format!(
            "Create 1–{MAX_FRAME_MEMBERS} members at a time"
        )));
    }
    let document = session.document();
    let parameters = session.parameters();
    let mut edits = vec![];
    let mut seen = BTreeSet::new();
    for request in requests {
        if !seen.insert(request.feature) || !seen.insert(request.body) {
            return Err(error("Member identities must be distinct"));
        }
        check_member(document, parameters, &request.member)?;
        edits.extend(member_entities(document, request)?);
    }
    let outputs: Vec<CreatedBody> = requests
        .iter()
        .map(|r| CreatedBody {
            feature: r.feature,
            body: r.body,
        })
        .collect();
    // Duplicate sketch-line members are refused by document validation.
    let prepared = if let Some(name) = group {
        check_name(name, "Group")?;
        let entity = Entity::new(name, EntityData::Group {});
        let group_id = entity.id;
        edits.push(Mutation::Insert(entity));
        let mut state = document.hierarchy().clone();
        state
            .members
            .entry(insertion_parent(document))
            .or_default()
            .push(group_id);
        state.members.insert(
            group_id,
            outputs.iter().flat_map(|o| [o.body, o.feature]).collect(),
        );
        edits.push(Mutation::SetHierarchy(state));
        session.prepare(Request {
            expected_revision,
            actor,
            label: "Create weldment members".into(),
            edits,
        })?
    } else {
        session.prepare_scoped(Request {
            expected_revision,
            actor,
            label: "Create weldment members".into(),
            edits,
        })?
    };
    Ok(ModelPrepared { prepared, outputs })
}

/// One member request per solid line of a sketch, named "<prefix> N" in
/// source order. `template` supplies the stock, anchor, rotation and
/// extensions; its path is replaced.
pub fn frame_member_requests(
    document: &Document,
    sketch: EntityId,
    prefix: &str,
    template: &MemberDefinition,
) -> Result<Vec<MemberRequest>, CommandError> {
    let lines = sketch_path_lines(document, sketch)?;
    if lines.is_empty() {
        return Err(error(
            "The sketch has no solid lines to turn into members; draw the frame path first",
        ));
    }
    Ok(lines
        .into_iter()
        .enumerate()
        .map(|(i, line)| {
            let mut member = template.clone();
            member.path = MemberPath::SketchLine { sketch, line };
            MemberRequest::new(format!("{prefix} {}", i + 1), member)
        })
        .collect())
}

/// Edit a member in place. The Part keeps its identity; a stock change moves
/// the Part's material and stock assignment with it.
pub fn prepare_member_edit(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    feature: EntityId,
    member: &MemberDefinition,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let previous = read_member(document, feature)?;
    if previous.output != member.output {
        return Err(error("A member edit keeps its output Part"));
    }
    check_member(document, session.parameters(), member)?;
    let mut entity = document
        .get(feature)
        .cloned()
        .ok_or_else(|| error("Member is missing"))?;
    entity.data = EntityData::Feature {
        definition: member.definition()?,
        inputs: member.inputs(),
        suppressed: false,
    };
    let mut edits = vec![Mutation::Replace(entity)];
    if previous.stock != member.stock {
        edits.extend(restock(document, member.output.body, member.stock)?);
    }
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: "Edit weldment member".into(),
        edits,
    })?;
    Ok(ModelPrepared {
        prepared,
        outputs: vec![CreatedBody {
            feature,
            body: member.output.body,
        }],
    })
}
fn restock(
    document: &Document,
    part: EntityId,
    stock: EntityId,
) -> Result<Vec<Mutation>, CommandError> {
    let spec = read_profile_stock(document, stock)?;
    let mut edits = vec![];
    if let Some(mut entity) = document.get(part).cloned()
        && let EntityData::Part { material, .. } = &mut entity.data
        && *material != Some(spec.material)
    {
        *material = Some(spec.material);
        edits.push(Mutation::Replace(entity));
    }
    if let Some((id, mut properties)) = materials::part_properties(document, part)?
        && properties.stock.as_ref().map(|s| s.id) != Some(stock)
    {
        properties.stock = Some(LibraryRef::capture(document, stock)?);
        properties.material = Some(LibraryRef::capture(document, spec.material)?);
        let name = document
            .get(id)
            .map_or("Part manufacturing properties".into(), |e| e.name.clone());
        edits.push(Mutation::Replace(
            LibraryDefinition::PartProperties(properties).entity(id, name)?,
        ));
    }
    Ok(edits)
}

fn check_connection(
    document: &Document,
    connection: &ConnectionDefinition,
) -> Result<(), CommandError> {
    connection.validate()?;
    for part in connection.members {
        let feature = member_feature(document, part).ok_or_else(|| {
            error(format!(
                "{} is not a weldment member; connect member Parts only",
                document
                    .get(part)
                    .map_or("A Part".into(), |e| e.name.clone())
            ))
        })?;
        read_member(document, feature)?;
    }
    Ok(())
}
/// Connect two members with a miter, butt joint or cope. The cuts are
/// derived natively from both members' geometry; this transaction is
/// source-only until both members are evaluated.
pub fn prepare_connection(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    name: &str,
    connection: &ConnectionDefinition,
) -> Result<(EntityId, crate::commands::Prepared), CommandError> {
    revision(session, expected_revision)?;
    check_name(name, "Connection")?;
    let document = session.document();
    check_connection(document, connection)?;
    let entity = Entity::new(name, connection.entity_data()?);
    let id = entity.id;
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: format!("Create {} connection", connection.kind.label()),
        edits: vec![Mutation::Insert(entity)],
    })?;
    Ok((id, prepared))
}

/// Stage independent member interfaces together so the native preview, Apply,
/// and Undo operate on the complete group.
pub fn prepare_connections(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    connections: &[(String, ConnectionDefinition)],
) -> Result<crate::commands::Prepared, CommandError> {
    revision(session, expected_revision)?;
    if connections.is_empty() || connections.len() > MAX_FRAME_MEMBERS {
        return Err(error("Choose between one and 256 member joints"));
    }
    let document = session.document();
    let mut pairs = BTreeSet::new();
    for existing in super::connections(document) {
        let mut pair = read_connection(document, existing.id)?.members;
        pair.sort();
        pairs.insert(pair);
    }
    let mut edits = Vec::with_capacity(connections.len());
    for (name, connection) in connections {
        check_name(name, "Connection")?;
        check_connection(document, connection)?;
        let mut pair = connection.members;
        pair.sort();
        if !pairs.insert(pair) {
            return Err(error(
                "Two joints name the same member pair; edit the existing joint instead",
            ));
        }
        edits.push(Mutation::Insert(Entity::new(
            name,
            connection.entity_data()?,
        )));
    }
    session.prepare(Request {
        expected_revision,
        actor,
        label: "Create member joints".into(),
        edits,
    })
}
/// Change a connection's kind, member order or gap, keeping its identity.
pub fn prepare_connection_edit(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    connection: &ConnectionDefinition,
) -> Result<crate::commands::Prepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    read_connection(document, id)?;
    check_connection(document, connection)?;
    let mut entity = document
        .get(id)
        .cloned()
        .ok_or_else(|| error("Connection is missing"))?;
    entity.data = connection.entity_data()?;
    session.prepare(Request {
        expected_revision,
        actor,
        label: "Edit connection".into(),
        edits: vec![Mutation::Replace(entity)],
    })
}

fn check_weld(document: &Document, weld: &WeldDefinition) -> Result<(), CommandError> {
    weld.validate()?;
    if weld.frame_joint.is_some() {
        return Err(error(
            "Frame welds are created by their frame node; turn on its weld record in the joint editor",
        ));
    }
    read_connection(document, weld.connection)
        .map_err(|_| error("A weld attaches to a member connection; connect the members first"))?;
    Ok(())
}
/// Attach a weld to a member connection.
pub fn prepare_weld(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    weld: &WeldDefinition,
) -> Result<(EntityId, crate::commands::Prepared), CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    check_weld(document, weld)?;
    let entity = Entity::new(format!("Weld {}", weld.mark.trim()), weld.entity_data()?);
    let id = entity.id;
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: format!("Add weld {}", weld.mark.trim()),
        edits: vec![Mutation::Insert(entity)],
    })?;
    Ok((id, prepared))
}
/// Change a weld, keeping its identity and its place in any sequence.
pub fn prepare_weld_edit(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
    weld: &WeldDefinition,
) -> Result<crate::commands::Prepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let existing = read_weld(document, id)?;
    if existing.frame_joint.is_some() || weld.frame_joint.is_some() {
        // A frame weld keeps the joint it documents; only its annotations
        // change.
        if existing.frame_joint != weld.frame_joint || existing.connection != weld.connection {
            return Err(error(
                "A frame weld stays on its frame joint; change the joint in the frame",
            ));
        }
        weld.validate()?;
    } else {
        check_weld(document, weld)?;
    }
    let mut entity = document
        .get(id)
        .cloned()
        .ok_or_else(|| error("Weld is missing"))?;
    entity.name = format!("Weld {}", weld.mark.trim());
    entity.data = weld.entity_data()?;
    session.prepare(Request {
        expected_revision,
        actor,
        label: format!("Edit weld {}", weld.mark.trim()),
        edits: vec![Mutation::Replace(entity)],
    })
}
/// Remove a standalone weld and its steps in any sequences in one change.
pub fn prepare_weld_remove(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    id: EntityId,
) -> Result<crate::commands::Prepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    let weld = read_weld(document, id)?;
    if weld.frame_joint.is_some() {
        return Err(error("Turn off this weld in the frame joint editor"));
    }
    session.prepare(Request {
        expected_revision,
        actor,
        label: format!("Remove weld {}", weld.mark.trim()),
        edits: weld_removal_edits(document, BTreeSet::from([id]))?,
    })
}

fn weld_removal_edits(
    document: &Document,
    removed: BTreeSet<EntityId>,
) -> Result<Vec<Mutation>, CommandError> {
    let mut edits = Vec::new();
    if removed.is_empty() {
        return Ok(edits);
    }
    for entity in sequences(document) {
        let mut sequence = read_sequence(document, entity.id)?;
        let count = sequence.steps.len();
        sequence.steps.retain(|step| !removed.contains(&step.weld));
        if sequence.steps.len() != count {
            let mut updated = entity.clone();
            updated.data = sequence.entity_data()?;
            edits.push(Mutation::Replace(updated));
        }
    }
    if let Some((entity, mut order)) = schedule_order_record(document)? {
        let count = order.welds.len();
        order.welds.retain(|weld| !removed.contains(weld));
        if order.welds.len() != count {
            let mut updated = entity.clone();
            updated.data = order.entity_data()?;
            edits.push(Mutation::Replace(updated));
        }
    }
    edits.extend(removed.into_iter().map(Mutation::Remove));
    Ok(edits)
}
/// Create a weld sequence (`existing` none) or replace an existing
/// sequence's steps, for example to reorder them.
pub fn prepare_sequence(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    existing: Option<EntityId>,
    name: &str,
    sequence: &SequenceDefinition,
) -> Result<(EntityId, crate::commands::Prepared), CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    sequence.validate()?;
    for step in &sequence.steps {
        read_weld(document, step.weld)
            .map_err(|_| error("Sequence steps must name existing welds"))?;
    }
    let entity = match existing {
        Some(id) => {
            read_sequence(document, id)?;
            let mut entity = document
                .get(id)
                .cloned()
                .ok_or_else(|| error("Sequence is missing"))?;
            entity.data = sequence.entity_data()?;
            entity
        }
        None => {
            check_name(name, "Sequence")?;
            Entity::new(name, sequence.entity_data()?)
        }
    };
    let id = entity.id;
    let (label, edit) = if existing.is_some() {
        ("Edit weld sequence", Mutation::Replace(entity))
    } else {
        ("Create weld sequence", Mutation::Insert(entity))
    };
    let prepared = session.prepare(Request {
        expected_revision,
        actor,
        label: label.into(),
        edits: vec![edit],
    })?;
    Ok((id, prepared))
}

/// Save the global weld schedule order without changing named sequences.
pub fn prepare_weld_schedule_order(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    welds: &[EntityId],
) -> Result<crate::commands::Prepared, CommandError> {
    revision(session, expected_revision)?;
    let document = session.document();
    for &weld in welds {
        read_weld(document, weld).map_err(|_| error("Schedule steps must name existing welds"))?;
    }
    let data = WeldScheduleOrder {
        welds: welds.to_vec(),
    }
    .entity_data()?;
    let edit = if let Some((entity, _)) = schedule_order_record(document)? {
        let mut updated = entity.clone();
        updated.data = data;
        Mutation::Replace(updated)
    } else {
        Mutation::Insert(Entity::new("Weld schedule order", data))
    };
    session.prepare(Request {
        expected_revision,
        actor,
        label: "Set weld schedule order".into(),
        edits: vec![edit],
    })
}

/// The member feature and Part of one new frame member. `member` names the
/// frame member; the rest is the member feature's own placement.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameMemberRequest {
    pub member: EntityId,
    pub feature: EntityId,
    pub body: EntityId,
    pub name: String,
    pub stock: EntityId,
    pub anchor: [AxisAnchor; 2],
    pub rotation: Option<Dimension>,
    pub extend: [Option<Dimension>; 2],
}
impl FrameMemberRequest {
    pub fn new(member: EntityId, name: impl Into<String>, stock: EntityId) -> Self {
        Self {
            member,
            feature: EntityId::new(),
            body: EntityId::new(),
            name: name.into(),
            stock,
            anchor: [AxisAnchor::Center; 2],
            rotation: None,
            extend: [None, None],
        }
    }
    fn definition(&self, frame: EntityId) -> MemberDefinition {
        MemberDefinition {
            output: BodyOutput { body: self.body },
            stock: self.stock,
            path: MemberPath::FrameMember {
                frame,
                member: self.member,
            },
            anchor: self.anchor,
            rotation: self.rotation.clone(),
            extend_start: self.extend[0].clone(),
            extend_end: self.extend[1].clone(),
        }
    }
}
/// Create a frame, or replace an existing frame's definition, as one
/// transaction (CAD-439). Members new to the definition get the features
/// and Parts in `members`; members removed from it lose theirs. Members
/// kept keep their feature and Part ids, so references to them survive.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameRequest {
    pub frame: EntityId,
    pub name: String,
    pub definition: FrameDefinition,
    pub members: Vec<FrameMemberRequest>,
}
pub fn prepare_frame(
    session: &Session,
    expected_revision: u64,
    actor: Actor,
    request: &FrameRequest,
) -> Result<ModelPrepared, CommandError> {
    revision(session, expected_revision)?;
    check_name(&request.name, "Frame")?;
    let document = session.document();
    let parameters = session.parameters();
    let definition = &request.definition;
    definition.evaluate(parameters)?;
    let existing = match document.get(request.frame) {
        Some(_) => Some(read_frame(document, request.frame)?),
        None if request.frame.is_nil() => return Err(error("A frame needs a non-nil id")),
        None => None,
    };
    let carried: BTreeMap<EntityId, EntityId> = frame_member_features(document, request.frame)
        .into_iter()
        .collect();
    // Fasteners at nodes or on members that go are removed first, while
    // their Parts exist (CAD-442).
    let mut edits = if existing.is_some() {
        stale_fastener_edits(document, request.frame, definition)?
    } else {
        vec![]
    };
    // Welds documenting a node or member that goes are removed with it.
    let removed = frame_welds(document, request.frame)
        .into_iter()
        .filter_map(|(joint, weld)| {
            (definition.node(joint.node).is_none() || definition.member(joint.member).is_none())
                .then_some(weld)
        })
        .collect();
    edits.extend(weld_removal_edits(document, removed)?);
    let mut frame = Entity::new(request.name.clone(), definition.entity_data()?);
    frame.id = request.frame;
    edits.push(if existing.is_some() {
        Mutation::Replace(frame)
    } else {
        Mutation::Insert(frame)
    });
    // Members removed from the frame: their feature, Part and properties go.
    for (member, feature) in &carried {
        if definition.member(*member).is_none() {
            let body = read_member(document, *feature)?.output.body;
            edits.extend([Mutation::Remove(body), Mutation::Remove(*feature)]);
            if let Some((id, _)) = materials::part_properties(document, body)? {
                edits.push(Mutation::Remove(id));
            }
        }
    }
    let mut outputs = vec![];
    let mut requested = BTreeSet::new();
    for r in &request.members {
        if definition.member(r.member).is_none() {
            return Err(error("A new member request names no member of the frame"));
        }
        if carried.contains_key(&r.member) || !requested.insert(r.member) {
            return Err(error("A frame member already has its member feature"));
        }
        let member = r.definition(request.frame);
        member.validate()?;
        read_profile_stock(document, member.stock)?;
        edits.extend(member_entities(
            document,
            &MemberRequest {
                feature: r.feature,
                body: r.body,
                name: r.name.clone(),
                member,
            },
        )?);
        outputs.push(CreatedBody {
            feature: r.feature,
            body: r.body,
        });
    }
    for m in &definition.members {
        if !carried.contains_key(&m.id) && !requested.contains(&m.id) {
            return Err(error(
                "Every new frame member needs a member request with its stock",
            ));
        }
    }
    let label = if existing.is_some() {
        "Edit frame"
    } else {
        "Create frame"
    };
    let mut prepared = session.prepare_scoped(Request {
        expected_revision,
        actor: actor.clone(),
        label: label.into(),
        edits: edits.clone(),
    })?;
    // The candidate must resolve: node cycles, stations and side rules are
    // checked on the document that will be committed.
    let candidate = prepared.document();
    for m in &definition.members {
        let feature = frame_member_feature(candidate, request.frame, m.id)
            .ok_or_else(|| error("A frame member lost its member feature"))?;
        let member = read_member(candidate, feature)?;
        let segment = frame_member_path(candidate, parameters, request.frame, m.id)?;
        resolve_member(candidate, parameters, &member, segment)?;
    }
    // Nodes asking for weld records get, keep or lose them in the same
    // transaction (CAD-444).
    let mut welds = frame_weld_edits(candidate, parameters, request.frame)?;
    // Gussets and end caps, each its own Part of sheet stock (CAD-444).
    let (plates, plate_parts) = frame_plate_edits(candidate, request.frame)?;
    welds.extend(plates);
    outputs.extend(plate_parts);
    // Slot-profile nodes get, keep or lose their fasteners in the same
    // transaction.
    let (fasteners, parts) = fastener_edits(candidate, parameters, request.frame)?;
    if !fasteners.is_empty() || !welds.is_empty() {
        edits.extend(welds);
        edits.extend(fasteners);
        outputs.extend(parts);
        prepared = session.prepare_scoped(Request {
            expected_revision,
            actor,
            label: label.into(),
            edits,
        })?;
        // A member Part with access bores is produced by its last bores.
        for output in &mut outputs {
            if let Some(EntityData::Part { features, .. }) =
                prepared.document().get(output.body).map(|e| &e.data)
                && let Some(last) = features.last()
            {
                output.feature = *last;
            }
        }
    }
    Ok(ModelPrepared { prepared, outputs })
}

/// Mutations that make a frame's weld records match the nodes asking for
/// them, computed on `candidate`, the document after the frame edit. A weld
/// whose joint pair remains keeps its identity, mark and annotations. When
/// the frame's joints cannot be derived, the welds are left as they are:
/// the evaluator refuses that frame with the reason.
fn frame_weld_edits(
    candidate: &Document,
    parameters: &crate::parameters::EvaluatedParameters,
    frame: EntityId,
) -> Result<Vec<Mutation>, CommandError> {
    let definition = read_frame(candidate, frame)?;
    let existing = frame_welds(candidate, frame);
    if existing.is_empty() && !definition.joints.iter().any(|j| j.weld) {
        return Ok(vec![]);
    }
    let mut members = BTreeMap::new();
    for (member, feature) in frame_member_features(candidate, frame) {
        let source = read_member(candidate, feature)?;
        let segment = frame_member_path(candidate, parameters, frame, member)?;
        members.insert(
            member,
            resolve_member(candidate, parameters, &source, segment)?,
        );
    }
    let Ok(pairs) = frame_pairs(candidate, &definition, parameters, &members, None) else {
        return Ok(vec![]);
    };
    let mut wanted = BTreeMap::new();
    for pair in &pairs {
        let Some(joint) = definition.joint(pair.node).filter(|j| j.weld) else {
            continue;
        };
        let groove = joint.prep.as_ref().map(|p| p.groove);
        wanted.insert(
            FrameWeld {
                node: pair.node,
                member: pair.members[0],
            },
            groove,
        );
    }
    let removed = existing
        .iter()
        .filter_map(|(joint, id)| (!wanted.contains_key(joint)).then_some(*id))
        .collect();
    let mut edits = weld_removal_edits(candidate, removed)?;
    let mut marks: BTreeSet<String> = welds(candidate)
        .filter_map(|e| read_weld(candidate, e.id).ok())
        .map(|w| w.mark.trim().to_owned())
        .collect();
    let mut next = 1;
    for (joint, groove) in wanted {
        if existing.contains_key(&joint) {
            continue;
        }
        while marks.contains(&format!("W{next}")) {
            next += 1;
        }
        let mark = format!("W{next}");
        marks.insert(mark.clone());
        let weld = WeldDefinition {
            connection: frame,
            mark: mark.clone(),
            symbol: default_weld_symbol(groove),
            side: crate::drawings::WeldSide::Arrow,
            size: None,
            length: None,
            all_around: false,
            field: false,
            process: String::new(),
            notes: String::new(),
            frame_joint: Some(joint),
        };
        edits.push(Mutation::Insert(Entity::new(
            format!("Weld {mark}"),
            weld.entity_data()?,
        )));
    }
    Ok(edits)
}

/// Mutations that make a frame's gusset and end cap Parts match the nodes
/// asking for them, computed on `candidate`, the document after the frame
/// edit. A plate whose node still asks for it from the same stock keeps its
/// feature and Part; a changed stock replaces it.
fn frame_plate_edits(
    candidate: &Document,
    frame: EntityId,
) -> Result<(Vec<Mutation>, Vec<CreatedBody>), CommandError> {
    let definition = read_frame(candidate, frame)?;
    let existing = frame_plates(candidate, frame);
    let mut wanted = BTreeMap::new();
    for joint in &definition.joints {
        if let Some(g) = &joint.gusset {
            wanted.insert((joint.node, PlateKind::Gusset), g.stock);
        }
        if let Some(c) = &joint.end_cap {
            wanted.insert((joint.node, PlateKind::EndCap), c.stock);
        }
    }
    let mut edits = vec![];
    let mut outputs = vec![];
    for (key, feature) in &existing {
        let plate = read_plate(candidate, *feature)?;
        if wanted.get(key) == Some(&plate.stock) && definition.node(key.0).is_some() {
            wanted.remove(key);
            continue;
        }
        edits.extend([
            Mutation::Remove(plate.output.body),
            Mutation::Remove(*feature),
        ]);
        if let Some((id, _)) = materials::part_properties(candidate, plate.output.body)? {
            edits.push(Mutation::Remove(id));
        }
    }
    let mut names: BTreeSet<String> = candidate.entities().map(|e| e.name.clone()).collect();
    for ((node, kind), stock) in wanted {
        if definition.node(node).is_none() {
            continue;
        }
        let spec = read_sheet_stock(candidate, stock)?;
        let base = match kind {
            PlateKind::Gusset => "Gusset",
            PlateKind::EndCap => "End cap",
        };
        let name = (1..)
            .map(|n| format!("{base} {n}"))
            .find(|n| !names.contains(n))
            .expect("a free name");
        names.insert(name.clone());
        let body = EntityId::new();
        let plate = PlateDefinition {
            output: BodyOutput { body },
            stock,
            frame,
            node,
            kind,
        };
        let feature = Entity::new(
            format!("{name} feature"),
            EntityData::Feature {
                definition: plate.definition()?,
                inputs: plate.inputs(),
                suppressed: false,
            },
        );
        let mut part = Entity::new(
            name.clone(),
            EntityData::Part {
                features: vec![feature.id],
                material: Some(spec.material),
                tags: BTreeSet::new(),
            },
        );
        part.id = body;
        let properties = LibraryDefinition::PartProperties(PartProperties {
            part: body,
            material: Some(LibraryRef::capture(candidate, spec.material)?),
            stock: Some(LibraryRef::capture(candidate, stock)?),
            appearance: None,
            hatch: None,
        })
        .entity(EntityId::new(), format!("{name} manufacturing properties"))?;
        outputs.push(CreatedBody {
            feature: feature.id,
            body,
        });
        edits.extend([
            Mutation::Insert(feature),
            Mutation::Insert(part),
            Mutation::Insert(properties),
        ]);
    }
    Ok((edits, outputs))
}

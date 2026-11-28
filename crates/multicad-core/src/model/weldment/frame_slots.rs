//! Slot-profile frame nodes (CAD-442, design `docs/architecture/frame-drawing.md`
//! §5.3 and §5.4 rule 3).
//!
//! Where only item Line 8 members meet, the node butts them: one member
//! runs through (a station's member, the leg, or the longer member) and
//! every other member ends square against it. The ends are moved when the
//! member resolves, so the solid stays plain stock with square ends and no
//! weld cut, and the cut list shows the saw length. Each butt gets a
//! `model.profile_connection` from the existing recipe: the universal end
//! fastener when its footprint fits, else the angle bracket, else the node
//! is refused with both reasons. The frame owns these connections and keeps
//! them in step with its own edits; their groove sites are derived where the
//! members meet, so they follow every node and parameter change. Slot
//! profiles make no weld records.
use super::*;
use crate::{
    commands::CommandError,
    document::Mutation,
    model::{
        BodyInput, CreatedBody, FrameNodeLink, OccurrencePath, ProfileAttachment,
        ProfileConnectionKind, ProfileConnectionRequest, ProfileConnectorAnchor,
        frame_fastener_connections, profile_connection_edits, read_profile_connection_request,
        remove_profile_connection_edits, resolve_profile_connection_frames,
    },
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;
use resolve::vec3::*;
use std::collections::BTreeMap;

/// Directions closer than this are square or parallel.
const SQUARE: f64 = 1e-6;

/// A stored choice of fastener at a slot-profile node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameFastener {
    /// The butt stays without a fastener.
    None,
    UniversalEnd,
    AngleBracket,
}
impl FrameFastener {
    pub const ALL: [Self; 3] = [Self::UniversalEnd, Self::AngleBracket, Self::None];
    pub fn kind(self) -> Option<ProfileConnectionKind> {
        match self {
            Self::None => None,
            Self::UniversalEnd => Some(ProfileConnectionKind::UniversalEnd),
            Self::AngleBracket => Some(ProfileConnectionKind::AngleBracket),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No fastener",
            Self::UniversalEnd => "Universal end fastener",
            Self::AngleBracket => "Angle bracket",
        }
    }
}

/// One butt at a slot-profile node: `member` ends at the node (its `end`)
/// square against `through`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotButt {
    pub member: EntityId,
    pub end: MemberEnd,
    pub through: EntityId,
}

/// The members ending at a node and the member a station node lies on.
pub(super) fn incident(
    definition: &FrameDefinition,
    node: EntityId,
) -> (Vec<EntityId>, Option<EntityId>) {
    let ends = definition
        .members
        .iter()
        .filter(|m| m.start == node || m.end == node)
        .map(|m| m.id)
        .collect();
    let station = match definition.node(node).map(|n| &n.position) {
        Some(NodePosition::Along { member, .. }) => Some(*member),
        _ => None,
    };
    (ends, station)
}

/// Whether the members meeting at a node are all item Line 8 (true) or
/// none of them (false); a mix is refused.
pub(super) fn is_slot_node(
    members: &BTreeMap<EntityId, ResolvedMember>,
    ids: &[EntityId],
) -> Result<bool, DocumentError> {
    let mut slots = 0;
    for id in ids {
        let m = members
            .get(id)
            .ok_or_else(|| invalid("A frame member has no member feature"))?;
        slots += usize::from(m.section.is_item_line_8_40x40());
    }
    match slots {
        0 => Ok(false),
        n if n == ids.len() => Ok(true),
        _ => Err(invalid(
            "Slot profiles join only slot profiles at a frame node; give every member meeting here the same item Line 8 stock, or weld steel members",
        )),
    }
}

/// The butts at a node where only item Line 8 members meet, with the node's
/// override applied; `None` when the node is not a slot-profile node. A
/// straight run with nothing else has no butt.
pub fn slot_butts(
    document: &Document,
    definition: &FrameDefinition,
    node: EntityId,
    members: &BTreeMap<EntityId, ResolvedMember>,
) -> Result<Option<Vec<SlotButt>>, DocumentError> {
    let (ends, station) = incident(definition, node);
    let ids: Vec<EntityId> = ends.iter().copied().chain(station).collect();
    if ids.len() < 2 || !is_slot_node(members, &ids)? {
        return Ok(None);
    }
    let name = |member: EntityId| {
        frame_member_part_name(document, member).unwrap_or_else(|| "a member".into())
    };
    let joint = definition.joint(node);
    if let Some(j) = joint {
        if matches!(
            j.kind,
            Some(
                ConnectionKind::Miter
                    | ConnectionKind::Cope
                    | ConnectionKind::Overlap
                    | ConnectionKind::Notch
                    | ConnectionKind::TabSlot
            )
        ) {
            return Err(invalid(
                "Slot profiles butt with a fastener; mitres, copes, overlaps and notches need welded or machined ends. Set the joint kind to automatic or butt.",
            ));
        }
        if j.prep.is_some() || j.weld || j.gusset.is_some() {
            return Err(invalid(
                "Slot profiles are joined with fasteners, not welded; remove the weld preparation, weld record and gusset from this node",
            ));
        }
        if j.corner.is_some() || j.order.is_some() {
            return Err(invalid(
                "Corner constructions and member orders apply to welded frames; slot profiles butt with a fastener. Remove that override.",
            ));
        }
        if j.gap.is_some() {
            return Err(invalid(
                "Slot-profile joints have no weld gap; remove the gap override",
            ));
        }
    }
    let axis = |id: EntityId| members[&id].frame.axis;
    let through = match joint.and_then(|j| j.through) {
        Some(t) if ids.contains(&t) => t,
        Some(t) => {
            return Err(invalid(format!(
                "The joint override at this node makes {} run through, but it no longer meets the node; change or remove the override",
                if definition.member(t).is_some() {
                    name(t)
                } else {
                    "a deleted member".into()
                }
            )));
        }
        None => match station {
            Some(s) => s,
            None if ends.len() == 2 && norm(cross(axis(ends[0]), axis(ends[1]))) < SQUARE => {
                // A straight run with nothing else needs no joint (rule 2).
                if joint
                    .and_then(|j| j.fastener)
                    .and_then(FrameFastener::kind)
                    .is_some()
                {
                    return Err(invalid(
                        "A straight run has no fastener; merge the two members or remove the fastener override",
                    ));
                }
                return Ok(Some(vec![]));
            }
            None => {
                // Rule 8: a leg along the plane normal runs through;
                // otherwise the longer member (rule 3), the first on a tie.
                let n = definition.plane.normal;
                let leg = (ends.len() >= 3)
                    .then(|| {
                        ends.iter()
                            .copied()
                            .find(|id| norm(cross(axis(*id), n)) < SQUARE)
                    })
                    .flatten();
                leg.unwrap_or_else(|| {
                    ends.iter().copied().fold(ends[0], |best, id| {
                        if members[&id].path_length_mm
                            > members[&best].path_length_mm + PATH_TOLERANCE_MM
                        {
                            id
                        } else {
                            best
                        }
                    })
                })
            }
        },
    };
    let mut out = vec![];
    for member in ends.iter().copied().filter(|m| *m != through) {
        let c = dot(axis(member), axis(through));
        if c.abs() > 1. - SQUARE {
            return Err(invalid(format!(
                "{} and {} run straight on through this node; merge them so one runs through and the node becomes a station",
                name(member),
                name(through)
            )));
        }
        if c.abs() > SQUARE {
            return Err(invalid(format!(
                "Line 8 fasteners join members square to each other; {} meets {} at {:.1}°",
                name(member),
                name(through),
                c.abs().portable_acos().to_degrees()
            )));
        }
        let m = definition
            .member(member)
            .ok_or_else(|| invalid("This member was removed from its frame"))?;
        out.push(SlotButt {
            member,
            end: if m.start == node {
                MemberEnd::Start
            } else {
                MemberEnd::End
            },
            through,
        });
    }
    Ok(Some(out))
}

/// A frame member resolved without its slot-node end moves.
fn plain_member(
    document: &Document,
    parameters: &EvaluatedParameters,
    frame: EntityId,
    member: EntityId,
) -> Result<ResolvedMember, DocumentError> {
    let feature = frame_member_feature(document, frame, member)
        .ok_or_else(|| invalid("A frame member has no member feature"))?;
    let source = read_member(document, feature)?;
    let segment = frame_member_path(document, parameters, frame, member)?;
    resolve::resolve_member_plain(document, parameters, &source, segment)
}

/// How far each end of a slot-profile frame member moves at its nodes: a
/// butting member ends at the near face of the member it meets; a through
/// member ending at the node runs on to cover the butting members' far
/// faces. A node that is refused moves nothing; the refusal is reported at
/// the node.
pub(super) fn slot_extension(
    document: &Document,
    parameters: &EvaluatedParameters,
    frame: EntityId,
    member: EntityId,
    me: &ResolvedMember,
) -> Result<[f64; 2], DocumentError> {
    let definition = read_frame(document, frame)?;
    let m = definition
        .member(member)
        .ok_or_else(|| invalid("This member was removed from its frame"))?;
    let evaluated = definition.evaluate(parameters)?;
    let mut out = [0.; 2];
    for (k, node) in [m.start, m.end].into_iter().enumerate() {
        let (ends, station) = incident(&definition, node);
        let mut members = BTreeMap::from([(member, me.clone())]);
        for id in ends.iter().copied().chain(station) {
            if id != member {
                members.insert(id, plain_member(document, parameters, frame, id)?);
            }
        }
        let Ok(Some(butts)) = slot_butts(document, &definition, node, &members) else {
            continue;
        };
        let at = evaluated.nodes[&node];
        let outward = if k == 0 {
            scale(me.frame.axis, -1.)
        } else {
            me.frame.axis
        };
        let reach = |other: &ResolvedMember, f: fn(f64, f64) -> f64, start: f64| {
            other
                .outline_world(0.)
                .into_iter()
                .map(|p| dot(sub(p, at), outward))
                .fold(start, f)
        };
        for butt in &butts {
            if butt.member == member {
                out[k] = reach(&members[&butt.through], f64::min, f64::INFINITY);
            } else if butt.through == member {
                out[k] = out[k].max(reach(&members[&butt.member], f64::max, f64::NEG_INFINITY));
            }
        }
    }
    Ok(out)
}

/// The connection a frame node asks for between a butting member and the
/// member it meets.
pub fn frame_fastener_request(
    document: &Document,
    frame: EntityId,
    node: EntityId,
    butt: &SlotButt,
    kind: ProfileConnectionKind,
) -> Result<ProfileConnectionRequest, DocumentError> {
    let site = |member: EntityId, anchor| -> Result<ProfileAttachment, DocumentError> {
        let feature = frame_member_feature(document, frame, member)
            .ok_or_else(|| invalid("A frame member has no member feature"))?;
        let body = read_member(document, feature)?.output.body;
        Ok(ProfileAttachment {
            member: BodyInput {
                body,
                producer: feature,
            },
            occurrence: OccurrencePath {
                root: body,
                members: vec![],
            },
            anchor,
        })
    };
    let first = site(
        butt.member,
        match kind {
            ProfileConnectionKind::UniversalEnd => ProfileConnectorAnchor::End { end: butt.end },
            _ => ProfileConnectorAnchor::Meeting {},
        },
    )?;
    let second = site(butt.through, ProfileConnectorAnchor::Meeting {})?;
    let mut request = ProfileConnectionRequest::new(kind.label(), kind, first, second);
    request.frame_node = Some(FrameNodeLink {
        frame,
        node,
        member: butt.member,
    });
    Ok(request)
}

/// The fastener a slot-profile butt gets: the stored choice, or the
/// universal end fastener where its footprint fits and the angle bracket
/// otherwise. A choice that does not fit is refused with the reason.
#[allow(clippy::too_many_arguments)]
pub fn slot_fastener(
    document: &Document,
    parameters: &EvaluatedParameters,
    frame: EntityId,
    definition: &FrameDefinition,
    node: EntityId,
    butt: &SlotButt,
    members: &BTreeMap<EntityId, ResolvedMember>,
) -> Result<Option<ProfileConnectionKind>, DocumentError> {
    let fits = |kind| -> Result<(), DocumentError> {
        let request = frame_fastener_request(document, frame, node, butt, kind)?;
        resolve_profile_connection_frames(
            document,
            &request,
            [&members[&butt.member], &members[&butt.through]],
            parameters,
            0,
            &BTreeMap::new(),
        )
        .map(|_| ())
    };
    let message = |e: DocumentError| match e {
        DocumentError::Invalid(m) => m,
        other => other.to_string(),
    };
    match definition.joint(node).and_then(|j| j.fastener) {
        Some(choice) => match choice.kind() {
            None => Ok(None),
            Some(kind) => fits(kind).map(|()| Some(kind)).map_err(|e| {
                invalid(format!(
                    "The {} does not fit here: {}",
                    choice.label().to_lowercase(),
                    message(e)
                ))
            }),
        },
        None => match fits(ProfileConnectionKind::UniversalEnd) {
            Ok(()) => Ok(Some(ProfileConnectionKind::UniversalEnd)),
            Err(universal) => match fits(ProfileConnectionKind::AngleBracket) {
                Ok(()) => Ok(Some(ProfileConnectionKind::AngleBracket)),
                Err(bracket) => Err(invalid(format!(
                    "Neither Line 8 fastener fits at this node. Universal end fastener: {} Angle bracket: {}",
                    message(universal),
                    message(bracket)
                ))),
            },
        },
    }
}

/// One fastener at a node as the joint report shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeFastener {
    pub butt: SlotButt,
    /// None: the butt has no fastener.
    pub kind: Option<ProfileConnectionKind>,
}

/// Connections owned by a frame whose node or members the next definition
/// no longer has: removed before the frame edit, while their Parts exist.
pub(super) fn stale_fastener_edits(
    document: &Document,
    frame: EntityId,
    next: &FrameDefinition,
) -> Result<Vec<Mutation>, DocumentError> {
    let features: BTreeMap<EntityId, EntityId> = frame_member_features(document, frame)
        .into_iter()
        .map(|(member, feature)| (feature, member))
        .collect();
    let mut doc = document.clone();
    let mut edits = vec![];
    for ((node, member), id) in frame_fastener_connections(document, frame) {
        let request = read_profile_connection_request(document, id)?;
        let through = features.get(&request.second.member.producer);
        let kept = next.node(node).is_some()
            && next.member(member).is_some()
            && through.is_some_and(|t| next.member(*t).is_some());
        if !kept {
            let removal = remove_profile_connection_edits(&doc, id)?;
            doc = doc.edited(&removal)?;
            edits.extend(removal);
        }
    }
    Ok(edits)
}

/// Mutations that make a frame's fastener connections match its slot-profile
/// nodes, computed on `candidate`, the document after the frame edit. A
/// connection whose request is unchanged keeps its identity and Parts.
pub(super) fn fastener_edits(
    candidate: &Document,
    parameters: &EvaluatedParameters,
    frame: EntityId,
) -> Result<(Vec<Mutation>, Vec<CreatedBody>), CommandError> {
    let definition = read_frame(candidate, frame)?;
    let mut members = BTreeMap::new();
    for (member, feature) in frame_member_features(candidate, frame) {
        let source = read_member(candidate, feature)?;
        let segment = frame_member_path(candidate, parameters, frame, member)?;
        members.insert(
            member,
            resolve_member(candidate, parameters, &source, segment)?,
        );
    }
    let mut wanted = BTreeMap::new();
    for node in &definition.nodes {
        let Ok(Some(butts)) = slot_butts(candidate, &definition, node.id, &members) else {
            continue;
        };
        for butt in butts {
            if let Ok(Some(kind)) = slot_fastener(
                candidate,
                parameters,
                frame,
                &definition,
                node.id,
                &butt,
                &members,
            ) {
                wanted.insert(
                    (node.id, butt.member),
                    frame_fastener_request(candidate, frame, node.id, &butt, kind)?,
                );
            }
        }
    }
    let same = |a: &ProfileConnectionRequest, b: &ProfileConnectionRequest| {
        a.kind == b.kind
            && a.first == b.first
            && a.second == b.second
            && a.nut == b.nut
            && a.frame_node == b.frame_node
    };
    let mut doc = candidate.clone();
    let mut edits = vec![];
    let mut outputs = vec![];
    for (key, id) in frame_fastener_connections(candidate, frame) {
        let request = read_profile_connection_request(candidate, id)?;
        if wanted.get(&key).is_some_and(|w| same(w, &request)) {
            wanted.remove(&key);
            continue;
        }
        let removal = remove_profile_connection_edits(&doc, id)?;
        doc = doc.edited(&removal)?;
        edits.extend(removal);
    }
    for request in wanted.values() {
        let (created, parts) = profile_connection_edits(&doc, parameters, request)?;
        doc = doc.edited(&created)?;
        edits.extend(created);
        outputs.extend(parts);
    }
    Ok((edits, outputs))
}

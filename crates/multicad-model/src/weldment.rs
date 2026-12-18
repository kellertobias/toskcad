//! Weldment members: the profile section swept along the member axis
//! as an exact prism (hollow sections keep their wall), and member cut
//! records measured from each member Part's final solid in its member frame.
use crate::{GeometryBackend, Model, ModelError, error};
use multicad_core::{
    document::{Document, DocumentError, EntityData, EntityId},
    materials::{self, ProfileShape},
    model::{
        self, ConnectionKind, EndCut, EndTreatment, MemberDefinition, MemberEnd, MemberFrame,
        MemberPath, PathSegment, ResolvedConnection, ResolvedMember, SectionEdge, SectionLoop,
    },
    parameters::EvaluatedParameters,
    references::Origin,
    sketch::{Frame, Geometry},
};
use multicad_kernel::{
    BooleanOperation, CopedTube, CopedTubeNames, CurvedEdge2d, CurvedProfile, GeometryErrorKind,
    GeometryPolicy, PlaneFrame, PrismCopedTube, RigidTransform, RoundedPrism, Solid,
};
use multicad_precision::PortableMath as _;
use multicad_solver::SketchEvaluationContext;
use std::collections::BTreeMap;

const TOLERANCE_MM: f64 = 1e-3;

/// Solved sketch-line paths, evaluated once per sketch per compile.
pub(crate) struct Paths<'a> {
    context: &'a SketchEvaluationContext<'a>,
    sketches: BTreeMap<EntityId, (Frame, Vec<Geometry>)>,
}
impl<'a> Paths<'a> {
    pub(crate) fn new(context: &'a SketchEvaluationContext<'a>) -> Self {
        Self {
            context,
            sketches: BTreeMap::new(),
        }
    }
    /// The solved world segment of a member path.
    pub(crate) fn segment(
        &mut self,
        member: &MemberDefinition,
        owner: EntityId,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<PathSegment, ModelError> {
        let (sketch, line) = match &member.path {
            MemberPath::SketchLine { sketch, line } => (*sketch, *line),
            MemberPath::FrameMember { frame, member } => {
                return model::frame_member_path(
                    self.context.document(),
                    self.context.parameters(),
                    *frame,
                    *member,
                )
                .map_err(|e| error(Some(owner), e));
            }
            path => {
                return model::point_path(path, self.context.parameters())
                    .map_err(|e| error(Some(owner), e))?
                    .ok_or_else(|| error(Some(owner), "Member path is not a point pair"));
            }
        };
        if let std::collections::btree_map::Entry::Vacant(entry) = self.sketches.entry(sketch) {
            let evaluated = self
                .context
                .evaluate(sketch, None, interrupt)
                .map_err(|e| error(Some(owner), format!("Member path sketch: {e}")))?;
            let geometry = evaluated
                .geometry()
                .map_err(|e| error(Some(owner), format!("Member path sketch: {e}")))?;
            entry.insert((evaluated.frame, geometry));
        }
        let (frame, geometry) = &self.sketches[&sketch];
        let found = geometry.iter().find_map(|g| match g {
            Geometry::Line { id, a, b } if *id == line => Some((*a, *b)),
            _ => None,
        });
        let (a, b) = found.ok_or_else(|| {
            error(
                Some(owner),
                "The member's sketch line no longer exists or is not a line; choose another path",
            )
        })?;
        Ok(PathSegment {
            start: frame.point(a),
            end: frame.point(b),
            reference: Some(frame.n),
        })
    }
}

fn edges(section_loop: &SectionLoop) -> Vec<CurvedEdge2d> {
    match section_loop {
        SectionLoop::Polygon(points) => (0..points.len())
            .map(|i| CurvedEdge2d::Line {
                a: points[i],
                b: points[(i + 1) % points.len()],
            })
            .collect(),
        SectionLoop::Curved(edges) => edges
            .iter()
            .map(|edge| match *edge {
                SectionEdge::Line { a, b } => CurvedEdge2d::Line { a, b },
                SectionEdge::Arc {
                    center,
                    a,
                    b,
                    clockwise,
                } => CurvedEdge2d::Arc {
                    center,
                    a,
                    b,
                    clockwise,
                },
            })
            .collect(),
        SectionLoop::Circle { center, radius_mm } => vec![CurvedEdge2d::Circle {
            center: *center,
            radius_mm: *radius_mm,
        }],
    }
}
/// The member section placed at axial distance `s` from the path start.
/// With `envelope`, the solid outside grown by that clearance, without the
/// bore; otherwise the real section with its holes.
pub(crate) fn section_profile(
    member: &ResolvedMember,
    s: f64,
    envelope: Option<f64>,
) -> CurvedProfile {
    let holes = match envelope {
        None => member.section.holes().iter().map(edges).collect(),
        Some(_) => vec![],
    };
    CurvedProfile {
        frame: PlaneFrame {
            origin: member.section_origin(s),
            u: member.frame.x,
            v: member.frame.y,
        },
        outer: edges(&member.section.outer(envelope.unwrap_or(0.))),
        holes,
    }
}
/// The outline a cope removes from a branch, at the receiving member's
/// start: its outside grown by the gap, or for a channel, T or I/H member
/// that outside swept away from the branch (`normal` points to it) to the
/// member's far side, so the branch is fitted into openings (CAD-444).
fn cope_profile(partner: &ResolvedMember, grow_mm: f64, normal: [f64; 3]) -> CurvedProfile {
    let start = partner.start_offset_mm();
    let mut profile = section_profile(partner, start, Some(grow_mm));
    if partner.section.is_open_section() {
        let toward = [dot(normal, partner.frame.x), dot(normal, partner.frame.y)];
        if let Some(outline) = partner.section.shadow(grow_mm, toward) {
            profile.outer = (0..outline.len())
                .map(|i| CurvedEdge2d::Line {
                    a: outline[i],
                    b: outline[(i + 1) % outline.len()],
                })
                .collect();
        }
    }
    profile
}
fn origins(
    owner: EntityId,
    member: &ResolvedMember,
    profile: &CurvedProfile,
    prefix: &str,
) -> Vec<Origin> {
    let outer = (0..profile.outer.len()).map(|i| {
        member.section.slotted_outer_role(i).map_or_else(
            || format!("{prefix}.outer.{i}"),
            |role| format!("{prefix}.{role}"),
        )
    });
    let inner = profile
        .holes
        .iter()
        .flatten()
        .enumerate()
        .map(|(i, _)| format!("{prefix}.inner.{i}"));
    outer
        .chain(inner)
        .map(|role| Origin {
            source: owner,
            role,
        })
        .collect()
}
/// An exact prism of the member section from axial distance `from` over
/// `length` along the axis.
pub(crate) fn prism(
    member: &ResolvedMember,
    from: f64,
    length: f64,
    envelope: Option<f64>,
    owner: EntityId,
    prefix: &str,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let profile = section_profile(member, from, envelope);
    Solid::extrude_curved_profile_vector_named(
        &profile,
        member.frame.axis.map(|a| a * length),
        owner,
        &origins(owner, member, &profile, prefix),
        policy,
    )
    .map_err(|e| error(Some(owner), e))
}

/// Resolve a member feature with its solved path.
pub(crate) fn resolve(
    document: &Document,
    parameters: &EvaluatedParameters,
    feature: EntityId,
    paths: &mut Paths,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<ResolvedMember, ModelError> {
    let e = |e: DocumentError| error(Some(feature), e);
    let source = model::read_member(document, feature).map_err(e)?;
    let segment = paths.segment(&source, feature, interrupt)?;
    model::resolve_member(document, parameters, &source, segment).map_err(e)
}

/// One connection treating an end of a member.
#[derive(Clone, Debug)]
pub(crate) struct Joint {
    pub connection: EntityId,
    pub partner: EntityId,
    pub partner_member: ResolvedMember,
    pub resolved: ResolvedConnection,
    pub treatment: EndTreatment,
    /// Keep a standalone mitre inside this member's authored stock.
    pub trim_to_stock: bool,
    /// A frame cut made in addition to the other cuts at the same end.
    pub stacked: bool,
    /// Weld preparation bevelling this cut end (CAD-444).
    pub prep: Option<model::ResolvedPrep>,
}
/// A slot a tab-and-slot joint cuts through this member's wall, with the
/// connection or frame that makes it.
pub(crate) type Slot = (EntityId, model::SlotHole);
/// Every connection that cuts an end of the member Part `part`, and the
/// slots tab-and-slot joints cut through it (CAD-444). Two connections
/// cutting the same end are refused.
pub(crate) fn joints_with_slots(
    document: &Document,
    parameters: &EvaluatedParameters,
    part: EntityId,
    member: &ResolvedMember,
    other: &mut dyn FnMut(EntityId) -> Result<ResolvedMember, ModelError>,
) -> Result<(Vec<Joint>, Vec<Slot>), ModelError> {
    let mut out: Vec<Joint> = vec![];
    let mut slots: Vec<Slot> = vec![];
    for (id, connection) in
        model::member_connections(document, part).map_err(|e| error(Some(part), e))?
    {
        let e = |e: DocumentError| error(Some(id), e);
        let index = usize::from(connection.members[1] == part);
        let partner = connection.members[1 - index];
        let feature = model::member_feature(document, partner).ok_or_else(|| {
            error(
                Some(id),
                "The connected Part is no longer a weldment member",
            )
        })?;
        // End cuts are built before this part's Move/rotate features.
        // Express both members in that same local frame, including roll.
        let own = model::member_feature(document, part)
            .ok_or_else(|| error(Some(id), "Missing joint member"))?;
        let local = model::panel_pose_after(document, parameters, part, own)
            .and_then(|pose| pose.inverse())
            .map_err(e)?;
        let relative = model::panel_pose_after(document, parameters, partner, feature)
            .and_then(|pose| pose.then(local))
            .map_err(e)?;
        let partner_member = other(feature)?.transformed(relative);
        if member.section.is_item_line_8_40x40() || partner_member.section.is_item_line_8_40x40() {
            return Err(error(
                Some(id),
                "Slotted extrusion members use Mechanical profile connectors; welded end cuts are unavailable",
            ));
        }
        let gap = connection.gap_mm(parameters).map_err(e)?;
        let (a, b) = if index == 0 {
            (member, &partner_member)
        } else {
            (&partner_member, member)
        };
        let resolved = connection.resolve(a, b, gap).map_err(e)?;
        if index == 1 && connection.kind == ConnectionKind::TabSlot {
            for hole in model::tab_slot_holes(a, b, gap).map_err(e)? {
                slots.push((id, hole));
            }
        }
        let Some(treatment) = resolved.treatments[index] else {
            continue;
        };
        if let Some(previous) = out.iter().find(|j| j.treatment.end == treatment.end) {
            let name = |id: EntityId| document.get(id).map_or("".into(), |e| e.name.clone());
            return Err(error(
                Some(id),
                format!(
                    "{} and {} both cut the {:?} end of {}; remove one connection",
                    name(previous.connection),
                    name(id),
                    treatment.end,
                    name(part)
                )
                .replace("Start end", "start")
                .replace("End end", "end"),
            ));
        }
        out.push(Joint {
            connection: id,
            partner,
            partner_member,
            resolved,
            treatment,
            trim_to_stock: connection.trim_to_stock,
            stacked: false,
            prep: None,
        });
    }
    frame_joints(
        document, parameters, part, member, other, &mut out, &mut slots,
    )?;
    Ok((out, slots))
}
/// Joints derived at the nodes of the member's frame (CAD-439). Each node's
/// pair goes through the same builders as a stored connection; the frame
/// is the joint's source. Where two derived joints cut the same end, the
/// cut that keeps more of the member wins: at a corner holding a through
/// leg, every rail's butt asks the leg to cover it, and the farthest cover
/// covers them all.
fn frame_joints(
    document: &Document,
    parameters: &EvaluatedParameters,
    part: EntityId,
    member: &ResolvedMember,
    other: &mut dyn FnMut(EntityId) -> Result<ResolvedMember, ModelError>,
    out: &mut Vec<Joint>,
    slots: &mut Vec<Slot>,
) -> Result<(), ModelError> {
    let Some(feature) = model::member_feature(document, part) else {
        return Ok(());
    };
    let source = model::read_member(document, feature).map_err(|e| error(Some(part), e))?;
    let MemberPath::FrameMember {
        frame,
        member: this,
    } = source.path
    else {
        return Ok(());
    };
    let e = |e: DocumentError| error(Some(frame), e);
    let definition = model::read_frame(document, frame).map_err(e)?;
    // Resolve every member meeting this member's nodes.
    let m = definition
        .member(this)
        .ok_or_else(|| error(Some(frame), "This member was removed from its frame"))?;
    let nodes = [m.start, m.end];
    let mut resolved: BTreeMap<EntityId, ResolvedMember> = BTreeMap::new();
    let mut parts: BTreeMap<EntityId, EntityId> = BTreeMap::new();
    let stations: Vec<EntityId> = definition
        .nodes
        .iter()
        .filter_map(|n| match n.position {
            model::NodePosition::Along { member: on, .. } if on == this => Some(n.id),
            _ => None,
        })
        .collect();
    for (id, feature) in model::frame_member_features(document, frame) {
        let Some(fm) = definition.member(id) else {
            continue;
        };
        let touches = [fm.start, fm.end]
            .iter()
            .any(|n| nodes.contains(n) || stations.contains(n))
            || definition.nodes.iter().any(|n| {
                matches!(n.position, model::NodePosition::Along { member: on, .. } if on == id)
                    && nodes.contains(&n.id)
            });
        if !touches && id != this {
            continue;
        }
        let r = if id == this {
            member.clone()
        } else {
            other(feature)?
        };
        let body = model::read_member(document, feature)
            .map_err(e)?
            .output
            .body;
        parts.insert(id, body);
        resolved.insert(id, r);
    }
    // Slot-profile nodes butt with fasteners and cut nothing here; their
    // ends moved when the members resolved (CAD-442). A node that cannot
    // be built is refused with the reason.
    let text = |err: DocumentError| match err {
        DocumentError::Invalid(m) => m,
        other => other.to_string(),
    };
    for node in nodes.iter().chain(&stations) {
        let butts = model::slot_butts(document, &definition, *node, &resolved)
            .map_err(|err| error(Some(frame), format!("At a frame node: {}", text(err))))?;
        for butt in butts.iter().flatten() {
            if butt.member == this || butt.through == this {
                model::slot_fastener(
                    document,
                    parameters,
                    frame,
                    &definition,
                    *node,
                    butt,
                    &resolved,
                )
                .map_err(|err| error(Some(frame), format!("At a frame node: {}", text(err))))?;
            }
        }
    }
    let pairs =
        model::frame_pairs(document, &definition, parameters, &resolved, Some(this)).map_err(e)?;
    for pair in pairs {
        let Some(index) = pair.members.iter().position(|m| *m == this) else {
            continue;
        };
        if index == 1
            && matches!(
                pair.cuts,
                model::PairCuts::FirstOnly | model::PairCuts::FirstOnlyAdds
            )
        {
            continue;
        }
        let adds = index == 0
            && matches!(
                pair.cuts,
                model::PairCuts::FirstAdds | model::PairCuts::FirstOnlyAdds
            );
        let partner_id = pair.members[1 - index];
        let (a, b) = (&resolved[&pair.members[0]], &resolved[&pair.members[1]]);
        if a.section.is_item_line_8_40x40() || b.section.is_item_line_8_40x40() {
            return Err(error(
                Some(frame),
                "Slotted extrusion frame nodes use Mechanical profile connectors; welded end cuts are unavailable",
            ));
        }
        let joined =
            model::resolve_frame_connection(pair.kind, a, b, pair.gap_mm).map_err(|err| {
                error(
                    Some(frame),
                    format!(
                        "At a frame node ({} joint): {}",
                        pair.kind.label(),
                        match err {
                            DocumentError::Invalid(m) => m,
                            other => other.to_string(),
                        }
                    ),
                )
            })?;
        if index == 1 && pair.kind == ConnectionKind::TabSlot {
            for hole in model::tab_slot_holes(a, b, pair.gap_mm).map_err(e)? {
                slots.push((frame, hole));
            }
        }
        let Some(treatment) = joined.treatments[index] else {
            continue;
        };
        let prep = model::pair_prep(&definition, parameters, &pair, index).map_err(e)?;
        let joint = Joint {
            connection: frame,
            partner: parts[&partner_id],
            partner_member: resolved[&partner_id].clone(),
            resolved: joined,
            treatment,
            trim_to_stock: false,
            stacked: adds,
            prep,
        };
        match out
            .iter()
            .position(|j| !j.stacked && j.treatment.end == treatment.end)
        {
            _ if adds => out.push(joint),
            None => out.push(joint),
            Some(i) => {
                let reach = |j: &Joint| match j.treatment.cut {
                    model::EndCut::Plane { point, .. } => Some(member.axial(point)),
                    model::EndCut::Cope { .. }
                    | model::EndCut::Notch { .. }
                    | model::EndCut::Tabbed { .. } => None,
                };
                let longer = match (reach(&out[i]), reach(&joint), treatment.end) {
                    (Some(old), Some(new), model::MemberEnd::End) => new > old,
                    (Some(old), Some(new), model::MemberEnd::Start) => new < old,
                    _ => {
                        return Err(error(
                            Some(frame),
                            "Two frame joints cope or notch the same member end; choose which member runs through",
                        ));
                    }
                };
                if out[i].connection != frame {
                    return Err(error(
                        Some(frame),
                        "A stored connection and a frame node both cut the same member end; remove the connection",
                    ));
                }
                if longer {
                    out[i] = joint;
                }
            }
        }
    }
    Ok(())
}
fn diagonal(m: &ResolvedMember) -> f64 {
    m.section.width_mm.portable_hypot(m.section.height_mm)
}
fn plane_frame(point: [f64; 3], normal: [f64; 3]) -> PlaneFrame {
    let seed = if normal[0].abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let d = dot(seed, normal);
    let u = [
        seed[0] - normal[0] * d,
        seed[1] - normal[1] * d,
        seed[2] - normal[2] * d,
    ];
    let len = dot(u, u).sqrt();
    let u = u.map(|c| c / len);
    let v = [
        normal[1] * u[2] - normal[2] * u[1],
        normal[2] * u[0] - normal[0] * u[2],
        normal[0] * u[1] - normal[1] * u[0],
    ];
    PlaneFrame {
        origin: point,
        u,
        v,
    }
}

/// Remove the half-space behind a plane: material on the side `normal`
/// points to is kept.
fn cut_plane(
    solid: Solid,
    point: [f64; 3],
    normal: [f64; 3],
    size: f64,
    owner: EntityId,
    role: &str,
    policy: GeometryPolicy,
) -> Result<Option<Solid>, ModelError> {
    let corners = [[-size, -size], [size, -size], [size, size], [-size, size]];
    let profile = CurvedProfile {
        frame: plane_frame(point, normal),
        outer: (0..4)
            .map(|i| CurvedEdge2d::Line {
                a: corners[i],
                b: corners[(i + 1) % 4],
            })
            .collect(),
        holes: vec![],
    };
    let origins: Vec<_> = (0..4)
        .map(|i| Origin {
            source: owner,
            role: format!("{role}.side.{i}"),
        })
        .collect();
    let displacement = normal.map(|n| -n * size);
    let tool = if solid.uses_rust_geometry() {
        Solid::rust_extrude_linear_named(&profile, displacement, 0., owner, &origins, policy)
    } else {
        Solid::extrude_curved_profile_vector_named(&profile, displacement, owner, &origins, policy)
    }
    .map_err(|e| error(Some(owner), e))?;
    solid
        .boolean(&tool, BooleanOperation::Subtract, policy)
        .map_err(|e| error(Some(owner), e))
}

/// The bevel planes of a prepared plane cut (CAD-444), each keeping the
/// side its normal points to. Every straight outside wall of the section is
/// chamfered: the bevel plane contains the root line, which lies in the cut
/// plane `wall − land` inside the wall's outer face, and leans `angle` from
/// the cut plane away from that face.
pub(crate) fn bevel_planes(
    member: &ResolvedMember,
    point: [f64; 3],
    normal: [f64; 3],
    prep: &model::ResolvedPrep,
) -> Vec<([f64; 3], [f64; 3])> {
    let section = &member.section;
    let depth = section.wall_mm.unwrap_or(0.) - prep.land_mm;
    let (w, h) = (section.width_mm, section.height_mm);
    let corners = [[0., 0.], [w, 0.], [w, h], [0., h]];
    let (sin, cos) = (
        prep.angle_deg.to_radians().portable_sin(),
        prep.angle_deg.to_radians().portable_cos(),
    );
    let s = member.axial(point);
    (0..4)
        .filter_map(|i| {
            let (q0, q1) = (corners[i], corners[(i + 1) % 4]);
            let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
            let length = dx.portable_hypot(dy);
            let outward = add(
                scale(member.frame.x, dy / length),
                scale(member.frame.y, -dx / length),
            );
            let along = sub(outward, scale(normal, dot(outward, normal)));
            let along = scale(along, 1. / dot(along, along).sqrt());
            let face = member.point(q0, s);
            let lambda = (-depth - dot(sub(point, face), outward)) / dot(along, outward);
            let root = add(point, scale(along, lambda));
            let bevel = sub(scale(normal, cos), scale(along, sin));
            (depth > 0.).then_some((root, bevel))
        })
        .collect()
}
/// Bevel a joint's prepared cut end.
fn bevel(
    solid: Solid,
    member: &ResolvedMember,
    joint: &Joint,
    size: f64,
    id: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let (Some(prep), EndCut::Plane { point, normal }) = (&joint.prep, joint.treatment.cut) else {
        return Ok(solid);
    };
    let mut solid = solid;
    for (i, (root, bevel)) in bevel_planes(member, point, normal, prep)
        .into_iter()
        .enumerate()
    {
        let role = format!("connection.{}.bevel.{i}", joint.connection);
        solid = cut_plane(solid, root, bevel, size, id, &role, policy)?.ok_or_else(|| {
            error(
                Some(joint.connection),
                "The weld preparation removes the whole member",
            )
        })?;
    }
    Ok(solid)
}

/// Remove the quarter-space behind `corner` along `normal` and beyond it
/// along `across` (a notch): a box of edge `size` on that corner edge.
#[allow(clippy::too_many_arguments)]
fn cut_notch(
    solid: Solid,
    corner: [f64; 3],
    normal: [f64; 3],
    across: [f64; 3],
    size: f64,
    owner: EntityId,
    role: &str,
    policy: GeometryPolicy,
) -> Result<Option<Solid>, ModelError> {
    let along = normal.map(|c| -c);
    let edge = [
        along[1] * across[2] - along[2] * across[1],
        along[2] * across[0] - along[0] * across[2],
        along[0] * across[1] - along[1] * across[0],
    ];
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: sub(corner, scale(edge, size)),
            u: along,
            v: across,
        },
        outer: [[0., 0.], [size, 0.], [size, size], [0., size]]
            .iter()
            .zip([[size, 0.], [size, size], [0., size], [0., 0.]])
            .map(|(a, b)| CurvedEdge2d::Line { a: *a, b })
            .collect(),
        holes: vec![],
    };
    let origins: Vec<_> = (0..4)
        .map(|i| Origin {
            source: owner,
            role: format!("{role}.side.{i}"),
        })
        .collect();
    let displacement = scale(edge, 2. * size);
    let tool = if solid.uses_rust_geometry() {
        Solid::rust_extrude_linear_named(&profile, displacement, 0., owner, &origins, policy)
    } else {
        Solid::extrude_curved_profile_vector_named(&profile, displacement, owner, &origins, policy)
    }
    .map_err(|e| error(Some(owner), e))?;
    solid
        .boolean(&tool, BooleanOperation::Subtract, policy)
        .map_err(|e| error(Some(owner), e))
}

fn rust_member(
    member: &ResolvedMember,
    joints: &[Joint],
    id: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let from = member.start_offset_mm();
    let mut stations = [from, from + member.length_mm()];
    let mut miters = [None; 2];
    let shared_end = joints.iter().enumerate().any(|(i, a)| {
        joints[i + 1..]
            .iter()
            .any(|b| b.treatment.end == a.treatment.end)
    });
    if shared_end || joints.iter().any(|j| j.prep.is_some()) {
        // Several cuts on one end, or a bevelled end: clip the stock by
        // each in turn.
        return rust_clipped_member(member, joints, id, policy);
    }
    for joint in joints {
        let EndCut::Plane { point, normal } = joint.treatment.cut else {
            return rust_clipped_member(member, joints, id, policy);
        };
        let end = usize::from(joint.treatment.end == MemberEnd::End);
        // A mitre, or any other plane cut not square to the axis (a frame
        // butt onto a face at an angle, CAD-453), ends the sweep on its
        // plane; a square cut is a station along the axis.
        let square = dot(normal, member.frame.axis).abs() >= 1. - 1e-12;
        if joint.treatment.kind == ConnectionKind::Miter || !square {
            miters[end] = Some((joint.connection, plane_frame(point, normal)));
        } else {
            stations[end] = member.axial(point);
        }
    }
    let profile = section_profile(member, stations[0], None);
    let origins = origins(id, member, &profile, "member");
    let straight = std::iter::once(&profile.outer)
        .chain(&profile.holes)
        .flatten()
        .all(|edge| matches!(edge, CurvedEdge2d::Line { .. }));
    let Some((connection, _)) = miters.iter().flatten().next().copied() else {
        let height = stations[1] - stations[0];
        if height <= 0. {
            return Err(error(
                Some(joints.first().map_or(id, |joint| joint.connection)),
                "Connection cuts leave no member between the end planes",
            ));
        }
        if straight {
            return Solid::rust_extrude_linear_named(
                &profile,
                member.frame.axis.map(|component| component * height),
                0.,
                id,
                &origins,
                policy,
            )
            .map_err(|cause| error(Some(id), cause));
        }
        return crate::rust_backend::stock_profile(id, &profile, &origins, height, policy);
    };
    // A rounded-corner rectangular section, and a standard-size channel or
    // I/H section with its root and toe radii (CAD-445), is lines and arcs:
    // the authored plane sweep keeps each arc as an exact cylinder trimmed
    // by the mitre plane (an ellipse arc), so the cut face stays planar.
    let mitred = joints
        .iter()
        .any(|joint| joint.treatment.kind == ConnectionKind::Miter);
    if mitred
        && !straight
        && !is_rounded_rectangle(&member.section)
        && member.section.standard.is_none()
    {
        return Err(error(
            Some(connection),
            "Rust weldment miters require a straight-sided section",
        ));
    }
    let planes = std::array::from_fn(|end| {
        miters[end].map_or_else(
            || PlaneFrame {
                origin: member.section_origin(stations[end]),
                ..profile.frame
            },
            |(_, plane)| plane,
        )
    });
    let trimmed = Solid::rust_extrude_between_planes_named(
        &profile,
        member.frame.axis,
        planes,
        id,
        &origins,
        policy,
    );
    match trimmed {
        Ok(solid) => Ok(solid),
        Err(cause) if cause.kind == GeometryErrorKind::Input => {
            // A short member can lose part of its section after the first
            // miter. A generator-preserving sweep cannot represent that
            // intermediate shape; clip the actual extended stock instead.
            rust_clipped_member(member, joints, id, policy)
        }
        Err(cause) => Err(error(Some(connection), cause)),
    }
}

fn cut_stock_extent(member: &ResolvedMember, joints: &[Joint]) -> (f64, f64, f64) {
    let mut from = member.start_offset_mm();
    let mut to = from + member.length_mm();
    let mut size = member.length_mm() + diagonal(member);
    for joint in joints {
        let sin = (joint.resolved.angle_deg.to_radians().portable_sin()).max(0.25);
        let margin = 2. * (diagonal(member) + diagonal(&joint.partner_member)) / sin
            + joint.resolved.gap_mm
            + 1.;
        if !joint.trim_to_stock {
            match joint.treatment.end {
                MemberEnd::Start => from = from.min(-margin),
                MemberEnd::End => to = to.max(member.path_length_mm + margin),
            }
        }
        size = size.max(joint.partner_member.length_mm() + 4. * margin);
    }
    (from, to, 2. * size + 100.)
}

/// The center and radius of a profile loop that is one full circle.
fn circle(profile: &CurvedProfile, edges: &[CurvedEdge2d]) -> Option<([f64; 3], f64)> {
    let [CurvedEdge2d::Circle { center, radius_mm }] = edges else {
        return None;
    };
    let f = &profile.frame;
    let world = std::array::from_fn(|i| f.origin[i] + center[0] * f.u[i] + center[1] * f.v[i]);
    Some((world, *radius_mm))
}

/// A round hollow branch with one cope onto a round receiving member and a
/// square far end: the exact fish-mouth boundary. `None` leaves every other
/// case to the clipped stock.
fn rust_round_cope(
    member: &ResolvedMember,
    joints: &[Joint],
    id: EntityId,
    policy: GeometryPolicy,
) -> Option<Result<Solid, ModelError>> {
    let [joint] = joints else {
        return None;
    };
    let EndCut::Cope { grow_mm, .. } = joint.treatment.cut else {
        return None;
    };
    let partner = &joint.partner_member;
    let from = member.start_offset_mm();
    let to = from + member.length_mm();
    let profile = section_profile(member, from, None);
    let (center, outer) = circle(&profile, &profile.outer)?;
    let [hole] = profile.holes.as_slice() else {
        return None;
    };
    let (hole_center, inner) = circle(&profile, hole)?;
    let envelope = section_profile(partner, partner.start_offset_mm(), Some(grow_mm));
    let (point, radius) = circle(&envelope, &envelope.outer)?;
    let magnitude = center
        .into_iter()
        .chain(point)
        .map(f64::abs)
        .fold(outer.max(radius), f64::max);
    let rounding = 64. * f64::EPSILON * magnitude;
    if distance(center, hole_center) > rounding {
        return None;
    }
    // Where the branch axis meets the receiving axis.
    let (a, b) = (member.frame.axis, partner.frame.axis);
    let w = sub(point, center);
    let (ab, aw, bw) = (dot(a, b), dot(a, w), dot(b, w));
    let denominator = 1. - ab * ab;
    if denominator <= 1e-6 {
        return None;
    }
    let s = (aw - ab * bw) / denominator;
    let u = (ab * aw - bw) / denominator;
    let on_branch = add(center, scale(a, s));
    if distance(on_branch, add(point, scale(b, u))) > rounding {
        return None;
    }
    // The finite envelope must span all the material the cope removes:
    // between the plane through the receiving axis and the saddle, that
    // material projects onto the receiving axis within
    // (R + |cos| Rc) / sin of the axes' meeting point.
    let sin = denominator.sqrt();
    let reach = (outer + ab.abs() * radius) / sin + policy.linear_tolerance_mm;
    // At an L corner the receiver runs on past the joint by exactly that
    // reach (plus the gap), so that side is covered by construction.
    let extended = joint
        .resolved
        .treatments
        .iter()
        .flatten()
        .find(|t| !t.terminates && t.kind == ConnectionKind::Cope)
        .map(|t| t.end);
    let along = partner.axial(on_branch);
    let span = partner.start_offset_mm();
    if (extended != Some(MemberEnd::Start) && along - reach < span)
        || (extended != Some(MemberEnd::End) && along + reach > span + partner.length_mm())
    {
        return None;
    }
    let (axis, length) = match joint.treatment.end {
        MemberEnd::Start => (a, to - from - s),
        MemberEnd::End => (scale(a, -1.), s - (to - from)),
    };
    let tube = CopedTube {
        origin_mm: on_branch,
        axis,
        outer_radius_mm: outer,
        inner_radius_mm: inner,
        length_mm: length,
        envelope_axis: b,
        envelope_radius_mm: radius,
    };
    let roles = origins(id, member, &profile, "member");
    let [outer_role, inner_role] = [&roles[0], &roles[1]];
    let role = |role: String| Origin { source: id, role };
    let names = CopedTubeNames {
        outer: outer_role.clone(),
        inner: inner_role.clone(),
        end: role(match joint.treatment.end {
            MemberEnd::Start => "member.end".into(),
            MemberEnd::End => "member.start".into(),
        }),
        saddle: role(format!("connection.{}.cope", joint.connection)),
    };
    Some(
        Solid::rust_coped_round_tube(&tube, &names, id, policy)
            .map_err(|cause| error(Some(joint.connection), cause)),
    )
}

/// A rectangular parametric section (bar or tube) with rounded corners.
fn is_rounded_rectangle(section: &model::ProfileSection) -> bool {
    section.shape == ProfileShape::Rectangular
        && !section.is_sketch()
        && section.corner_radius_mm.is_some()
}

/// A round branch with one cope onto a rounded-corner rectangular member,
/// where the branch meets only one flat face of the grown receiving
/// outside. The receiving outside is convex and that face is a supporting
/// plane of it, so the exact cope is the branch terminated by the face
/// plane: everything beyond the face is outside the receiving member, and
/// everything between the face and the cope plane lies over the flat part
/// of the face, inside the receiving member. `None` leaves every other case
/// to the clipped stock.
fn rust_flat_face_cope(
    member: &ResolvedMember,
    joints: &[Joint],
    id: EntityId,
    policy: GeometryPolicy,
) -> Option<Result<Solid, ModelError>> {
    let [joint] = joints else {
        return None;
    };
    let EndCut::Cope {
        grow_mm,
        point: cope_point,
        normal,
    } = joint.treatment.cut
    else {
        return None;
    };
    let partner = &joint.partner_member;
    if !is_rounded_rectangle(&partner.section) {
        return None;
    }
    let from = member.start_offset_mm();
    let to = from + member.length_mm();
    let profile = section_profile(member, from, None);
    let (center, radius) = circle(&profile, &profile.outer)?;
    if !profile
        .holes
        .iter()
        .all(|hole| circle(&profile, hole).is_some())
    {
        return None;
    }
    let corner = partner.section.corner_radius_mm?;
    let (width, height) = (partner.section.width_mm, partner.section.height_mm);
    let (x, y) = (partner.frame.x, partner.frame.y);
    // The face the branch meets: its outward normal is the cope normal,
    // which must be one of the receiving section axes.
    let square = 1. - 1e-12;
    let (face, along, extent) = if dot(normal, x).abs() >= square {
        let at = if dot(normal, x) > 0. {
            width + grow_mm
        } else {
            -grow_mm
        };
        ([at, 0.], y, height)
    } else if dot(normal, y).abs() >= square {
        let at = if dot(normal, y) > 0. {
            height + grow_mm
        } else {
            -grow_mm
        };
        ([0., at], x, width)
    } else {
        return None;
    };
    let face_point = partner.point(face, 0.);
    let axis = member.frame.axis;
    let magnitude = center
        .into_iter()
        .chain(face_point)
        .map(f64::abs)
        .fold(radius.max(extent), f64::max);
    let rounding = 64. * f64::EPSILON * magnitude;
    // The branch axis has no component along the face, across the
    // receiving axis, so the branch spans exactly its radius there.
    if dot(axis, along).abs() > 1e-12 {
        return None;
    }
    let lateral = dot(sub(center, partner.section_origin(0.)), along);
    // The grown corner arcs (radius r + g about the stock corner centres)
    // leave the flat part of the face between r and extent − r.
    if lateral - radius < corner - rounding || lateral + radius > extent - corner + rounding {
        return None;
    }
    // Along the receiving axis, the removed material lies between the
    // branch's sections on the face and on the cope plane: ellipses with a
    // semi-axis of radius / |cos| along the receiving axis.
    let crossing = dot(axis, normal);
    if crossing.abs() <= 1e-6 {
        return None;
    }
    let reach = radius / crossing.abs() + policy.linear_tolerance_mm;
    let axial = |plane: [f64; 3]| {
        let s = dot(sub(plane, center), normal) / crossing;
        partner.axial(add(center, scale(axis, s)))
    };
    let (a, b) = (axial(face_point), axial(cope_point));
    let span = partner.start_offset_mm();
    if a.min(b) - reach < span || a.max(b) + reach > span + partner.length_mm() {
        return None;
    }
    let face_plane = plane_frame(face_point, normal);
    let planes = match joint.treatment.end {
        MemberEnd::Start => [
            face_plane,
            PlaneFrame {
                origin: member.section_origin(to),
                ..profile.frame
            },
        ],
        MemberEnd::End => [profile.frame, face_plane],
    };
    Some(
        Solid::rust_extrude_between_planes_named(
            &profile,
            axis,
            planes,
            id,
            &origins(id, member, &profile, "member"),
            policy,
        )
        .map_err(|cause| error(Some(joint.connection), cause)),
    )
}

/// A round branch with one cope onto a rounded-corner rectangular member
/// that does not fit one flat face: it reaches the corner arcs, or it is
/// aimed toward a corner. The kernel fits the branch exactly to the grown
/// receiving outside, its flats and corner cylinders. The stock's coped end
/// must lie inside that outside, so the cope only removes material, and all
/// of the removed material must lie within the receiving member's length.
/// `None` leaves every other case to the clipped stock.
fn rust_prism_cope(
    member: &ResolvedMember,
    joints: &[Joint],
    id: EntityId,
    policy: GeometryPolicy,
) -> Option<Result<Solid, ModelError>> {
    let [joint] = joints else {
        return None;
    };
    let EndCut::Cope { grow_mm, .. } = joint.treatment.cut else {
        return None;
    };
    let partner = &joint.partner_member;
    if !is_rounded_rectangle(&partner.section) {
        return None;
    }
    let corner = partner.section.corner_radius_mm?;
    let from = member.start_offset_mm();
    let to = from + member.length_mm();
    let profile = section_profile(member, from, None);
    let (start, outer) = circle(&profile, &profile.outer)?;
    let rounding = 64. * f64::EPSILON * start.into_iter().map(f64::abs).fold(outer, f64::max);
    let inner = match profile.holes.as_slice() {
        [] => None,
        [hole] => {
            let (center, radius) = circle(&profile, hole)?;
            if distance(center, start) > rounding {
                return None;
            }
            Some(radius)
        }
        _ => return None,
    };
    let a = member.frame.axis;
    let (near, axis) = match joint.treatment.end {
        MemberEnd::Start => (start, a),
        MemberEnd::End => (add(start, scale(a, to - from)), scale(a, -1.)),
    };
    let (width, height) = (partner.section.width_mm, partner.section.height_mm);
    let span = partner.start_offset_mm();
    let center = partner.point([width / 2., height / 2.], span);
    let b = partner.frame.axis;
    let half = [width / 2. + grow_mm, height / 2. + grow_mm];
    let radius = corner + grow_mm;
    let inset = [half[0] - radius, half[1] - radius];
    // The coped end's disc projects across the receiving axis into the
    // circle of the branch radius about its centre, which must lie within
    // the grown section.
    let w = sub(near, center);
    let s = [dot(w, partner.frame.x).abs(), dot(w, partner.frame.y).abs()];
    let beyond = [(s[0] - inset[0]).max(0.), (s[1] - inset[1]).max(0.)];
    let depth = if beyond == [0., 0.] {
        radius + (inset[0] - s[0]).min(inset[1] - s[1])
    } else {
        radius - (beyond[0] * beyond[0] + beyond[1] * beyond[1]).sqrt()
    };
    if depth < outer + policy.linear_tolerance_mm {
        return Some(Err(error(
            Some(joint.connection),
            "A cope onto a rounded rectangular member needs the coped branch end inside the receiving member",
        )));
    }
    // Points inside both the branch and the grown prism lie within
    // `sqrt((r + Rp)^2 - delta^2) / sin` along the receiving axis of the
    // axes' common perpendicular, `Rp` the section's circumradius.
    let cos = dot(axis, b);
    let sin2 = 1. - cos * cos;
    if sin2 <= 1e-6 {
        return None;
    }
    let (aw, bw) = (dot(axis, w), dot(b, w));
    let on_branch = (cos * bw - aw) / sin2;
    let on_receiver = (bw - cos * aw) / sin2;
    let delta = distance(add(w, scale(axis, on_branch)), scale(b, on_receiver));
    let circumradius = (inset[0] * inset[0] + inset[1] * inset[1]).sqrt() + radius;
    let reach = ((outer + circumradius).powi(2) - delta * delta)
        .max(0.)
        .sqrt()
        / sin2.sqrt()
        + policy.linear_tolerance_mm;
    let along = partner.axial(add(center, scale(b, on_receiver)));
    if along - reach < span || along + reach > span + partner.length_mm() {
        return Some(Err(error(
            Some(joint.connection),
            "A cope onto a rounded rectangular member needs the receiving member to run past the whole cope",
        )));
    }
    let tube = PrismCopedTube {
        origin_mm: near,
        axis,
        outer_radius_mm: outer,
        inner_radius_mm: inner,
        length_mm: to - from,
        envelope: RoundedPrism {
            center_mm: center,
            axis: b,
            x: partner.frame.x,
            half_extents_mm: half,
            corner_radius_mm: radius,
        },
    };
    let roles = origins(id, member, &profile, "member");
    let role = |role: String| Origin { source: id, role };
    let names = CopedTubeNames {
        outer: roles[0].clone(),
        inner: roles.get(1).unwrap_or(&roles[0]).clone(),
        end: role(match joint.treatment.end {
            MemberEnd::Start => "member.end".into(),
            MemberEnd::End => "member.start".into(),
        }),
        saddle: role(format!("connection.{}.cope", joint.connection)),
    };
    Some(
        Solid::rust_coped_tube_on_rounded_prism(&tube, &names, id, policy)
            .map_err(|cause| error(Some(joint.connection), cause)),
    )
}

fn rust_clipped_member(
    member: &ResolvedMember,
    joints: &[Joint],
    id: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    if let Some(coped) = rust_round_cope(member, joints, id, policy) {
        return coped;
    }
    if let Some(coped) = rust_flat_face_cope(member, joints, id, policy) {
        return coped;
    }
    if let Some(coped) = rust_prism_cope(member, joints, id, policy) {
        return coped;
    }
    let (from, to, size) = cut_stock_extent(member, joints);
    let profile = section_profile(member, from, None);
    let straight = |profile: &CurvedProfile| {
        profile
            .outer
            .iter()
            .chain(profile.holes.iter().flatten())
            .all(|edge| matches!(edge, CurvedEdge2d::Line { .. }))
    };
    if !straight(&profile) {
        return Err(error(
            Some(
                joints
                    .iter()
                    .find(|joint| matches!(joint.treatment.cut, EndCut::Cope { .. }))
                    .map_or(id, |joint| joint.connection),
            ),
            "Rust coped ends require straight-sided member sections",
        ));
    }
    let mut solid = Solid::rust_extrude_linear_named(
        &profile,
        member.frame.axis.map(|a| a * (to - from)),
        0.,
        id,
        &origins(id, member, &profile, "member"),
        policy,
    )
    .map_err(|cause| error(Some(id), cause))?;
    for joint in joints {
        let (point, normal) = match joint.treatment.cut {
            EndCut::Plane { point, normal } => (point, normal),
            EndCut::Tabbed {
                point,
                normal,
                notches,
            } => {
                for (i, (corner, across)) in notches.into_iter().enumerate() {
                    let role = format!("connection.{}.tab.{i}", joint.connection);
                    solid = cut_notch(solid, corner, normal, across, size, id, &role, policy)?
                        .ok_or_else(|| {
                            error(Some(joint.connection), "The tabs remove the whole member")
                        })?;
                }
                (point, normal)
            }
            EndCut::Notch {
                point,
                normal,
                corner,
                across,
            } => {
                let role = format!("connection.{}.notch", joint.connection);
                solid = cut_notch(solid, corner, normal, across, size, id, &role, policy)?
                    .ok_or_else(|| {
                        error(Some(joint.connection), "The notch removes the whole member")
                    })?;
                (point, normal)
            }
            EndCut::Cope {
                grow_mm,
                point,
                normal,
            } => {
                let partner = &joint.partner_member;
                let profile = cope_profile(partner, grow_mm, normal);
                if !straight(&profile) {
                    return Err(error(
                        Some(joint.connection),
                        "Rust coped ends require a straight-sided receiving section",
                    ));
                }
                let envelope = Solid::rust_extrude_linear_named(
                    &profile,
                    partner.frame.axis.map(|a| a * partner.length_mm()),
                    0.,
                    id,
                    &origins(
                        id,
                        partner,
                        &profile,
                        &format!("connection.{}.cope", joint.connection),
                    ),
                    policy,
                )
                .map_err(|cause| error(Some(joint.connection), cause))?;
                solid = solid
                    .boolean(&envelope, BooleanOperation::Subtract, policy)
                    .map_err(|cause| error(Some(joint.connection), cause))?
                    .ok_or_else(|| {
                        error(
                            Some(joint.connection),
                            "The connection cut removes the whole member",
                        )
                    })?;
                (point, normal)
            }
        };
        solid = cut_plane(
            solid,
            point,
            normal,
            size,
            id,
            &format!("connection.{}", joint.connection),
            policy,
        )?
        .ok_or_else(|| {
            error(
                Some(joint.connection),
                "The connection cut removes the whole member",
            )
        })?;
        solid = bevel(solid, member, joint, size, id, policy)?;
    }
    if solid
        .solid_count()
        .map_err(|cause| error(Some(id), cause))?
        != 1
    {
        return Err(error(
            Some(id),
            "Connection cuts split the member into separate pieces; check the joint geometry",
        ));
    }
    Ok(solid)
}

/// Build a member solid with its connection end cuts; returns it with its
/// resolved member.
pub(crate) fn build(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    paths: &mut Paths,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<(Solid, ResolvedMember), ModelError> {
    let member = resolve(document, parameters, id, paths, interrupt)?;
    let source = model::read_member(document, id).map_err(|e| error(Some(id), e))?;
    let (joints, slots) = joints_with_slots(
        document,
        parameters,
        source.output.body,
        &member,
        &mut |feature| resolve(document, parameters, feature, paths, interrupt),
    )?;
    if backend == GeometryBackend::Rust {
        let solid = rust_member(&member, &joints, id, policy)?;
        return Ok((cut_slots(solid, &member, &slots, id, policy)?, member));
    }
    // Connected ends start long enough to be cut back to their joint.
    let (from, to, size) = cut_stock_extent(&member, &joints);
    let mut solid = prism(&member, from, to - from, None, id, "member", policy)?;
    for joint in &joints {
        let role = format!("connection.{}", joint.connection);
        let removed = || {
            error(
                Some(joint.connection),
                "The connection cut removes the whole member",
            )
        };
        solid = match joint.treatment.cut {
            EndCut::Plane { point, normal } => {
                let cut = cut_plane(solid, point, normal, size, id, &role, policy)?
                    .ok_or_else(removed)?;
                bevel(cut, &member, joint, size, id, policy)?
            }
            EndCut::Tabbed {
                point,
                normal,
                notches,
            } => {
                let mut tabbed = solid;
                for (i, (corner, across)) in notches.into_iter().enumerate() {
                    tabbed = cut_notch(
                        tabbed,
                        corner,
                        normal,
                        across,
                        size,
                        id,
                        &format!("{role}.tab.{i}"),
                        policy,
                    )?
                    .ok_or_else(removed)?;
                }
                cut_plane(tabbed, point, normal, size, id, &role, policy)?.ok_or_else(removed)?
            }
            EndCut::Notch {
                point,
                normal,
                corner,
                across,
            } => {
                let notched = cut_notch(
                    solid,
                    corner,
                    normal,
                    across,
                    size,
                    id,
                    &format!("{role}.notch"),
                    policy,
                )?
                .ok_or_else(removed)?;
                cut_plane(notched, point, normal, size, id, &role, policy)?.ok_or_else(removed)?
            }
            EndCut::Cope {
                grow_mm,
                point,
                normal,
            } => {
                let partner = &joint.partner_member;
                let profile = cope_profile(partner, grow_mm, normal);
                let envelope = Solid::extrude_curved_profile_vector_named(
                    &profile,
                    partner.frame.axis.map(|a| a * partner.length_mm()),
                    id,
                    &origins(id, partner, &profile, &format!("{role}.cope")),
                    policy,
                )
                .map_err(|e| error(Some(joint.connection), e))?;
                let coped = solid
                    .boolean(&envelope, BooleanOperation::Subtract, policy)
                    .map_err(|e| error(Some(joint.connection), e))?
                    .ok_or_else(removed)?;
                cut_plane(coped, point, normal, size, id, &role, policy)?.ok_or_else(removed)?
            }
        };
    }
    if solid.solid_count().map_err(|e| error(Some(id), e))? != 1 {
        return Err(error(
            Some(id),
            "Connection cuts split the member into separate pieces; check the joint geometry",
        ));
    }
    Ok((cut_slots(solid, &member, &slots, id, policy)?, member))
}

/// Cut tab-and-slot slots through a member's wall (CAD-444). Each tool box
/// starts outside the face and ends inside the bore, so no tool face lies
/// on a face of the member; the slot itself is exactly the rectangle
/// through the wall.
fn cut_slots(
    solid: Solid,
    member: &ResolvedMember,
    slots: &[Slot],
    id: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, ModelError> {
    let bore = member.section.width_mm.min(member.section.height_mm)
        - 2. * member.section.wall_mm.unwrap_or(0.);
    let mut solid = solid;
    for (i, (owner, hole)) in slots.iter().enumerate() {
        let w = [
            hole.u[1] * hole.v[2] - hole.u[2] * hole.v[1],
            hole.u[2] * hole.v[0] - hole.u[0] * hole.v[2],
            hole.u[0] * hole.v[1] - hole.u[1] * hole.v[0],
        ];
        let over = (hole.depth_mm / 2.).min(bore / 4.);
        let [a, b] = hole.size_mm;
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: sub(hole.corner, scale(w, over)),
                u: hole.u,
                v: hole.v,
            },
            outer: [[0., 0.], [a, 0.], [a, b], [0., b]]
                .iter()
                .zip([[a, 0.], [a, b], [0., b], [0., 0.]])
                .map(|(p, q)| CurvedEdge2d::Line { a: *p, b: q })
                .collect(),
            holes: vec![],
        };
        let origins: Vec<_> = (0..4)
            .map(|k| Origin {
                source: id,
                role: format!("connection.{owner}.slot.{i}.side.{k}"),
            })
            .collect();
        let displacement = scale(w, hole.depth_mm + 2. * over);
        let tool = if solid.uses_rust_geometry() {
            Solid::rust_extrude_linear_named(&profile, displacement, 0., id, &origins, policy)
        } else {
            Solid::extrude_curved_profile_vector_named(&profile, displacement, id, &origins, policy)
        }
        .map_err(|e| error(Some(*owner), e))?;
        solid = solid
            .boolean(&tool, BooleanOperation::Subtract, policy)
            .map_err(|e| error(Some(*owner), e))?
            .ok_or_else(|| error(Some(*owner), "The slots remove the whole member"))?;
    }
    Ok(solid)
}

/// Build a frame gusset or end cap (CAD-444) from its node's current
/// geometry: an exact planar outline extruded the sheet thickness.
pub(crate) fn build_plate(
    document: &Document,
    parameters: &EvaluatedParameters,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, ModelError> {
    let (plate, resolved) =
        model::resolve_plate_feature(document, parameters, id).map_err(|e| error(Some(id), e))?;
    let role = |i: usize| Origin {
        source: id,
        role: format!("plate.{}.{i}", plate.kind.label().replace(' ', "_")),
    };
    match resolved {
        model::ResolvedPlate::Polygon {
            origin,
            u,
            v,
            outline,
            thickness_mm,
        } => {
            let profile = CurvedProfile {
                frame: PlaneFrame { origin, u, v },
                outer: (0..outline.len())
                    .map(|i| CurvedEdge2d::Line {
                        a: outline[i],
                        b: outline[(i + 1) % outline.len()],
                    })
                    .collect(),
                holes: vec![],
            };
            let origins: Vec<_> = (0..outline.len()).map(role).collect();
            let w = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let displacement = scale(w, thickness_mm);
            if backend == GeometryBackend::Rust {
                Solid::rust_extrude_linear_named(&profile, displacement, 0., id, &origins, policy)
            } else {
                Solid::extrude_curved_profile_vector_named(
                    &profile,
                    displacement,
                    id,
                    &origins,
                    policy,
                )
            }
            .map_err(|cause| error(Some(id), cause))
        }
        model::ResolvedPlate::Section {
            member,
            from_mm,
            thickness_mm,
        } => {
            let profile = section_profile(&member, from_mm, Some(0.));
            let origins: Vec<_> = (0..profile.outer.len()).map(role).collect();
            if backend == GeometryBackend::Rust {
                crate::rust_backend::stock_profile(id, &profile, &origins, thickness_mm, policy)
            } else {
                Solid::extrude_curved_profile_vector_named(
                    &profile,
                    member.frame.axis.map(|a| a * thickness_mm),
                    id,
                    &origins,
                    policy,
                )
                .map_err(|cause| error(Some(id), cause))
            }
        }
    }
}

/// The world-to-member transform: x, y and the axis become X, Y and Z, with
/// the path start at the origin.
pub(crate) fn into_member(frame: &MemberFrame, start: [f64; 3]) -> RigidTransform {
    let d = |a: [f64; 3]| -(a[0] * start[0] + a[1] * start[1] + a[2] * start[2]);
    RigidTransform {
        rotation: [frame.x, frame.y, frame.axis],
        translation_mm: [d(frame.x), d(frame.y), d(frame.axis)],
    }
}

/// How one end of a member is finished.
#[derive(Clone, Debug, PartialEq)]
pub struct EndRecord {
    /// None for a square end without a connection.
    pub kind: Option<model::ConnectionKind>,
    pub connection: Option<EntityId>,
    /// The member Part at the other side of the connection.
    pub partner: Option<EntityId>,
    /// Plane cuts: the cut face angle from square (0 = square, 45 = a
    /// right-angle miter). Copes: the branch angle to the receiving axis.
    pub angle_deg: f64,
    /// False for a continuing member cut square to cover its partner.
    pub terminates: bool,
    /// Plane cuts more than 0.01° from square: where the cut end reaches
    /// farthest along the axis. None for square ends and copes.
    pub long_point: Option<LongPoint>,
    /// The weld preparation bevelling this end, if any (CAD-444).
    pub prep: Option<model::ResolvedPrep>,
}
impl EndRecord {
    fn square() -> Self {
        Self {
            kind: None,
            connection: None,
            partner: None,
            angle_deg: 0.,
            terminates: true,
            long_point: None,
            prep: None,
        }
    }
}
/// The long point of an angled plane cut: the side of the section where the
/// cut end reaches farthest along the member axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LongPoint {
    /// World unit direction from the axis toward the long point, square to
    /// the axis.
    pub direction: [f64; 3],
    /// The section face it lies on, in section coordinates (width x, height
    /// y): "+x", "-x", "+y" or "-y", or a corner such as "+x-y" when the cut
    /// runs diagonally across the section.
    pub face: &'static str,
}
impl LongPoint {
    /// The long point of a plane cut that keeps the side `normal` points to.
    /// For a section offset q the cut face lies at s(q) = -(n_q · q) / n_a
    /// along the axis, so at either end the material reaches farthest on the
    /// side of the normal's component square to the axis.
    pub(crate) fn of_plane(frame: &MemberFrame, normal: [f64; 3]) -> Option<Self> {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let along = dot(normal, frame.axis);
        let q = [0, 1, 2].map(|i| normal[i] - along * frame.axis[i]);
        let length = dot(q, q).sqrt();
        if length < 0.01_f64.to_radians().portable_sin() {
            return None;
        }
        let direction = q.map(|c| c / length);
        let (x, y) = (dot(direction, frame.x), dot(direction, frame.y));
        let face = if (x.abs() - y.abs()).abs() < 1e-6 {
            match (x > 0., y > 0.) {
                (true, true) => "+x+y",
                (true, false) => "+x-y",
                (false, true) => "-x+y",
                (false, false) => "-x-y",
            }
        } else if x.abs() > y.abs() {
            if x > 0. { "+x" } else { "-x" }
        } else if y > 0. {
            "+y"
        } else {
            "-y"
        };
        Some(Self { direction, face })
    }
}

/// One member's cut record, measured from its current Part solid.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberRecord {
    pub part: EntityId,
    pub feature: EntityId,
    pub name: String,
    pub material: Option<EntityId>,
    pub stock: EntityId,
    pub stock_name: String,
    pub designation: String,
    pub shape: ProfileShape,
    /// Section bounding box: width (x) and height (y).
    pub section_mm: [f64; 2],
    pub wall_mm: Option<f64>,
    /// Sketch line or point pair the member follows.
    pub path: MemberPath,
    /// Path length plus both end extensions.
    pub nominal_length_mm: f64,
    /// Overall length along the axis, measured from the solid: the cut
    /// length from the farthest point of one end to the farthest point of
    /// the other.
    pub length_mm: f64,
    /// Measured axial range of the solid from the path start.
    pub span_mm: [f64; 2],
    /// The start and end treatments.
    pub ends: [EndRecord; 2],
    /// Measured section size in the member frame.
    pub measured_section_mm: [f64; 2],
    /// Section rotation about the axis, and the anchor on the path.
    pub rotation_deg: f64,
    pub anchor: [model::AxisAnchor; 2],
    /// World directions of the member axis and the section width and height.
    pub frame: MemberFrame,
    pub path_start: [f64; 3],
    pub volume_mm3: f64,
    /// Mass from the measured volume and the Part material's density, when
    /// the material has one (CAD-439).
    pub mass_kg: Option<f64>,
    /// Whether the overall length fits one stock bar.
    pub fits_stock: bool,
    /// Review findings: section or stock assignment that disagree.
    pub issues: Vec<String>,
    /// Slots tab-and-slot joints cut through this member's wall, each with
    /// its frame or connection (CAD-444).
    pub slots: Vec<(EntityId, model::SlotHole)>,
}

impl Model {
    /// Cut records for every evaluated member Part, in document order. The
    /// length convention is the overall length along the member axis.
    pub fn member_cut_list(&self, document: &Document) -> Result<Vec<MemberRecord>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut out = vec![];
        for entity in model::members(document) {
            let id = entity.id;
            let e = |e: DocumentError| error(Some(id), e);
            let source = model::read_member(document, id).map_err(e)?;
            let part = source.output.body;
            let Some(segment) = self.snapshot().member_paths.get(&id) else {
                continue;
            };
            let Some(solid) = self
                .snapshot()
                .bodies
                .get(&part)
                .and_then(|head| self.solid(*head))
            else {
                continue;
            };
            let member =
                model::resolve_member(document, &parameters, &source, *segment).map_err(e)?;
            // The final solid already includes rigid placements. Keep legacy
            // measurement for unrelated members with non-rigid edits.
            let pose = model::panel_pose_after(document, &parameters, part, id).unwrap_or_default();
            let placed = member.clone().transformed(pose);
            let b = solid
                .transformed(into_member(&placed.frame, placed.path.start))
                .map_err(|e| error(Some(id), e))?
                .bounds()
                .map_err(|e| error(Some(id), e))?;
            let length = b.max[2] - b.min[2];
            let snapshot = self.snapshot();
            let (joints, mut slots) =
                joints_with_slots(document, &parameters, part, &member, &mut |feature| {
                    let e = |e: DocumentError| error(Some(feature), e);
                    let other = model::read_member(document, feature).map_err(e)?;
                    let segment = snapshot.member_paths.get(&feature).ok_or_else(|| {
                        error(Some(feature), "Connected member was not evaluated")
                    })?;
                    model::resolve_member(document, &parameters, &other, *segment).map_err(e)
                })?;
            for (_, hole) in &mut slots {
                hole.corner = pose.point(hole.corner);
                hole.u = pose.vector(hole.u);
                hole.v = pose.vector(hole.v);
            }
            let mut ends = [EndRecord::square(), EndRecord::square()];
            for j in &joints {
                ends[usize::from(j.treatment.end == model::MemberEnd::End)] = EndRecord {
                    kind: Some(j.treatment.kind),
                    connection: Some(j.connection),
                    partner: Some(j.partner),
                    angle_deg: j.treatment.angle_deg,
                    terminates: j.treatment.terminates,
                    long_point: match j.treatment.cut {
                        EndCut::Plane { normal, .. } if j.treatment.angle_deg > 0.01 => {
                            LongPoint::of_plane(&member.frame, normal)
                        }
                        _ => None,
                    },
                    prep: j.prep,
                };
            }
            let measured = [b.max[0] - b.min[0], b.max[1] - b.min[1]];
            let section = &member.section;
            let mut issues = vec![];
            if (measured[0] - section.width_mm).abs() > TOLERANCE_MM
                || (measured[1] - section.height_mm).abs() > TOLERANCE_MM
            {
                issues.push(format!(
                    "Measured section {:.3} × {:.3} mm differs from the {} × {} mm stock",
                    measured[0], measured[1], section.width_mm, section.height_mm
                ));
            }
            if let Some((_, properties)) = materials::part_properties(document, part).map_err(e)?
                && properties.stock.as_ref().map(|s| s.id) != Some(member.stock)
            {
                issues.push("The Part's stock assignment differs from its member stock".into());
            }
            let Some(EntityData::Part { material, .. }) = document.get(part).map(|e| &e.data)
            else {
                continue;
            };
            let volume_mm3 = solid.volume_mm3().map_err(|e| error(Some(id), e))?;
            let mass_kg = material.and_then(|m| match document.get(m).map(|e| &e.data) {
                Some(EntityData::Material {
                    density_kg_m3: Some(density),
                    ..
                }) => Some(volume_mm3 * 1e-9 * density),
                _ => None,
            });
            out.push(MemberRecord {
                part,
                feature: id,
                name: document
                    .get(part)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                material: *material,
                stock: member.stock,
                stock_name: document
                    .get(member.stock)
                    .map(|e| e.name.clone())
                    .unwrap_or_default(),
                designation: section.designation.clone(),
                shape: section.shape,
                section_mm: [section.width_mm, section.height_mm],
                wall_mm: section.wall_mm,
                path: source.path.clone(),
                nominal_length_mm: member.length_mm(),
                length_mm: length,
                span_mm: [b.min[2], b.max[2]],
                ends,
                measured_section_mm: measured,
                rotation_deg: member.rotation_rad.to_degrees(),
                anchor: source.anchor,
                frame: placed.frame,
                path_start: placed.path.start,
                volume_mm3,
                mass_kg,
                fits_stock: length <= section.stock_length_mm + TOLERANCE_MM,
                issues,
                slots,
            });
        }
        Ok(out)
    }
}

/// One frame gusset or end cap Part (CAD-444), measured from its solid.
#[derive(Clone, Debug, PartialEq)]
pub struct PlateRecord {
    pub part: EntityId,
    pub feature: EntityId,
    pub name: String,
    pub kind: model::PlateKind,
    pub frame: EntityId,
    pub node: EntityId,
    pub stock: EntityId,
    pub stock_name: String,
    pub thickness_mm: f64,
    pub volume_mm3: f64,
    /// Mass from the volume and the Part material's density, if it has one.
    pub mass_kg: Option<f64>,
}
impl Model {
    /// Every evaluated frame gusset and end cap, in document order.
    pub fn plate_list(&self, document: &Document) -> Result<Vec<PlateRecord>, ModelError> {
        let parameters =
            multicad_core::parameters::evaluate(document).map_err(|e| error(None, e))?;
        let mut out = vec![];
        for entity in model::plates(document) {
            let id = entity.id;
            let (plate, resolved) = model::resolve_plate_feature(document, &parameters, id)
                .map_err(|e| error(Some(id), e))?;
            let part = plate.output.body;
            let Some(solid) = self
                .snapshot()
                .bodies
                .get(&part)
                .and_then(|head| self.solid(*head))
            else {
                continue;
            };
            let volume_mm3 = solid.volume_mm3().map_err(|e| error(Some(id), e))?;
            let material = match document.get(part).map(|e| &e.data) {
                Some(EntityData::Part { material, .. }) => *material,
                _ => None,
            };
            let mass_kg = material.and_then(|m| match document.get(m).map(|e| &e.data) {
                Some(EntityData::Material {
                    density_kg_m3: Some(density),
                    ..
                }) => Some(volume_mm3 * 1e-9 * density),
                _ => None,
            });
            let name = |id: EntityId| document.get(id).map(|e| e.name.clone()).unwrap_or_default();
            out.push(PlateRecord {
                part,
                feature: id,
                name: name(part),
                kind: plate.kind,
                frame: plate.frame,
                node: plate.node,
                stock: plate.stock,
                stock_name: name(plate.stock),
                thickness_mm: resolved.thickness_mm(),
                volume_mm3,
                mass_kg,
            });
        }
        Ok(out)
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|x| x * s)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}
fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

//! Member connections: paired miters, square butt joints and copes between
//! two explicit members. A connection is an extension naming two member
//! Parts; the cuts are derived from both members' current resolved geometry
//! whenever either member is built, so path and section edits update both
//! ends. Each member keeps its own Part.
//!
//! The joint point is where the two member paths meet. Members whose paths
//! are parallel or pass each other without meeting are not connected.
use super::*;
use crate::{model::common::number, parameters::EvaluatedParameters};
use multicad_precision::PortableMath as _;
use resolve::vec3::*;

pub const CONNECTION_KIND: &str = "weldment.connection";
pub const CONNECTION_CAPABILITY: &str = "weldment.connection.1";
pub const STOCK_MITER_CAPABILITY: &str = "weldment.stock_miter.1";
const STOCK_MITER_TOLERANCE_MM: f64 = 1e-8;
/// Smallest angle between two connected member axes.
pub const MIN_CONNECTION_ANGLE_DEG: f64 = 15.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    /// Both members end at the joint and are cut on the plane bisecting
    /// them. Their sections must be mirror images across that plane.
    Miter,
    /// The first member ends square against a flat face of the second,
    /// which continues through. When the second also ends at the joint, its
    /// end is cut square to cover the first.
    Butt,
    /// The first member (branch) is fitted to the actual outside of the
    /// second (receiving) member, plus the gap.
    Cope,
    /// Both members end at the joint, square, and run on past each other
    /// to cover the partner's far side, side by side (flats, angles, bolted
    /// frames). Nothing is cut away; the members must not intersect.
    Overlap,
    /// The first member, an angle or channel, runs on to cover the second;
    /// its leg (or flanges) square to the second is removed over the
    /// second's width so only the outside leg (or web) runs on. The second
    /// ends square on the inside face of that leg.
    Notch,
    /// Tube-laser style: the first, a rectangular tube, ends square on a
    /// flat face of the second, a rectangular tube, with two tabs of its
    /// walls running on through matching slots in the second's wall. The
    /// gap is the slot clearance around each tab.
    TabSlot,
}
impl ConnectionKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Miter => "miter",
            Self::Butt => "butt",
            Self::Cope => "cope",
            Self::Overlap => "overlap",
            Self::Notch => "notch",
            Self::TabSlot => "tab and slot",
        }
    }
    /// Kinds added after the first weldment connection file format; files
    /// using them require [`JOINT_KINDS_CAPABILITY`].
    pub fn is_extended(self) -> bool {
        matches!(self, Self::Overlap | Self::Notch | Self::TabSlot)
    }
}
/// Required by files using what CAD-444 adds to weldments: the overlap,
/// notch and tab-and-slot joint kinds, weld preparation and weld records at
/// frame nodes.
pub const JOINT_KINDS_CAPABILITY: &str = "weldment.joint_kinds.1";
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionDefinition {
    pub kind: ConnectionKind,
    /// Member Parts. Miter: either order. Butt: terminating, then
    /// continuing. Cope: branch, then receiving.
    pub members: [EntityId; 2],
    /// Clearance between the cut end and the face it meets (a miter gap is
    /// shared equally by both members).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap: Option<Dimension>,
    /// Trim the authored stock without extrapolating its end. Older saved
    /// mitres omit this field and retain their original derived geometry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub trim_to_stock: bool,
}
impl ConnectionDefinition {
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.members.iter().any(EntityId::is_nil) || self.members[0] == self.members[1] {
            return Err(invalid("A connection needs two different members"));
        }
        if let Some(g) = &self.gap {
            check_dimension(g, Unit::Millimeter)?;
        }
        if self.trim_to_stock && self.kind != ConnectionKind::Miter {
            return Err(invalid("Stock-limited trimming requires a mitre"));
        }
        Ok(())
    }
    fn inputs(&self) -> Vec<Link> {
        let mut links = parameter_links(self.gap.iter().collect());
        links.push(Link::new(self.members[0], "member/0"));
        links.push(Link::new(self.members[1], "member/1"));
        links
    }
    pub(crate) fn entity_data(&self) -> Result<EntityData, DocumentError> {
        self.validate()?;
        Ok(EntityData::Extension {
            definition: definition(CONNECTION_KIND, self)?,
            inputs: self.inputs(),
        })
    }
    pub fn gap_mm(&self, parameters: &EvaluatedParameters) -> Result<f64, DocumentError> {
        let g = self
            .gap
            .as_ref()
            .map_or(Ok(0.), |g| number(g, Unit::Millimeter, parameters))?;
        if g < 0. {
            return Err(invalid("A connection gap cannot be negative"));
        }
        Ok(g)
    }
    pub fn resolve(
        &self,
        a: &ResolvedMember,
        b: &ResolvedMember,
        gap_mm: f64,
    ) -> Result<ResolvedConnection, DocumentError> {
        if self.trim_to_stock {
            resolve_stock_miter(a, b, gap_mm)
        } else {
            resolve_connection(self.kind, a, b, gap_mm)
        }
    }
}
fn is_connection(entity: &Entity) -> bool {
    matches!(&entity.data, EntityData::Extension { definition, .. } if definition.type_id == CONNECTION_KIND)
}
pub fn connections(document: &Document) -> impl Iterator<Item = &Entity> {
    document.entities().filter(|e| is_connection(e))
}
pub fn read_connection(
    document: &Document,
    id: EntityId,
) -> Result<ConnectionDefinition, DocumentError> {
    let definition = match document.get(id).map(|e| &e.data) {
        Some(EntityData::Extension { definition, .. }) if definition.type_id == CONNECTION_KIND => {
            definition
        }
        Some(_) => return Err(invalid(format!("{id} is not a weldment connection"))),
        None => return Err(DocumentError::Missing(id)),
    };
    let value: ConnectionDefinition = parse(definition, CONNECTION_KIND)?;
    value.validate()?;
    Ok(value)
}
/// Connections naming a member Part, in document order.
pub fn member_connections(
    document: &Document,
    part: EntityId,
) -> Result<Vec<(EntityId, ConnectionDefinition)>, DocumentError> {
    let mut out = vec![];
    for e in connections(document) {
        let c = read_connection(document, e.id)?;
        if c.members.contains(&part) {
            out.push((e.id, c));
        }
    }
    Ok(out)
}
pub(super) fn validate_connections(document: &Document) -> Result<(), DocumentError> {
    let mut pairs = BTreeSet::new();
    for e in connections(document) {
        let c = read_connection(document, e.id)?;
        for part in c.members {
            if document.get(part).is_some() && member_feature(document, part).is_none() {
                return Err(invalid(format!(
                    "Connection {} names a Part that is not a weldment member",
                    e.name
                )));
            }
        }
        let mut key = c.members;
        key.sort();
        if !pairs.insert(key) {
            return Err(invalid(format!(
                "Two connections join the same members; edit {} instead",
                e.name
            )));
        }
    }
    Ok(())
}

/// Which end of a member a cut applies to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberEnd {
    Start,
    End,
}
/// How a member end is cut.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndCut {
    /// Keep the material on the side of the plane `normal` points to.
    Plane { point: [f64; 3], normal: [f64; 3] },
    /// Remove the other member's outside envelope grown by `grow_mm`, and
    /// the material beyond the plane through the receiving section center
    /// (keep the side `normal` points to).
    Cope {
        grow_mm: f64,
        point: [f64; 3],
        normal: [f64; 3],
    },
    /// A notched end: cut square on the plane through `point` (keep the
    /// side `normal` points to, into the member), and remove the material
    /// between that end and `corner` along `normal` that lies beyond
    /// `corner` along `across`: the leg square to `across`.
    Notch {
        point: [f64; 3],
        normal: [f64; 3],
        corner: [f64; 3],
        across: [f64; 3],
    },
    /// A tabbed end: cut square on the plane through `point` (keep the side
    /// `normal` points to), and each notch removed as in `Notch`, leaving
    /// the tabs between them standing out of the end.
    Tabbed {
        point: [f64; 3],
        normal: [f64; 3],
        notches: [([f64; 3], [f64; 3]); 2],
    },
}
/// A rectangular slot through a receiving member's wall: the rectangle
/// `size` from `corner` along `u` and `v`, through `depth` along `u × v`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SlotHole {
    pub corner: [f64; 3],
    pub u: [f64; 3],
    pub v: [f64; 3],
    pub size_mm: [f64; 2],
    pub depth_mm: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndTreatment {
    pub end: MemberEnd,
    pub kind: ConnectionKind,
    pub cut: EndCut,
    /// Plane cuts: the angle of the cut face from square to the member
    /// axis (0 = square, 45 = a right-angle miter). Copes: the angle
    /// between the branch and receiving axes.
    pub angle_deg: f64,
    /// Whether this member terminates at the joint (false for a continuing
    /// member that is cut square to cover its partner).
    pub terminates: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedConnection {
    pub kind: ConnectionKind,
    /// Where the member paths meet.
    pub point: [f64; 3],
    /// Angle between the member axes, each pointing away from the joint
    /// (or along the member for one that passes through), in degrees.
    pub angle_deg: f64,
    pub gap_mm: f64,
    /// Treatments of the first and second member.
    pub treatments: [Option<EndTreatment>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Position {
    At(MemberEnd),
    Interior,
}
fn position(m: &ResolvedMember, p: [f64; 3]) -> Result<Position, DocumentError> {
    if distance(p, m.path.start) <= PATH_TOLERANCE_MM {
        return Ok(Position::At(MemberEnd::Start));
    }
    if distance(p, m.path.end) <= PATH_TOLERANCE_MM {
        return Ok(Position::At(MemberEnd::End));
    }
    let s = m.axial(p);
    if s > 0. && s < m.path_length_mm {
        Ok(Position::Interior)
    } else {
        Err(invalid(
            "The members' paths meet beyond the end of one member; extend its path to the joint",
        ))
    }
}
/// Unit direction from the joint into the member body.
fn away(m: &ResolvedMember, end: MemberEnd) -> [f64; 3] {
    match end {
        MemberEnd::Start => m.frame.axis,
        MemberEnd::End => scale(m.frame.axis, -1.),
    }
}
fn at_end(m: &ResolvedMember, p: [f64; 3], role: &str) -> Result<MemberEnd, DocumentError> {
    match position(m, p)? {
        Position::At(end) => Ok(end),
        Position::Interior => Err(invalid(format!(
            "The {role} member must end at the joint; its path passes through it"
        ))),
    }
}

/// A flush corner can have its square stock end inside the mating
/// section. Only infer the end when exactly one lies within that width.
/// A crossing through the middle must never silently discard a long tail.
fn corner_end(
    m: &ResolvedMember,
    mate: &ResolvedMember,
    p: [f64; 3],
    role: &str,
) -> Result<MemberEnd, DocumentError> {
    if let Position::At(end) = position(m, p)? {
        return Ok(end);
    }
    let inside = |point| {
        let delta = sub(point, p);
        let across = sub(delta, scale(mate.frame.axis, dot(delta, mate.frame.axis)));
        unit(across).is_some_and(|dir| norm(across) <= extent(mate, p, dir) + PATH_TOLERANCE_MM)
    };
    match (inside(m.path.start), inside(m.path.end)) {
        (true, false) => Ok(MemberEnd::Start),
        (false, true) => Ok(MemberEnd::End),
        _ => Err(invalid(format!(
            "The {role} member passes through the joint. Move its endpoint to the intersection or choose a through member."
        ))),
    }
}

/// A paired mitre whose full cut faces fit between each member's authored
/// stock ends, including explicit extensions and trims.
pub fn resolve_stock_miter(
    a: &ResolvedMember,
    b: &ResolvedMember,
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    let resolved = resolve_connection(ConnectionKind::Miter, a, b, gap_mm)?;
    let mut shortages = Vec::new();
    for ((member, role), treatment) in [(a, "first"), (b, "second")]
        .into_iter()
        .zip(resolved.treatments)
    {
        let Some(EndTreatment {
            end,
            cut: EndCut::Plane { point, normal },
            ..
        }) = treatment
        else {
            return Err(invalid("A paired mitre needs a cut plane on both members"));
        };
        let start = member.start_offset_mm();
        let stock_end = match end {
            MemberEnd::Start => start,
            MemberEnd::End => start + member.length_mm(),
        };
        // Along the inward axis, the cut's distance from the square stock
        // end is affine over the section. Support in both directions gives
        // the exact extrema for the outside profile, including curved edges.
        let local = [dot(normal, member.frame.x), dot(normal, member.frame.y)];
        let offset = dot(sub(point, member.section_origin(stock_end)), normal);
        let inward = dot(normal, away(member, end));
        let first = (offset - member.section.support(local)) / inward;
        let last = (offset + member.section.support(local.map(|v| -v))) / inward;
        if last >= member.length_mm() - STOCK_MITER_TOLERANCE_MM {
            shortages.push(format!(
                "The complete mitre reaches the opposite end of the {role} member. Lengthen that member before applying."
            ));
        } else if first < -STOCK_MITER_TOLERANCE_MM {
            let end = match end {
                MemberEnd::Start => "start",
                MemberEnd::End => "end",
            };
            let extension = ((-first - STOCK_MITER_TOLERANCE_MM) * 100.).ceil() / 100.;
            shortages.push(format!(
                "The {role} member needs at least {extension:.2} mm more stock at its {end}. Edit Extend {end} to fit the complete mitre."
            ));
        }
    }
    if shortages.is_empty() {
        Ok(resolved)
    } else {
        Err(invalid(shortages.join(" ")))
    }
}
fn angle_between(a: [f64; 3], b: [f64; 3]) -> f64 {
    dot(a, b).clamp(-1., 1.).portable_acos().to_degrees()
}
/// The extent of a member's placed outline beyond `p` along `direction`,
/// which must be square to the member axis.
fn extent(m: &ResolvedMember, p: [f64; 3], direction: [f64; 3]) -> f64 {
    let s = m.axial(p);
    if m.section.shape == crate::materials::ProfileShape::Round {
        let center = m.point([m.section.width_mm / 2., m.section.height_mm / 2.], s);
        return dot(sub(center, p), direction) + m.section.width_mm / 2.;
    }
    if m.section.is_sketch() {
        return sketch_support(m, s, direction) - dot(p, direction);
    }
    m.outline_world(s)
        .into_iter()
        .map(|q| dot(sub(q, p), direction))
        .fold(f64::NEG_INFINITY, f64::max)
}
/// Exact largest `dot(q, direction)` over a sketch section's placed outside
/// at axial distance `s`, including arc bulges between vertices.
fn sketch_support(m: &ResolvedMember, s: f64, direction: [f64; 3]) -> f64 {
    let local = [dot(m.frame.x, direction), dot(m.frame.y, direction)];
    dot(m.section_origin(s), direction) + m.section.support(local)
}
/// Where two member paths meet: the closest points of the two axis lines
/// must coincide.
fn meeting_point(a: &ResolvedMember, b: &ResolvedMember) -> Result<[f64; 3], DocumentError> {
    let (da, db) = (a.frame.axis, b.frame.axis);
    if norm(cross(da, db)) < 1e-9 {
        return Err(invalid(
            "The member axes are parallel. Rotate one member so the paths meet at an angle.",
        ));
    }
    // Closest points p = a0 + t·da, q = b0 + s·db.
    let w = sub(a.path.start, b.path.start);
    let (b_, d, e) = (dot(da, db), dot(da, w), dot(db, w));
    let denom = 1. - b_ * b_;
    let t = (b_ * e - d) / denom;
    let s = (e - b_ * d) / denom;
    let p = add(a.path.start, scale(da, t));
    let q = add(b.path.start, scale(db, s));
    let gap = distance(p, q);
    if gap > PATH_TOLERANCE_MM {
        return Err(invalid(format!(
            "The member paths do not meet. They pass {gap:.3} mm apart. Move the paths into the same plane or snap their ends together."
        )));
    }
    Ok(scale(add(p, q), 0.5))
}
fn reflect(x: [f64; 3], p: [f64; 3], n: [f64; 3]) -> [f64; 3] {
    sub(x, scale(n, 2. * dot(sub(x, p), n)))
}
/// Whether the sections of `a` and `b` are mirror images across the plane
/// through `p` with normal `n`, at the joint.
fn mirrored(a: &ResolvedMember, b: &ResolvedMember, p: [f64; 3], n: [f64; 3]) -> bool {
    use crate::materials::ProfileShape;
    let (sa, sb) = (a.axial(p), b.axial(p));
    match (a.section.shape, b.section.shape) {
        (ProfileShape::Round, ProfileShape::Round) => {
            let ca = reflect(
                a.point([a.section.width_mm / 2., a.section.height_mm / 2.], sa),
                p,
                n,
            );
            let cb = b.point([b.section.width_mm / 2., b.section.height_mm / 2.], sb);
            (a.section.width_mm - b.section.width_mm).abs() <= PATH_TOLERANCE_MM
                && distance(ca, cb) <= PATH_TOLERANCE_MM
        }
        (x, y) if x == y => {
            let pa: Vec<_> = a
                .outline_world(sa)
                .into_iter()
                .map(|q| reflect(q, p, n))
                .collect();
            let pb = b.outline_world(sb);
            pa.len() == pb.len()
                && pa
                    .iter()
                    .all(|q| pb.iter().any(|r| distance(*q, *r) <= PATH_TOLERANCE_MM))
        }
        _ => false,
    }
}
fn largest_extent(m: &ResolvedMember, p: [f64; 3], direction: [f64; 3]) -> f64 {
    let s = m.axial(p);
    if m.section.is_sketch() {
        let back = [-direction[0], -direction[1], -direction[2]];
        return sketch_support(m, s, direction) + sketch_support(m, s, back);
    }
    let values: Vec<f64> = m
        .outline_world(s)
        .into_iter()
        .map(|q| dot(q, direction))
        .collect();
    let max = values.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let min = values.iter().cloned().fold(f64::INFINITY, f64::min);
    let round = matches!(m.section.shape, crate::materials::ProfileShape::Round);
    // Round outline points are quadrant points; the true width is the
    // diameter in every direction square to the axis.
    if round { m.section.width_mm } else { max - min }
}

/// Derive both members' end treatments from their current geometry.
pub fn resolve_connection(
    kind: ConnectionKind,
    a: &ResolvedMember,
    b: &ResolvedMember,
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    let p = meeting_point(a, b)?;
    let min = MIN_CONNECTION_ANGLE_DEG;
    match kind {
        ConnectionKind::Miter => {
            let (ea, eb) = (
                corner_end(a, b, p, "first")?,
                corner_end(b, a, p, "second")?,
            );
            let (ua, ub) = (away(a, ea), away(b, eb));
            let angle_deg = angle_between(ua, ub);
            if angle_deg < min {
                return Err(invalid(format!(
                    "The members meet at {angle_deg:.1}°; miters need at least {min}°"
                )));
            }
            let n = unit(sub(ua, ub)).ok_or_else(|| invalid("Degenerate miter"))?;
            if !mirrored(a, b, p, n) {
                return Err(invalid(
                    "A miter needs sections that mirror each other across the miter plane (same section, size, anchor and orientation); use a butt joint or cope for different sections",
                ));
            }
            let cut_angle = angle_between(n, ua);
            let half = gap_mm / 2.;
            Ok(ResolvedConnection {
                kind,
                point: p,
                angle_deg,
                gap_mm,
                treatments: [
                    Some(EndTreatment {
                        end: ea,
                        kind,
                        cut: EndCut::Plane {
                            point: add(p, scale(n, half)),
                            normal: n,
                        },
                        angle_deg: cut_angle,
                        terminates: true,
                    }),
                    Some(EndTreatment {
                        end: eb,
                        kind,
                        cut: EndCut::Plane {
                            point: sub(p, scale(n, half)),
                            normal: scale(n, -1.),
                        },
                        angle_deg: cut_angle,
                        terminates: true,
                    }),
                ],
            })
        }
        ConnectionKind::Butt => {
            let et = corner_end(a, b, p, "terminating")?;
            let ut = away(a, et);
            // Channel, T and I/H members run through too (CAD-444): the
            // terminating member ends on the plane of their outermost face.
            if b.section.shape != crate::materials::ProfileShape::Rectangular
                && !b.section.is_open_section()
            {
                return Err(invalid(
                    "Butt joints need a rectangular, channel, T or I/H continuing member with flat faces; use a cope against round or angle members",
                ));
            }
            let face = [b.frame.x, b.frame.y]
                .into_iter()
                .any(|f| dot(f, ut).abs() > 1. - 1e-9);
            if !face {
                return Err(invalid(
                    "A butt joint needs the terminating member square to a flat face of the continuing member; use a miter or cope for other angles",
                ));
            }
            let h = extent(b, p, ut);
            let mut treatments = [
                Some(EndTreatment {
                    end: et,
                    kind,
                    cut: EndCut::Plane {
                        point: add(p, scale(ut, h + gap_mm)),
                        normal: ut,
                    },
                    angle_deg: 0.,
                    terminates: true,
                }),
                None,
            ];
            let mut angle_deg = 90.;
            if let Position::At(ec) = position(b, p)? {
                // A corner: the continuing member is cut square to cover
                // the terminating member's far side.
                let uc = away(b, ec);
                angle_deg = angle_between(ut, uc);
                let e = extent(a, p, scale(uc, -1.));
                treatments[1] = Some(EndTreatment {
                    end: ec,
                    kind,
                    cut: EndCut::Plane {
                        point: sub(p, scale(uc, e)),
                        normal: uc,
                    },
                    angle_deg: 0.,
                    terminates: false,
                });
            }
            Ok(ResolvedConnection {
                kind,
                point: p,
                angle_deg,
                gap_mm,
                treatments,
            })
        }
        ConnectionKind::Cope => {
            if b.section.is_sketch() {
                // A cope follows the receiving outside grown by the gap; a
                // custom section has no exact offset outline to cut with.
                return Err(invalid(
                    "A cope needs the exact grown outside of the receiving member; a custom sketch section supports miter and butt connections",
                ));
            }
            let eb = at_end(a, p, "branch")?;
            let receiver_end = position(b, p)?;
            let ub = away(a, eb);
            let axis = b.frame.axis;
            let angle_deg = angle_between(ub, axis).min(angle_between(ub, scale(axis, -1.)));
            if angle_deg < min {
                return Err(invalid(format!(
                    "The branch meets the receiving member at {angle_deg:.1}°; copes need at least {min}°"
                )));
            }
            let w = unit(sub(ub, scale(axis, dot(ub, axis))))
                .ok_or_else(|| invalid("Degenerate cope"))?;
            // Across both axes, the branch may not be wider than the
            // receiving member it saddles.
            let v = unit(cross(axis, ub)).ok_or_else(|| invalid("Degenerate cope"))?;
            let (wb, wr) = (largest_extent(a, p, v), largest_extent(b, p, v));
            if wb > wr + 2. * gap_mm + PATH_TOLERANCE_MM {
                return Err(invalid(format!(
                    "The branch is {wb:.1} mm wide across the receiving member, which is only {wr:.1} mm; use a butt joint"
                )));
            }
            let s = b.axial(p);
            let center = b.point([b.section.width_mm / 2., b.section.height_mm / 2.], s);
            if b.section.is_open_section() {
                return open_cope(a, b, p, eb, ub, w, angle_deg, gap_mm);
            }
            Ok(ResolvedConnection {
                kind,
                point: p,
                angle_deg,
                gap_mm,
                treatments: [
                    Some(EndTreatment {
                        end: eb,
                        kind,
                        cut: EndCut::Cope {
                            grow_mm: gap_mm,
                            point: center,
                            normal: w,
                        },
                        angle_deg,
                        terminates: true,
                    }),
                    round_corner_extension(a, b, p, receiver_end, gap_mm, kind),
                ],
            })
        }
        ConnectionKind::Overlap => overlap(a, b, p, gap_mm),
        ConnectionKind::Notch => notch(a, b, p, gap_mm),
        ConnectionKind::TabSlot => tab_slot(a, b, p, gap_mm).map(|(c, _)| c),
    }
}

/// The slots a tab-and-slot joint cuts through the receiving (second)
/// member's wall.
pub fn tab_slot_holes(
    a: &ResolvedMember,
    b: &ResolvedMember,
    gap_mm: f64,
) -> Result<Vec<SlotHole>, DocumentError> {
    let p = meeting_point(a, b)?;
    Ok(tab_slot(a, b, p, gap_mm)?.1)
}

/// A square-cornered rectangular tube's wall thickness, if it is one.
fn plain_tube_wall(m: &ResolvedMember) -> Option<f64> {
    let s = &m.section;
    (s.shape == crate::materials::ProfileShape::Rectangular
        && !s.is_sketch()
        && s.corner_radius_mm.is_none())
    .then_some(s.wall_mm)
    .flatten()
    .filter(|t| *t > 0.)
}
/// Tab and slot: the branch `a` ends square on a flat face of `b`; its two
/// walls square to `b`'s axis each keep a centred tab, half the tube's
/// inside width wide, running on through `b`'s wall to its inside face.
/// `b` gets a slot around each tab, `gap_mm` clear on every side.
fn tab_slot(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    gap_mm: f64,
) -> Result<(ResolvedConnection, Vec<SlotHole>), DocumentError> {
    let (Some(ta), Some(tb)) = (plain_tube_wall(a), plain_tube_wall(b)) else {
        return Err(invalid(
            "Tab and slot joins square-cornered rectangular tubes; use a butt joint for other sections",
        ));
    };
    let et = at_end(a, p, "tabbed")?;
    let ut = away(a, et);
    if !matches!(position(b, p)?, Position::Interior) {
        return Err(invalid(
            "Tab and slot needs the slotted member to run through the joint; it ends there",
        ));
    }
    let square = 1. - 1e-9;
    let face_axis = [b.frame.x, b.frame.y]
        .into_iter()
        .position(|f| dot(f, ut).abs() >= square)
        .ok_or_else(|| {
            invalid("Tab and slot needs the tabbed tube square to a face of the slotted tube")
        })?;
    // The tabbed walls face along b's axis; the tabs run across b's face.
    let along = b.frame.axis;
    let (wall_normal, across, half_wall, half_across) = if dot(a.frame.x, along).abs() >= square {
        (
            a.frame.x,
            a.frame.y,
            a.section.width_mm / 2.,
            a.section.height_mm / 2.,
        )
    } else if dot(a.frame.y, along).abs() >= square {
        (
            a.frame.y,
            a.frame.x,
            a.section.height_mm / 2.,
            a.section.width_mm / 2.,
        )
    } else {
        return Err(invalid(
            "Tab and slot needs the tabbed tube's walls square to the slotted tube's axis; roll it",
        ));
    };
    // Half the inside width, centred on each tabbed wall.
    let tab = half_across - ta;
    let s = a.axial(p);
    let center = a.point([a.section.width_mm / 2., a.section.height_mm / 2.], s);
    // The face of b the branch meets, and the inside of that wall.
    let h = extent(b, p, ut);
    let face = add(p, scale(ut, h));
    let inside = add(p, scale(ut, h - tb));
    // The slots must open into b's bore, across its face.
    let b_across = if face_axis == 0 { b.frame.y } else { b.frame.x };
    let b_half = if face_axis == 0 {
        b.section.height_mm / 2.
    } else {
        b.section.width_mm / 2.
    };
    let b_center = b.point(
        [b.section.width_mm / 2., b.section.height_mm / 2.],
        b.axial(p),
    );
    let offset = dot(sub(center, b_center), b_across);
    let reach = dot(across, b_across).abs() * (tab / 2. + gap_mm)
        + dot(wall_normal, b_across).abs() * (half_wall + gap_mm);
    if offset.abs() + reach > b_half - tb + PATH_TOLERANCE_MM {
        return Err(invalid(
            "The tabs' slots would cut into the slotted tube's side walls; centre the tabbed tube on its face",
        ));
    }
    // A point on the face plane, at the branch's axis.
    let on_face = add(center, scale(ut, dot(sub(face, center), ut)));
    let notches = [1., -1.].map(|side: f64| {
        (
            add(on_face, scale(across, side * tab / 2.)),
            scale(across, side),
        )
    });
    let cut = EndCut::Tabbed {
        point: inside,
        normal: ut,
        notches,
    };
    // One slot per tab, `gap` clear around it, from the face through b's
    // wall.
    let slots = [1., -1.]
        .map(|side: f64| {
            let wall = add(on_face, scale(wall_normal, side * (half_wall - ta / 2.)));
            let size_mm = [tab + 2. * gap_mm, ta + 2. * gap_mm];
            // Oriented so u × v points from the face into b's wall (−ut).
            let (u, v) = if dot(cross(across, wall_normal), ut) < 0. {
                (across, wall_normal)
            } else {
                (scale(across, -1.), wall_normal)
            };
            let corner = sub(
                sub(wall, scale(u, size_mm[0] / 2.)),
                scale(v, size_mm[1] / 2.),
            );
            SlotHole {
                corner,
                u,
                v,
                size_mm,
                depth_mm: tb,
            }
        })
        .to_vec();
    Ok((
        ResolvedConnection {
            kind: ConnectionKind::TabSlot,
            point: p,
            angle_deg: 90.,
            gap_mm,
            treatments: [
                Some(EndTreatment {
                    end: et,
                    kind: ConnectionKind::TabSlot,
                    cut,
                    angle_deg: 0.,
                    terminates: true,
                }),
                None,
            ],
        },
        slots,
    ))
}

/// Both member ends at the joint, with axes square to each other: the unit
/// directions from the joint into each member.
fn square_corner(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    what: &str,
) -> Result<(MemberEnd, MemberEnd, [f64; 3], [f64; 3]), DocumentError> {
    let (ea, eb) = (at_end(a, p, "first")?, at_end(b, p, "second")?);
    let (ua, ub) = (away(a, ea), away(b, eb));
    if dot(ua, ub).abs() > 1e-9 {
        let angle = angle_between(ua, ub);
        return Err(invalid(format!(
            "{what} needs the members square to each other; they meet at {angle:.1}°"
        )));
    }
    Ok((ea, eb, ua, ub))
}

/// An overlap: each member runs on, square, to the far side of the other.
/// The members sit side by side across the plane of the corner, so they
/// must not share any of their extent along its normal.
fn overlap(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    if gap_mm != 0. {
        return Err(invalid(
            "An overlap has no weld gap: the members lie side by side; set the gap to 0 mm",
        ));
    }
    let (ea, eb, ua, ub) = square_corner(a, b, p, "An overlap")?;
    let n = unit(cross(ua, ub)).ok_or_else(|| invalid("Degenerate overlap"))?;
    let span = |m: &ResolvedMember| (-extent(m, p, scale(n, -1.)), extent(m, p, n));
    let ((a0, a1), (b0, b1)) = (span(a), span(b));
    let shared = a1.min(b1) - a0.max(b0);
    if shared > PATH_TOLERANCE_MM {
        return Err(invalid(format!(
            "Overlapping members must lie side by side, but they share {shared:.3} mm across the corner; offset one by the other's thickness along the plane normal, or use a butt or mitre joint"
        )));
    }
    let cover = |end, u: [f64; 3], partner: &ResolvedMember| EndTreatment {
        end,
        kind: ConnectionKind::Overlap,
        cut: EndCut::Plane {
            point: sub(p, scale(u, extent(partner, p, scale(u, -1.)))),
            normal: u,
        },
        angle_deg: 0.,
        terminates: true,
    };
    Ok(ResolvedConnection {
        kind: ConnectionKind::Overlap,
        point: p,
        angle_deg: 90.,
        gap_mm,
        treatments: [Some(cover(ea, ua, b)), Some(cover(eb, ub, a))],
    })
}

/// The inside face of a notched member's outside leg: the wall of the
/// angle or channel at its section's low side along `direction` (a section
/// axis), as (section coordinates of a point on the face, wall thickness).
fn notch_wall(m: &ResolvedMember, direction: [f64; 3]) -> Result<[f64; 2], DocumentError> {
    use crate::materials::ProfileShape;
    let shape = m.section.shape;
    if m.section.is_sketch() || !matches!(shape, ProfileShape::Angle | ProfileShape::Channel) {
        return Err(invalid(
            "Notches are cut into angle and channel members; use a butt or mitre joint for other sections",
        ));
    }
    let (dx, dy) = (dot(direction, m.frame.x), dot(direction, m.frame.y));
    let square = 1. - 1e-9;
    let wall = |t: Option<f64>| t.filter(|t| *t > 0.);
    let face = match shape {
        ProfileShape::Angle if dx >= square => wall(m.section.wall_mm).map(|t| [t, 0.]),
        ProfileShape::Angle if dy >= square => wall(m.section.wall_mm).map(|t| [0., t]),
        ProfileShape::Channel if dx >= square => wall(m.section.web_mm).map(|t| [t, 0.]),
        _ => None,
    };
    face.ok_or_else(|| {
        invalid(if shape == ProfileShape::Channel {
            "A notched channel needs its web on the outside of the corner, facing away from the other member; roll the channel or swap the members"
        } else {
            "A notched angle needs one leg on the outside of the corner, facing away from the other member; roll the angle or swap the members"
        })
    })
}

/// A notch at an L corner: the first member (angle or channel) runs on to
/// the second's far side with its outside leg; its other leg is removed
/// over the second's width plus the gap. The second ends square on the
/// inside face of that leg, the gap short of it.
fn notch(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    let (ea, eb, ua, ub) = square_corner(a, b, p, "A notch")?;
    let face = notch_wall(a, ub)?;
    // Where the inside face of the outside leg lies, along `ub` from `p`.
    let inside = dot(sub(a.point(face, a.axial(p)), p), ub);
    let far = extent(b, p, ua) + gap_mm;
    let corner = add(add(p, scale(ua, far)), scale(ub, inside));
    if inside + gap_mm >= extent(a, p, ub) - PATH_TOLERANCE_MM {
        return Err(invalid("The notched member has no leg to remove"));
    }
    Ok(ResolvedConnection {
        kind: ConnectionKind::Notch,
        point: p,
        angle_deg: 90.,
        gap_mm,
        treatments: [
            Some(EndTreatment {
                end: ea,
                kind: ConnectionKind::Notch,
                cut: EndCut::Notch {
                    point: sub(p, scale(ua, extent(b, p, scale(ua, -1.)))),
                    normal: ua,
                    corner,
                    across: ub,
                },
                angle_deg: 0.,
                terminates: false,
            }),
            Some(EndTreatment {
                end: eb,
                kind: ConnectionKind::Notch,
                cut: EndCut::Plane {
                    point: add(p, scale(ub, inside + gap_mm)),
                    normal: ub,
                },
                angle_deg: 0.,
                terminates: true,
            }),
        ],
    })
}

/// A cope against a channel, T or I/H member (CAD-444). The branch is fitted
/// to the receiving member's outside grown by the gap, as seen from the
/// branch: its `shadow` swept along the receiving axis. The branch must come
/// square to a flange or web face (`w` a section axis). Where the branch's
/// footprint lands on one flat level of that outside and it meets it square,
/// the cope is exactly a plane cut on that face; otherwise the branch keeps
/// what lies outside the shadow, up to the receiving member's far side.
#[allow(clippy::too_many_arguments)]
fn open_cope(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    eb: MemberEnd,
    ub: [f64; 3],
    w: [f64; 3],
    angle_deg: f64,
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    let name = b
        .section
        .shape
        .open_section_name()
        .unwrap_or("this section");
    if let Some(problem) = b.section.grow_problem(gap_mm) {
        return Err(invalid(problem));
    }
    let toward = [dot(w, b.frame.x), dot(w, b.frame.y)];
    let outline = b.section.shadow(gap_mm, toward).ok_or_else(|| {
        invalid(format!(
            "A cope against {name} needs the branch square to its flanges or web; turn the branch or use a butt joint"
        ))
    })?;
    // Across the receiving section (the other section axis), where the
    // branch lies, and the shadow's height over that span.
    let k = usize::from(toward[0].abs() < 0.5);
    let j = 1 - k;
    let across = if j == 0 { b.frame.x } else { b.frame.y };
    let s = b.axial(p);
    let origin = b.section_origin(s);
    let lo = dot(sub(p, origin), across) - extent(a, p, scale(across, -1.));
    let hi = dot(sub(p, origin), across) + extent(a, p, across);
    let sign = toward[k].signum();
    let n = outline.len();
    let levels: Vec<f64> = (0..n)
        .filter_map(|i| {
            let (q, r) = (outline[i], outline[(i + 1) % n]);
            // Sides square to `toward` that overlap the branch's span.
            let flat = (q[k] - r[k]).abs() < 1e-12;
            let (q0, q1) = (q[j].min(r[j]), q[j].max(r[j]));
            (flat && q1 > lo + PATH_TOLERANCE_MM && q0 < hi - PATH_TOLERANCE_MM)
                .then_some(sign * q[k])
        })
        .collect();
    let top = levels.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
    let bottom = levels.iter().cloned().fold(f64::INFINITY, f64::min);
    let square = dot(ub, w).abs() > 1. - 1e-9;
    // The face plane: section coordinate `top` along `toward`.
    let mut face = [0.; 2];
    face[k] = sign * top;
    let face_point = add(origin, scale(w, dot(sub(b.point(face, s), origin), w)));
    let face_point = add(face_point, scale(across, dot(sub(p, face_point), across)));
    let cut = if square && (top - bottom).abs() < PATH_TOLERANCE_MM {
        EndCut::Plane {
            point: face_point,
            normal: w,
        }
    } else {
        // The far side of the receiving member, where the shadow ends.
        EndCut::Cope {
            grow_mm: gap_mm,
            point: sub(p, scale(w, extent(b, p, scale(w, -1.)))),
            normal: w,
        }
    };
    Ok(ResolvedConnection {
        kind: ConnectionKind::Cope,
        point: p,
        angle_deg,
        gap_mm,
        treatments: [
            Some(EndTreatment {
                end: eb,
                kind: ConnectionKind::Cope,
                cut,
                angle_deg,
                terminates: true,
            }),
            None,
        ],
    })
}

/// A round branch coped onto a round receiver that ends at the joint (an L
/// corner, CAD-448): the receiver runs on past the joint, cut square and
/// left open, far enough for the whole saddle to sit on it. Along the
/// receiving axis, the material the cope removes lies within
/// `(r + |cos| Rc) / sin` of where the axes meet, with `r` the branch
/// radius and `Rc` the receiver's radius grown by the gap; the receiver
/// extends that far plus the gap. A receiver passing through (a T) is
/// unchanged.
fn round_corner_extension(
    a: &ResolvedMember,
    b: &ResolvedMember,
    p: [f64; 3],
    receiver: Position,
    gap_mm: f64,
    kind: ConnectionKind,
) -> Option<EndTreatment> {
    use crate::materials::ProfileShape::Round;
    let Position::At(ec) = receiver else {
        return None;
    };
    if a.section.shape != Round || b.section.shape != Round {
        return None;
    }
    let uc = away(b, ec);
    let center = |m: &ResolvedMember| {
        m.point(
            [m.section.width_mm / 2., m.section.height_mm / 2.],
            m.axial(p),
        )
    };
    // Where the branch's centre line meets the receiver's, on the receiver.
    let (da, db) = (a.frame.axis, b.frame.axis);
    let (ca, cb) = (center(a), center(b));
    let cos = dot(da, db);
    let sin2 = 1. - cos * cos;
    let w = sub(ca, cb);
    let along = (dot(db, w) - cos * dot(da, w)) / sin2;
    let meet = add(cb, scale(db, along));
    let (r, rc) = (a.section.width_mm / 2., b.section.width_mm / 2. + gap_mm);
    let reach = (r + cos.abs() * rc) / sin2.sqrt() + gap_mm;
    Some(EndTreatment {
        end: ec,
        kind,
        cut: EndCut::Plane {
            point: sub(meet, scale(uc, reach)),
            normal: uc,
        },
        angle_deg: 0.,
        terminates: false,
    })
}

/// A joint at a frame node (CAD-441). As `resolve_connection`, except that
/// a butt may meet a flat face at an angle (the branch is cut along that
/// face, at least the minimum connection angle from it) or butt square
/// against a round member, touching it.
pub fn resolve_frame_connection(
    kind: ConnectionKind,
    a: &ResolvedMember,
    b: &ResolvedMember,
    gap_mm: f64,
) -> Result<ResolvedConnection, DocumentError> {
    if kind != ConnectionKind::Butt {
        return resolve_connection(kind, a, b, gap_mm);
    }
    let strict = resolve_connection(kind, a, b, gap_mm);
    if strict.is_ok() || b.section.is_sketch() {
        return strict;
    }
    let p = meeting_point(a, b)?;
    let et = at_end(a, p, "terminating")?;
    let ut = away(a, et);
    let round = b.section.shape == crate::materials::ProfileShape::Round;
    // The face of the continuing member the branch meets: square to it for
    // a round member, else its flat face most facing the branch.
    let face = if round {
        ut
    } else {
        [
            b.frame.x,
            b.frame.y,
            scale(b.frame.x, -1.),
            scale(b.frame.y, -1.),
        ]
        .into_iter()
        .max_by(|f, g| dot(*f, ut).total_cmp(&dot(*g, ut)))
        .expect("four faces")
    };
    let min = MIN_CONNECTION_ANGLE_DEG;
    // The branch axis must leave the face plane at the minimum angle.
    let incidence = 90. - angle_between(face, ut);
    if incidence < min {
        return Err(invalid(format!(
            "The branch meets the face at {incidence:.1}°; butt joints need at least {min}°"
        )));
    }
    let h = extent(b, p, face);
    let mut treatments = [
        Some(EndTreatment {
            end: et,
            kind,
            cut: EndCut::Plane {
                point: add(p, scale(face, h + gap_mm)),
                normal: face,
            },
            angle_deg: angle_between(face, ut),
            terminates: true,
        }),
        None,
    ];
    let angle_deg;
    if let Position::At(ec) = position(b, p)? {
        let uc = away(b, ec);
        angle_deg = angle_between(ut, uc);
        let e = extent(a, p, scale(uc, -1.));
        treatments[1] = Some(EndTreatment {
            end: ec,
            kind,
            cut: EndCut::Plane {
                point: sub(p, scale(uc, e)),
                normal: uc,
            },
            angle_deg: 0.,
            terminates: false,
        });
    } else {
        angle_deg =
            angle_between(ut, b.frame.axis).min(angle_between(ut, scale(b.frame.axis, -1.)));
    }
    Ok(ResolvedConnection {
        kind,
        point: p,
        angle_deg,
        gap_mm,
        treatments,
    })
}

//! Gussets and end caps at frame nodes (CAD-444). A node's joint override
//! asks for a gusset or an end cap from Project sheet stock; the frame then
//! owns one `weldment.plate` feature with its own Part, created, kept and
//! removed by frame edits like its member Parts. The plate's geometry is
//! derived from the node and its members whenever it is built, so it
//! follows node moves, section changes and parameter edits.
//!
//! - A **gusset** is a flat triangle in the plane of the two members at a
//!   corner, centred on that plane. Its right-angle (or the members' angle)
//!   corner sits in the inside corner where the members' inner faces meet;
//!   its legs run `leg` along each inner face. An optional `chamfer` clips
//!   that corner by the given length along both legs, clearing the weld.
//! - An **end cap** closes a hollow member's free end: the section outline,
//!   without its bore, extruded the sheet thickness beyond the end face.
use super::*;
use crate::{
    model::{common::number, read_sheet_stock},
    parameters::EvaluatedParameters,
};
use multicad_precision::PortableMath as _;
use resolve::vec3::*;
use std::collections::BTreeMap;

pub const PLATE_TYPE: &str = "weldment.plate";
pub const PLATE_SCHEMA: u32 = 1;
pub const PLATE_CAPABILITY: &str = "weldment.plate.1";
/// Smallest angle between a gusset's two members.
const MIN_GUSSET_ANGLE_DEG: f64 = 15.;

/// A gusset asked for at a corner node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GussetSpec {
    /// Project sheet stock giving the thickness and material.
    pub stock: EntityId,
    /// Length of each leg along a member's inner face, from the inside
    /// corner.
    pub leg: Dimension,
    /// Length clipped off the inside corner along both legs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chamfer: Option<Dimension>,
}
/// An end cap asked for at a member's free end.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndCapSpec {
    /// Project sheet stock giving the thickness and material.
    pub stock: EntityId,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlateKind {
    Gusset,
    EndCap,
}
impl PlateKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Gusset => "gusset",
            Self::EndCap => "end cap",
        }
    }
}
/// The `weldment.plate` feature: one gusset or end cap Part of a frame node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlateDefinition {
    pub output: BodyOutput,
    pub stock: EntityId,
    pub frame: EntityId,
    pub node: EntityId,
    pub kind: PlateKind,
}
impl PlateDefinition {
    pub fn validate(&self) -> Result<(), DocumentError> {
        if [self.output.body, self.stock, self.frame, self.node]
            .iter()
            .any(EntityId::is_nil)
        {
            return Err(invalid(
                "A frame plate needs its Part, sheet stock, frame and node",
            ));
        }
        Ok(())
    }
    pub fn definition(&self) -> Result<Definition, DocumentError> {
        self.validate()?;
        definition(PLATE_TYPE, self)
    }
    pub fn inputs(&self) -> Vec<Link> {
        vec![
            Link::new(self.stock, "stock"),
            Link::new(self.frame, "frame"),
        ]
    }
}
pub fn plates(document: &Document) -> impl Iterator<Item = &Entity> {
    document.entities().filter(
        |e| matches!(&e.data, EntityData::Feature { definition, .. } if definition.type_id == PLATE_TYPE),
    )
}
pub fn read_plate(
    document: &Document,
    feature: EntityId,
) -> Result<PlateDefinition, DocumentError> {
    let Some(EntityData::Feature { definition, .. }) = document.get(feature).map(|e| &e.data)
    else {
        return Err(DocumentError::Missing(feature));
    };
    let value: PlateDefinition = parse(definition, PLATE_TYPE)?;
    value.validate()?;
    Ok(value)
}
/// A frame's plate features, keyed by node and kind.
pub fn frame_plates(
    document: &Document,
    frame: EntityId,
) -> BTreeMap<(EntityId, PlateKind), EntityId> {
    plates(document)
        .filter_map(|e| {
            let p = read_plate(document, e.id).ok()?;
            (p.frame == frame).then_some(((p.node, p.kind), e.id))
        })
        .collect()
}

/// A plate's exact geometry: a planar outline extruded along the plane
/// normal.
#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedPlate {
    /// The polygon `outline` in the plane through `origin` spanned by `u`
    /// and `v`, extruded `thickness_mm` along `u × v`.
    Polygon {
        origin: [f64; 3],
        u: [f64; 3],
        v: [f64; 3],
        outline: Vec<[f64; 2]>,
        thickness_mm: f64,
    },
    /// The outside of `member`'s section at axial distance `from_mm`,
    /// extruded `thickness_mm` along the member axis.
    Section {
        member: Box<ResolvedMember>,
        from_mm: f64,
        thickness_mm: f64,
    },
}
impl ResolvedPlate {
    pub fn thickness_mm(&self) -> f64 {
        match self {
            Self::Polygon { thickness_mm, .. } | Self::Section { thickness_mm, .. } => {
                *thickness_mm
            }
        }
    }
}

fn sheet_thickness(document: &Document, stock: EntityId) -> Result<f64, DocumentError> {
    match read_sheet_stock(document, stock)?.specification {
        StockKind::Sheet { thickness_mm, .. } => Ok(thickness_mm),
        _ => unreachable!("read_sheet_stock returns sheet stock"),
    }
}
/// Members ending at a node, and whether the node is a station.
fn ends_at(definition: &FrameDefinition, node: EntityId) -> (Vec<EntityId>, bool) {
    let ends = definition
        .members
        .iter()
        .filter(|m| m.start == node || m.end == node)
        .map(|m| m.id)
        .collect();
    let station = matches!(
        definition.node(node).map(|n| &n.position),
        Some(NodePosition::Along { .. })
    );
    (ends, station)
}
/// Unit direction from a member's end at `node` into the member.
fn into_member(
    definition: &FrameDefinition,
    member: &ResolvedMember,
    id: EntityId,
    node: EntityId,
) -> [f64; 3] {
    match definition.member(id) {
        Some(m) if m.start == node => member.frame.axis,
        _ => scale(member.frame.axis, -1.),
    }
}

/// The geometry of the plate a node's override asks for, from the frame
/// members resolved now.
pub fn resolve_plate(
    document: &Document,
    parameters: &EvaluatedParameters,
    definition: &FrameDefinition,
    node: EntityId,
    kind: PlateKind,
    members: &BTreeMap<EntityId, ResolvedMember>,
) -> Result<ResolvedPlate, DocumentError> {
    let joint = definition
        .joint(node)
        .ok_or_else(|| invalid("The node no longer asks for this plate"))?;
    let (ends, station) = ends_at(definition, node);
    let resolved = |id: &EntityId| {
        members
            .get(id)
            .ok_or_else(|| invalid("A frame member has no member feature"))
    };
    let point = definition.evaluate(parameters)?.nodes[&node];
    match kind {
        PlateKind::Gusset => {
            let spec = joint
                .gusset
                .as_ref()
                .ok_or_else(|| invalid("The node no longer asks for a gusset"))?;
            let thickness_mm = sheet_thickness(document, spec.stock)?;
            let leg = number(&spec.leg, Unit::Millimeter, parameters)?;
            let chamfer = spec
                .chamfer
                .as_ref()
                .map_or(Ok(0.), |d| number(d, Unit::Millimeter, parameters))?;
            let [a, b] = match (ends.as_slice(), station) {
                ([a, b], false) => [*a, *b],
                _ => {
                    return Err(invalid(
                        "A gusset joins the two members of a corner; this node has other members or a member running through",
                    ));
                }
            };
            let (ma, mb) = (resolved(&a)?, resolved(&b)?);
            let (da, db) = (
                into_member(definition, ma, a, node),
                into_member(definition, mb, b, node),
            );
            let angle = dot(da, db).clamp(-1., 1.).portable_acos().to_degrees();
            if !(MIN_GUSSET_ANGLE_DEG..=180. - MIN_GUSSET_ANGLE_DEG).contains(&angle) {
                return Err(invalid(format!(
                    "A gusset needs members meeting at {MIN_GUSSET_ANGLE_DEG}° to {}°; these meet at {angle:.1}°",
                    180. - MIN_GUSSET_ANGLE_DEG
                )));
            }
            if leg.is_nan() || leg <= 0. || chamfer < 0. || chamfer >= leg {
                return Err(invalid(
                    "A gusset leg must be longer than 0 mm and than its corner chamfer",
                ));
            }
            // Each member's inner face: the side toward the other member.
            let toward = |d: [f64; 3], other: [f64; 3]| {
                unit(sub(other, scale(d, dot(other, d)))).expect("members are not parallel")
            };
            let (na, nb) = (toward(da, db), toward(db, da));
            let face = |m: &ResolvedMember, n: [f64; 3]| {
                let s = m.axial(point);
                if m.section.shape == crate::materials::ProfileShape::Round {
                    let c = m.point([m.section.width_mm / 2., m.section.height_mm / 2.], s);
                    dot(sub(c, point), n) + m.section.width_mm / 2.
                } else {
                    m.section.support([dot(m.frame.x, n), dot(m.frame.y, n)])
                        + dot(sub(m.section_origin(s), point), n)
                }
            };
            let (ea, eb) = (face(ma, na), face(mb, nb));
            // The inside corner C = p + ea·na + t·da = p + eb·nb + u·db.
            // In the basis (da, na): nb·(C − p) = eb and na·(C − p) = ea.
            let normal = cross(da, db);
            let (x, y) = (da, na);
            let (bx, by) = (dot(nb, x), dot(nb, y));
            if bx.abs() < 1e-12 {
                return Err(invalid("Degenerate gusset corner"));
            }
            let t = (eb - by * ea) / bx;
            let corner = add(point, add(scale(x, t), scale(y, ea)));
            let to2 = |q: [f64; 3]| [dot(sub(q, corner), x), dot(sub(q, corner), y)];
            let along_a = |l: f64| to2(add(corner, scale(da, l)));
            let along_b = |l: f64| to2(add(corner, scale(db, l)));
            let mut outline = vec![];
            if chamfer > 0. {
                outline.push(along_a(chamfer));
            } else {
                outline.push([0., 0.]);
            }
            outline.push(along_a(leg));
            outline.push(along_b(leg));
            if chamfer > 0. {
                outline.push(along_b(chamfer));
            }
            let (u, v) = (x, y);
            debug_assert!(norm(normal) > 0.);
            // Centred on the plane of the corner, counterclockwise in (u, v).
            let w = cross(u, v);
            let origin = sub(corner, scale(w, thickness_mm / 2.));
            let area: f64 = (0..outline.len())
                .map(|i| {
                    let (p, q) = (outline[i], outline[(i + 1) % outline.len()]);
                    p[0] * q[1] - q[0] * p[1]
                })
                .sum();
            if area < 0. {
                outline.reverse();
            }
            Ok(ResolvedPlate::Polygon {
                origin,
                u,
                v,
                outline,
                thickness_mm,
            })
        }
        PlateKind::EndCap => {
            let spec = joint
                .end_cap
                .as_ref()
                .ok_or_else(|| invalid("The node no longer asks for an end cap"))?;
            let thickness_mm = sheet_thickness(document, spec.stock)?;
            let [m] = match (ends.as_slice(), station) {
                ([m], false) => [*m],
                _ => {
                    return Err(invalid(
                        "An end cap closes a member's free end; this node joins members",
                    ));
                }
            };
            let member = resolved(&m)?;
            if !member.section.is_hollow()
                || !matches!(
                    member.section.shape,
                    crate::materials::ProfileShape::Rectangular
                        | crate::materials::ProfileShape::Round
                )
                || member.section.is_sketch()
            {
                return Err(invalid(
                    "End caps close rectangular or round tubes; this member has no open end to close",
                ));
            }
            let start = definition.member(m).is_some_and(|f| f.start == node);
            let from_mm = if start {
                member.start_offset_mm() - thickness_mm
            } else {
                member.start_offset_mm() + member.length_mm()
            };
            Ok(ResolvedPlate::Section {
                member: Box::new(member.clone()),
                from_mm,
                thickness_mm,
            })
        }
    }
}

/// Why a node's gusset or end cap cannot be built, checked with the frame's
/// joints.
pub(super) fn check_plates(
    document: &Document,
    parameters: &EvaluatedParameters,
    definition: &FrameDefinition,
    members: &BTreeMap<EntityId, ResolvedMember>,
) -> Result<(), DocumentError> {
    for joint in &definition.joints {
        if definition.node(joint.node).is_none() {
            continue;
        }
        if joint.gusset.is_some() {
            resolve_plate(
                document,
                parameters,
                definition,
                joint.node,
                PlateKind::Gusset,
                members,
            )?;
        }
        if joint.end_cap.is_some() {
            resolve_plate(
                document,
                parameters,
                definition,
                joint.node,
                PlateKind::EndCap,
                members,
            )?;
        }
    }
    Ok(())
}

/// The plate a feature builds, with every member of its frame resolved.
pub fn resolve_plate_feature(
    document: &Document,
    parameters: &EvaluatedParameters,
    feature: EntityId,
) -> Result<(PlateDefinition, ResolvedPlate), DocumentError> {
    let plate = read_plate(document, feature)?;
    let definition = read_frame(document, plate.frame)?;
    let mut members = BTreeMap::new();
    for (member, feature) in frame_member_features(document, plate.frame) {
        let source = read_member(document, feature)?;
        let segment = frame_member_path(document, parameters, plate.frame, member)?;
        members.insert(
            member,
            resolve_member(document, parameters, &source, segment)?,
        );
    }
    let spec_stock = definition.joint(plate.node).and_then(|j| match plate.kind {
        PlateKind::Gusset => j.gusset.as_ref().map(|g| g.stock),
        PlateKind::EndCap => j.end_cap.as_ref().map(|c| c.stock),
    });
    if spec_stock != Some(plate.stock) {
        return Err(invalid(
            "This frame plate no longer matches its node; edit the frame",
        ));
    }
    let resolved = resolve_plate(
        document,
        parameters,
        &definition,
        plate.node,
        plate.kind,
        &members,
    )?;
    Ok((plate, resolved))
}

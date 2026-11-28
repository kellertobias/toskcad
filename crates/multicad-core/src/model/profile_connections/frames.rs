use super::{
    ProfileAttachment, ProfileConnectionKind, ProfileConnectionRequest, ProfileConnectorAnchor,
};
use crate::model::{MemberEnd, ProfileGrooveSide};
use crate::{
    document::{Document, DocumentError, EntityId},
    model::{
        ITEM_LINE_8_WIDTH_MM, ResolvedMember, resolve_occurrence_pose,
        source::invalid,
        weldment::vec3::{add, cross, distance, dot, scale, sub},
    },
    parameters::EvaluatedParameters,
    references::{ReferenceFrame, TopologySnapshot},
};
use std::collections::BTreeMap;

const MOUNT_TOLERANCE_MM: f64 = 0.001;
const ALIGNMENT_TOLERANCE: f64 = 1e-8;
const BRACKET_STATION_MM: f64 = 20.0;
const PLATE_PITCH_MM: f64 = 40.0;
pub const PROFILE_ACCESS_FROM_END_MM: f64 = 20.0;
pub const PROFILE_BARREL_DEPTH_MM: f64 = 16.0;
pub const PROFILE_ACCESS_RADIUS_MM: f64 = 10.0;
pub const PROFILE_PILOT_DEPTH_MM: f64 = 33.0;
pub const PROFILE_PILOT_RADIUS_MM: f64 = 3.5;
const NUT_LONG_SIDE_MM: f64 = 15.5;

/// Fastener frames point into the receiving groove. Access frames start at
/// the original exterior face and point inward along the radial bore.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProfileConnectionFrames {
    pub sites: [ReferenceFrame; 2],
    pub fasteners: [ReferenceFrame; 2],
    pub access: Option<[ReferenceFrame; 2]>,
}

fn footprint(kind: ProfileConnectionKind) -> f64 {
    if kind == ProfileConnectionKind::UniversalEnd {
        ITEM_LINE_8_WIDTH_MM / 2.0 - PROFILE_BARREL_DEPTH_MM / 2.0 + NUT_LONG_SIDE_MM
    } else {
        BRACKET_STATION_MM
    }
}

fn validate_station(station: f64, length: f64, footprint: f64) -> Result<(), DocumentError> {
    if !length.is_finite()
        || !station.is_finite()
        || !(0.0..=length).contains(&station)
        || station < footprint - MOUNT_TOLERANCE_MM
        || length - station < footprint - MOUNT_TOLERANCE_MM
    {
        return Err(invalid(format!(
            "Move the groove station at least {footprint} mm from both member ends to support the full fastening footprint"
        )));
    }
    Ok(())
}

/// End center or groove mouth center at station zero, in the current occurrence pose.
#[derive(Clone, Copy, Debug)]
pub struct ProfileStationDatum {
    pub frame: ReferenceFrame,
    pub length_mm: f64,
}

#[derive(Clone, Copy, Debug)]
pub enum ProfileStation {
    End,
    Literal(f64),
    Bound(f64),
}

/// Return exact replacement values for literal groove drafts. The supplied
/// datums must come from current member geometry in world coordinates.
pub fn snap_profile_connection_stations(
    kind: ProfileConnectionKind,
    [first, second]: [ProfileStationDatum; 2],
    stations: [ProfileStation; 2],
) -> Result<[Option<f64>; 2], DocumentError> {
    use ProfileStation::{Bound, End, Literal};
    for datum in [first, second] {
        datum.frame.validate().map_err(invalid)?;
        if !datum.length_mm.is_finite() || datum.length_mm <= 0. {
            return Err(invalid("The current profile length is unavailable"));
        }
    }
    let [a, b] = [first.frame, second.frame];
    let between = sub(b.origin_mm, a.origin_mm);
    let exact = match (kind, stations) {
        (ProfileConnectionKind::UniversalEnd, [End, Literal(_) | Bound(_)]) => {
            [None, Some(-dot(between, b.u))]
        }
        (ProfileConnectionKind::AngleBracket, [Literal(_) | Bound(_), Literal(_) | Bound(_)]) => {
            let delta = sub(
                scale(sub(a.normal(), b.normal()), BRACKET_STATION_MM),
                between,
            );
            [Some(-dot(delta, a.u)), Some(dot(delta, b.u))]
        }
        (ProfileConnectionKind::JoiningPlate, [Literal(_) | Bound(_), Bound(s)]) => {
            [Some(dot(add(between, scale(b.u, s)), a.u)), Some(s)]
        }
        (ProfileConnectionKind::JoiningPlate, [Literal(s) | Bound(s), Literal(_)]) => {
            [Some(s), Some(dot(sub(scale(a.u, s), between), b.u))]
        }
        _ => {
            return Err(invalid(
                "Choose the required groove and end anchors before snapping",
            ));
        }
    };
    let mut sites = [a, b];
    let mut replacements = [None; 2];
    for (index, datum) in [first, second].into_iter().enumerate() {
        let Some(exact) = exact[index] else { continue };
        let value = match stations[index] {
            Literal(current) => {
                if current != exact {
                    replacements[index] = Some(exact);
                }
                exact
            }
            Bound(value) if (value - exact).abs() <= MOUNT_TOLERANCE_MM => value,
            Bound(_) => {
                return Err(invalid(
                    "A bound groove station does not match the connector. Adjust its parameter or explicitly replace that station.",
                ));
            }
            End => unreachable!("anchor combinations checked above"),
        };
        validate_station(value, datum.length_mm, footprint(kind))?;
        sites[index].origin_mm = add(datum.frame.origin_mm, scale(datum.frame.u, value));
    }
    validate_mount(kind, sites, first.length_mm)?;
    Ok(replacements)
}

fn site(
    attachment: &ProfileAttachment,
    member: &ResolvedMember,
    parameters: &EvaluatedParameters,
    footprint: f64,
) -> Result<ReferenceFrame, DocumentError> {
    match &attachment.anchor {
        ProfileConnectorAnchor::Groove { side, .. } => {
            let station = attachment
                .groove_station(parameters)?
                .ok_or_else(|| invalid("A groove needs a station"))?;
            validate_station(station, member.length_mm(), footprint)?;
            member.groove_frame(*side, station)
        }
        ProfileConnectorAnchor::End { end } => member.slotted_end_frame(*end),
        ProfileConnectorAnchor::Meeting {} => Err(invalid(
            "A meeting groove is derived together with its partner member",
        )),
    }
}

fn inward(surface: ReferenceFrame) -> ReferenceFrame {
    ReferenceFrame {
        v: scale(surface.v, -1.0),
        ..surface
    }
}

pub fn resolve_profile_connection_frames(
    document: &Document,
    request: &ProfileConnectionRequest,
    members: [&ResolvedMember; 2],
    parameters: &EvaluatedParameters,
    revision: u64,
    snapshots: &BTreeMap<EntityId, TopologySnapshot>,
) -> Result<ProfileConnectionFrames, DocumentError> {
    request.validate()?;
    let footprint = footprint(request.kind);
    let resolve = |attachment: &ProfileAttachment, member: &ResolvedMember| {
        attachment.validate_member(document)?;
        let local = site(attachment, member, parameters, footprint)?;
        let pose = resolve_occurrence_pose(
            document,
            &attachment.occurrence,
            attachment.member.body,
            parameters,
            revision,
            snapshots,
        )?;
        Ok::<_, DocumentError>(ReferenceFrame {
            origin_mm: pose.point(local.origin_mm),
            u: pose.vector(local.u),
            v: pose.vector(local.v),
        })
    };
    let meeting = matches!(request.second.anchor, ProfileConnectorAnchor::Meeting {});
    let sites = if meeting {
        for attachment in [&request.first, &request.second] {
            attachment.validate_member(document)?;
        }
        meeting_sites(request, members)?
    } else {
        [
            resolve(&request.first, members[0])?,
            resolve(&request.second, members[1])?,
        ]
    };
    validate_mount(request.kind, sites, members[0].length_mm())
}

/// The groove of `member` whose outward normal is `normal`.
fn facing_groove(member: &ResolvedMember, normal: [f64; 3]) -> Option<ProfileGrooveSide> {
    ProfileGrooveSide::ALL.into_iter().find(|side| {
        member
            .groove_frame(*side, 0.)
            .is_ok_and(|f| dot(f.normal(), normal) > 1.0 - ALIGNMENT_TOLERANCE)
    })
}
/// The groove station of world point `p` on `member`, from its extended start.
fn station_of(member: &ResolvedMember, p: [f64; 3]) -> f64 {
    member.axial(p) - member.start_offset_mm()
}
/// Universal end fastener T-slot nuts reach this far from their station
/// toward the nearer and the farther end of the through member: the outer
/// screw sits half the barrel depth inside the profile half width, and each
/// nut extends its bore offset one way and its long side the other.
pub const MEETING_NUT_NEAR_MM: f64 =
    ITEM_LINE_8_WIDTH_MM / 2.0 - PROFILE_BARREL_DEPTH_MM / 2.0 + NUT_BORE_FROM_END_MM;
pub const MEETING_NUT_FAR_MM: f64 =
    ITEM_LINE_8_WIDTH_MM / 2.0 - PROFILE_BARREL_DEPTH_MM / 2.0 + NUT_LONG_SIDE_MM;
const NUT_BORE_FROM_END_MM: f64 = 7.5;

/// Sites of a frame fastener derived where the two members meet (CAD-442).
/// The first member butts onto the second; for a universal end fastener the
/// T-slot nuts turn their long side away from the nearer end of the through
/// member, so a flush corner holds them.
fn meeting_sites(
    request: &ProfileConnectionRequest,
    [first, second]: [&ResolvedMember; 2],
) -> Result<[ReferenceFrame; 2], DocumentError> {
    let end = match &request.first.anchor {
        ProfileConnectorAnchor::End { end } => *end,
        _ => {
            // The butting end is the one nearer the through member's axis.
            let off_axis = |end| {
                first.slotted_end_frame(end).map(|f| {
                    let d = sub(f.origin_mm, second.path.start);
                    let along = dot(d, second.frame.axis);
                    distance(d, scale(second.frame.axis, along))
                })
            };
            if off_axis(MemberEnd::Start)? <= off_axis(MemberEnd::End)? {
                MemberEnd::Start
            } else {
                MemberEnd::End
            }
        }
    };
    let face = first.slotted_end_frame(end)?;
    let toward = face.normal();
    let receiving = facing_groove(second, scale(toward, -1.0)).ok_or_else(|| {
        invalid(
            "The member end does not lie square against a groove of the member it meets; Line 8 fasteners need members square to each other",
        )
    })?;
    let length = second.length_mm();
    let meet = station_of(second, face.origin_mm);
    match request.kind {
        ProfileConnectionKind::UniversalEnd => {
            let near = meet.min(length - meet);
            let far = meet.max(length - meet);
            if near < MEETING_NUT_NEAR_MM - MOUNT_TOLERANCE_MM
                || far < MEETING_NUT_FAR_MM - MOUNT_TOLERANCE_MM
            {
                return Err(invalid(format!(
                    "The universal end fastener's T-slot nuts need {MEETING_NUT_NEAR_MM} mm to the nearer and {MEETING_NUT_FAR_MM} mm to the farther end of the through member; it has {near:.1} mm and {far:.1} mm"
                )));
            }
            let mut groove = second.groove_frame(receiving, meet)?;
            if length - meet < meet {
                // Nearer the end: turn the nuts' long side toward the start.
                groove.u = scale(groove.u, -1.0);
                groove.v = scale(groove.v, -1.0);
            }
            Ok([face, groove])
        }
        ProfileConnectionKind::AngleBracket => {
            // The bracket sits in the inside corner, on the side where more
            // of the through member lies.
            let inside = if length - meet >= meet {
                second.frame.axis
            } else {
                scale(second.frame.axis, -1.0)
            };
            let side = facing_groove(first, inside).ok_or_else(|| {
                invalid(
                    "The butting member has no groove facing along the through member; Line 8 brackets need members square to each other",
                )
            })?;
            let station = match end {
                MemberEnd::Start => BRACKET_STATION_MM,
                MemberEnd::End => first.length_mm() - BRACKET_STATION_MM,
            };
            validate_station(station, first.length_mm(), BRACKET_STATION_MM)?;
            let a = first.groove_frame(side, station)?;
            let target = add(
                a.origin_mm,
                scale(sub(inside, scale(toward, -1.0)), BRACKET_STATION_MM),
            );
            let at = station_of(second, target);
            validate_station(at, length, BRACKET_STATION_MM)?;
            Ok([a, second.groove_frame(receiving, at)?])
        }
        ProfileConnectionKind::JoiningPlate => Err(invalid(
            "A joining plate does not join members at a frame node",
        )),
    }
}

fn validate_mount(
    kind: ProfileConnectionKind,
    [first, second]: [ReferenceFrame; 2],
    first_length: f64,
) -> Result<ProfileConnectionFrames, DocumentError> {
    let half_width = ITEM_LINE_8_WIDTH_MM / 2.0;
    let universal_offset = half_width - PROFILE_BARREL_DEPTH_MM / 2.0;
    let normals = [first.normal(), second.normal()];
    let between = sub(second.origin_mm, first.origin_mm);
    let aligned = |a, b| dot(a, b) > 1.0 - ALIGNMENT_TOLERANCE;
    let parallel = |a, b| dot(a, b).abs() > 1.0 - ALIGNMENT_TOLERANCE;
    let perpendicular = |a, b| dot(a, b).abs() < ALIGNMENT_TOLERANCE;
    let close = |a, b| distance(a, b) <= MOUNT_TOLERANCE_MM;

    let (fasteners, access) = match kind {
        ProfileConnectionKind::AngleBracket => {
            if !perpendicular(normals[0], normals[1])
                || !parallel(first.u, normals[1])
                || !parallel(second.u, normals[0])
                || !close(
                    between,
                    scale(sub(normals[0], normals[1]), BRACKET_STATION_MM),
                )
            {
                return Err(invalid(
                    "The 40 mm angle needs perpendicular, inward-facing groove surfaces with both screw axes 20 mm from their shared corner. Adjust the member poses or groove stations.",
                ));
            }
            ([inward(first), inward(second)], None)
        }
        ProfileConnectionKind::JoiningPlate => {
            if !aligned(normals[0], normals[1])
                || !parallel(first.u, second.u)
                || dot(between, normals[0]).abs() > MOUNT_TOLERANCE_MM
                || dot(between, first.u).abs() > MOUNT_TOLERANCE_MM
                || (distance(between, [0.; 3]) - PLATE_PITCH_MM).abs() > MOUNT_TOLERANCE_MM
            {
                return Err(invalid(
                    "The flat plate needs coplanar parallel grooves 40 mm apart at the same longitudinal station. Adjust both groove stations or the member poses.",
                ));
            }
            ([inward(first), inward(second)], None)
        }
        ProfileConnectionKind::UniversalEnd => {
            if !aligned(normals[0], scale(normals[1], -1.0))
                || !close(first.origin_mm, second.origin_mm)
                || !(parallel(first.u, second.u) || parallel(first.v, second.u))
            {
                return Err(invalid(
                    "Align the member end face against the receiving groove. Its bore center must meet the selected station and one pair of host grooves must align with the receiving groove direction.",
                ));
            }
            if first_length
                < PROFILE_ACCESS_FROM_END_MM + PROFILE_ACCESS_RADIUS_MM + MOUNT_TOLERANCE_MM
            {
                return Err(invalid(
                    "The receiving end member is too short for the 20 mm access bores",
                ));
            }
            let at_end = sub(
                first.origin_mm,
                scale(normals[0], PROFILE_ACCESS_FROM_END_MM),
            );
            let fasteners = [-1.0, 1.0].map(|sign| ReferenceFrame {
                origin_mm: add(second.origin_mm, scale(second.u, sign * universal_offset)),
                ..inward(second)
            });
            let access = [-1.0, 1.0].map(|sign| {
                let side = scale(second.u, sign);
                ReferenceFrame {
                    origin_mm: add(at_end, scale(side, half_width)),
                    u: normals[0],
                    v: cross(scale(side, -1.0), normals[0]),
                }
            });
            (fasteners, Some(access))
        }
    };
    Ok(ProfileConnectionFrames {
        sites: [first, second],
        fasteners,
        access,
    })
}

//! A study has one independent coordinate. Every follower is evaluated from
//! that same input, never from another follower or a previous preview frame.
use super::super::{
    JointAnchor, JointCoordinate, JointParameters, JointPoseValue, JointValues, read_joint,
};
use crate::{
    assembly_inspection::MotionRangeQuery,
    constraint_sketch::Dimension,
    document::{Document, EntityId},
    model::length,
    parameters,
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

pub const MAX_MOTION_FOLLOWERS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionFollower {
    pub joint: EntityId,
    pub coordinate: JointCoordinate,
    /// Follower position in mm or radians at driver zero.
    pub offset: f64,
    pub drive: MotionDrive,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MotionDrive {
    /// Signed follower units per driver unit. Translations use mm, angles radians.
    Ratio { ratio: f64 },
    /// In-line crank travel from outer dead center.
    CrankSlider {
        radius_mm: f64,
        rod_mm: f64,
        reversed: bool,
    },
    /// Connecting rod angle at the slider pin, relative to the line of travel.
    CrankRod {
        radius_mm: f64,
        rod_mm: f64,
        reversed: bool,
    },
}

pub(crate) fn validate_followers(
    driver: EntityId,
    coordinate: JointCoordinate,
    followers: &[MotionFollower],
) -> Result<(), String> {
    if followers.len() > MAX_MOTION_FOLLOWERS {
        return Err(format!(
            "A study supports at most {MAX_MOTION_FOLLOWERS} followers"
        ));
    }
    let mut joints = BTreeSet::from([driver]);
    for follower in followers {
        if follower.joint.is_nil() || !joints.insert(follower.joint) {
            return Err("Choose a different joint for the driver and each follower".into());
        }
        if !follower.offset.is_finite() {
            return Err("A follower needs a finite offset".into());
        }
        match follower.drive {
            MotionDrive::Ratio { ratio } => {
                if !ratio.is_finite() || ratio == 0. {
                    return Err("A follower needs a finite nonzero ratio".into());
                }
            }
            MotionDrive::CrankSlider {
                radius_mm, rod_mm, ..
            }
            | MotionDrive::CrankRod {
                radius_mm, rod_mm, ..
            } => {
                let rod = matches!(follower.drive, MotionDrive::CrankRod { .. });
                if coordinate != JointCoordinate::Rotation
                    || (follower.coordinate == JointCoordinate::Rotation) != rod
                {
                    return Err(
                        "A rotating crank drives slider translation or connecting rod rotation"
                            .into(),
                    );
                }
                if !(rod_mm.is_finite() && radius_mm > 0. && radius_mm < rod_mm) {
                    return Err(
                        "A crank needs a positive radius and a longer connecting rod".into(),
                    );
                }
            }
        }
    }
    Ok(())
}

impl MotionFollower {
    /// Evaluate this follower at the driver's coordinate for an already
    /// validated study. Linear positions use millimetres and angles use radians.
    /// This does not evaluate joint limits or inspect geometry.
    pub fn position(self, input: f64) -> f64 {
        self.offset
            + match self.drive {
                MotionDrive::Ratio { ratio } => ratio * input,
                MotionDrive::CrankSlider {
                    radius_mm,
                    rod_mm,
                    reversed,
                } => {
                    let (sin, cos) = input.portable_sin_cos();
                    let y = radius_mm * sin;
                    let q = y / rod_mm;
                    // Rationalized L - sqrt(L² - y²) avoids loss near dead center.
                    let travel = radius_mm * (1. - cos) + y * q / (1. + (1. - q * q).sqrt());
                    if reversed { -travel } else { travel }
                }
                MotionDrive::CrankRod {
                    radius_mm,
                    rod_mm,
                    reversed,
                } => {
                    let angle = (radius_mm * input.portable_sin() / rod_mm).portable_asin();
                    if reversed { -angle } else { angle }
                }
            }
    }

    /// The rod is longer than the crank, so each output is monotone between
    /// adjacent dead centers (slider) or quarter turns (rod). A coarse sample
    /// grid may miss these extrema entirely.
    fn extrema(self, start: f64, end: f64) -> impl Iterator<Item = f64> {
        let phases = match self.drive {
            MotionDrive::Ratio { .. } => None,
            MotionDrive::CrankSlider { .. } => Some([0., PI]),
            MotionDrive::CrankRod { .. } => Some([-FRAC_PI_2, FRAC_PI_2]),
        };
        let interior = phases.into_iter().flatten().filter(move |phase| {
            ((start.min(end) - phase) / TAU).ceil() <= ((start.max(end) - phase) / TAU).floor()
        });
        [start, end]
            .into_iter()
            .chain(interior)
            .map(move |x| self.position(x))
    }
}

pub(super) fn motion_joint(
    document: &Document,
    id: EntityId,
    coordinate: JointCoordinate,
) -> Result<JointParameters, String> {
    let (joint, _) = read_joint(document, id).map_err(|error| error.to_string())?;
    let parameters = joint.parameters;
    if !parameters.kind.allows(coordinate) {
        return Err("The selected joint kind does not drive this coordinate".into());
    }
    Ok(parameters)
}

fn set_value(values: &mut JointValues, coordinate: JointCoordinate, value: f64) {
    match coordinate {
        JointCoordinate::X => values.translation[0] = length(value),
        JointCoordinate::Y => values.translation[1] = length(value),
        JointCoordinate::Z => values.translation[2] = length(value),
        JointCoordinate::Rotation => {
            values.rotation = Dimension::Literal {
                value,
                unit: "rad".into(),
            }
        }
    }
}

impl MotionRangeQuery {
    /// Preflight the entire travel against the current joint limits without
    /// implying that clearance between samples has been checked.
    pub fn validate_motion(&self, document: &Document) -> Result<(), String> {
        self.validate()?;
        self.expected.check(document, self.expected.revision)?;
        let parameters = parameters::evaluate(document).map_err(|e| e.to_string())?;
        let check = |joint: &mut JointParameters, coordinate, value| {
            if [&joint.moving, &joint.target]
                .iter()
                .any(|a| matches!(a, JointAnchor::GearPairFrame { .. }))
            {
                return Err("This relationship is controlled by a gear pair".into());
            }
            set_value(&mut joint.values, coordinate, value);
            joint.resolve(&parameters).map_err(|e| e.to_string())
        };
        let mut joint = motion_joint(document, self.joint, self.coordinate)?;
        for value in [self.start, self.end] {
            check(&mut joint, self.coordinate, value)?;
        }
        for (index, follower) in self.followers.iter().enumerate() {
            let mut joint = motion_joint(document, follower.joint, follower.coordinate)?;
            for value in follower.extrema(self.start, self.end) {
                check(&mut joint, follower.coordinate, value)
                    .map_err(|error| format!("Follower {}: {error}", index + 1))?;
            }
        }
        Ok(())
    }

    pub(crate) fn positions(
        &self,
        document: &Document,
        input: f64,
    ) -> Result<Vec<JointPoseValue>, String> {
        let position = |joint, coordinate, value| {
            let mut values = motion_joint(document, joint, coordinate)?.values;
            set_value(&mut values, coordinate, value);
            Ok(JointPoseValue { joint, values })
        };
        std::iter::once(position(self.joint, self.coordinate, input))
            .chain(
                self.followers
                    .iter()
                    .map(|f| position(f.joint, f.coordinate, f.position(input))),
            )
            .collect()
    }
}

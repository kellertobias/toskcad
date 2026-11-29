//! Per-member STEP for tube-laser CAM (CAD-443): one straight member solid
//! per file, placed in its member frame and named by its cut-group mark.
//!
//! The member frame puts the axis along +X, the section width direction
//! along +Y and the height direction along +Z, with the member's measured
//! axial extent from X = 0 to X = overall length, so CAM sees the bar
//! start at the origin. Y and Z keep the section where the member path
//! places it (the path runs along the X axis). One file is written per cut
//! group, from its first member; its quantity is reported with it.
use super::cut_group_mark;
use crate::{MemberRecord, Model, ModelError, error, group_cuts};
use multicad_core::document::{Document, EntityId};
use multicad_kernel::{RigidTransform, Solid};
use std::path::{Path, PathBuf};

/// One written member file.
#[derive(Clone, Debug, PartialEq)]
pub struct MemberStepFile {
    pub mark: String,
    pub part: EntityId,
    pub name: String,
    pub designation: String,
    pub quantity: usize,
    pub length_mm: f64,
    pub path: PathBuf,
    /// Volume of the solid read back from the written file.
    pub readback_volume_mm3: f64,
}

/// Write `solid` and read it back: one solid with the same volume, lying
/// from X = 0 to X = `length` along the member axis.
fn write_verified(solid: &Solid, path: &Path, length: f64) -> Result<f64, String> {
    solid.write_step(path).map_err(|e| e.to_string())?;
    let back = Solid::read_step(path, solid.geometry_policy()).map_err(|e| e.to_string())?;
    let (volume, expected) = (
        back.volume_mm3().map_err(|e| e.to_string())?,
        solid.volume_mm3().map_err(|e| e.to_string())?,
    );
    if back.solid_count().map_err(|e| e.to_string())? != 1 {
        return Err("the file does not hold exactly one solid".into());
    }
    if (volume - expected).abs() > 1e-9 * expected.abs().max(1.) {
        return Err(format!("read back {volume} mm³ of {expected} mm³"));
    }
    let b = back.bounds().map_err(|e| e.to_string())?;
    if b.min[0].abs() > READBACK_MM || (b.max[0] - length).abs() > READBACK_MM {
        return Err(format!(
            "the member spans X {} to {} mm, not 0 to {length} mm",
            b.min[0], b.max[0]
        ));
    }
    Ok(volume)
}
/// Placement agreement of the read-back member: within the 1e-5 mm cap.
const READBACK_MM: f64 = 1e-5;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The world-to-CAM transform of a member: rows axis, width and height
/// directions, X shifted so the measured span starts at 0.
pub fn cam_frame(record: &MemberRecord) -> Result<RigidTransform, ModelError> {
    let f = &record.frame;
    // A right-handed frame keeps the solid's handedness in the file.
    if dot(cross(f.axis, f.x), f.y) < 1. - 1e-9 {
        return Err(error(
            Some(record.part),
            "The member frame is not right-handed",
        ));
    }
    let start = record.path_start;
    Ok(RigidTransform {
        rotation: [f.axis, f.x, f.y],
        translation_mm: [
            -dot(f.axis, start) - record.span_mm[0],
            -dot(f.x, start),
            -dot(f.y, start),
        ],
    })
}

/// A file stem safe on every platform: letters, digits, `-` and `_`.
fn stem(mark: &str) -> String {
    mark.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

impl Model {
    /// Write one STEP file per cut group into `directory` (which must
    /// exist): `<mark>.step`, the first member of the group in its member
    /// frame. Members whose solid has no exact STEP writer are refused
    /// before any file is written.
    pub fn write_member_steps(
        &self,
        document: &Document,
        directory: &Path,
    ) -> Result<Vec<MemberStepFile>, ModelError> {
        if !directory.is_dir() {
            return Err(error(
                None,
                "Choose an existing folder for the member STEP files",
            ));
        }
        let records = self.member_cut_list(document)?;
        let groups = group_cuts(&records);
        let mut staged = vec![];
        for (index, g) in groups.iter().enumerate() {
            let record = records
                .iter()
                .find(|r| r.part == g.parts[0])
                .ok_or_else(|| error(Some(g.parts[0]), "The cut group lost its member"))?;
            let solid = self
                .snapshot()
                .bodies
                .get(&record.part)
                .and_then(|head| self.solid(*head))
                .ok_or_else(|| error(Some(record.part), "The member Part has no solid"))?;
            let placed = solid
                .transformed(cam_frame(record)?)
                .map_err(|e| error(Some(record.part), e))?;
            if !placed.supports_step_export() {
                return Err(error(
                    Some(record.part),
                    format!("{} has no exact STEP writer yet", record.name),
                ));
            }
            let mark = cut_group_mark(index);
            staged.push((
                placed,
                MemberStepFile {
                    path: directory.join(format!("{}.step", stem(&mark))),
                    mark,
                    part: record.part,
                    name: record.name.clone(),
                    designation: g.designation.clone(),
                    quantity: g.quantity,
                    length_mm: record.length_mm,
                    readback_volume_mm3: 0.,
                },
            ));
        }
        for (solid, file) in &mut staged {
            let partial = file.path.with_extension("partial.step");
            let written = write_verified(solid, &partial, file.length_mm).and_then(|volume| {
                std::fs::rename(&partial, &file.path).map_err(|e| e.to_string())?;
                Ok(volume)
            });
            match written {
                Ok(volume) => file.readback_volume_mm3 = volume,
                Err(cause) => {
                    let _ = std::fs::remove_file(&partial);
                    return Err(error(
                        Some(file.part),
                        format!("{}: STEP export failed: {cause}", file.mark),
                    ));
                }
            }
        }
        Ok(staged.into_iter().map(|(_, f)| f).collect())
    }
}

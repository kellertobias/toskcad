//! Captive hardware follows the sheet face, including its material side.
//! The cross section describes the installed envelope. It omits helixes,
//! weld nuggets, serrations and deformation during setting.
use super::{GeometryBackend, GeometryPolicy, SheetLayout, Solid, rust::Mount};
use crate::sheet_forming::{polygon_edges, shape_edges};
use multicad_core::{
    document::EntityId,
    model::{
        CaptiveKind, CutoutFace, CutoutSource, ResolvedCaptive, ResolvedPreset, SheetAttachment,
    },
    references::Origin,
};
use multicad_kernel::{CurvedEdge2d, CurvedProfile, PlaneFrame, RevolutionAxis};
use std::f64::consts::TAU;

pub(super) fn build(
    c: ResolvedCaptive,
    mount: &Mount,
    feature: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
) -> Result<Solid, String> {
    let outer = c.body_mm / 2.;
    let thread = c.thread.data().diameter / 2.;
    let inner = if c.item == CaptiveKind::ThreadedNut {
        thread
    } else {
        0.
    };
    // Axial coordinates run outward from the front surface. A pressed
    // pilot fills the receiving hole. A riveted one adds a rear collar.
    let mut points = Vec::new();
    if c.attachment == SheetAttachment::SpotWeld {
        points.push([inner, 0.]);
    } else {
        let rear: f64 = (0..3)
            .map(|i| (mount.rear[i] - mount.surface[i]) * mount.out[i])
            .sum();
        let pilot = c.hole_mm.ok_or("A captive pilot needs a mounting hole")? / 2.;
        if let Some(h) = c.upset_mm {
            points.extend([[inner, rear - h], [outer, rear - h], [outer, rear]]);
        } else {
            points.push([inner, rear]);
        }
        points.extend([[pilot, rear], [pilot, 0.]]);
    }
    points.extend([[outer, 0.], [outer, c.height_mm]]);
    if let Some(length) = c.length_mm {
        points.extend([[thread, c.height_mm], [thread, c.height_mm + length]]);
    }
    points.push([inner, c.height_mm + c.length_mm.unwrap_or_default()]);
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: mount.surface,
            u: mount.frame.u,
            v: mount.out,
        },
        outer: polygon_edges(&points),
        holes: vec![],
    };
    let axis = RevolutionAxis {
        origin_mm: mount.surface,
        direction: mount.out,
    };
    let origins = (0..points.len())
        .map(|index| Origin {
            source: feature,
            role: format!("sheet.captive.{:?}.{:?}.{index}", c.item, c.attachment),
        })
        .collect::<Vec<_>>();
    let revolve = match backend {
        GeometryBackend::Rust => Solid::rust_revolve_curved_profile_named,
        GeometryBackend::OpenCascade => Solid::revolve_curved_profile_named,
    };
    revolve(&profile, axis, TAU, feature, &origins, policy).map_err(|e| e.to_string())
}

/// Verify that each captive shoulder seats entirely on its web or leg,
/// even for welded studs with no receiving cut. Validate the face profile
/// with each seat replacing its own hole. These disks never enter the part.
pub(crate) fn check_seats(layout: &SheetLayout, policy: GeometryPolicy) -> Result<(), String> {
    let mut faces = Vec::new();
    for pattern in &layout.patterns {
        let seat = (pattern.face, pattern.side);
        if matches!(pattern.preset, ResolvedPreset::Captive(_)) && !faces.contains(&seat) {
            faces.push(seat);
        }
    }
    for (face, side) in faces {
        // Opposed welds may occupy the same coordinates on intact stock.
        // Riveted hardware has a full-width collar on both sides.
        let on_side = |p: &multicad_core::model::ResolvedPattern| matches!(&p.preset,ResolvedPreset::Captive(c) if p.side == side || c.attachment == SheetAttachment::Rivet);
        let mut profile = match face {
            CutoutFace::Base => layout.base.clone(),
            CutoutFace::Flange { index } => {
                let f = layout
                    .flanges
                    .iter()
                    .find(|f| f.flange.index == index as usize)
                    .ok_or("Missing captive mounting flange")?;
                let (w, h) = (f.width, f.flange.leg_mm);
                CurvedProfile {
                    frame: layout.frame,
                    outer: polygon_edges(&[[0., 0.], [w, 0.], [w, h], [0., h]]),
                    holes: vec![],
                }
            }
        };
        for cut in layout.cutouts.iter().filter(|cut| cut.face == face) {
            if let CutoutSource::Fastener { pattern, .. } = cut.source
                && on_side(&layout.patterns[pattern])
            {
                continue;
            }
            profile.holes.push(shape_edges(&cut.shape));
        }
        for pattern in layout
            .patterns
            .iter()
            .filter(|p| p.face == face && on_side(p))
        {
            let ResolvedPreset::Captive(c) = &pattern.preset else {
                continue;
            };
            let radius_mm = c.body_mm / 2.;
            for &center in &pattern.points {
                if face == CutoutFace::Base
                    && layout.flanges.iter().any(|f| {
                        layout.space().reliefs(f).into_iter().any(|corners| {
                            // Clamp the center to the oriented relief rectangle.
                            let delta = [center[0] - corners[0][0], center[1] - corners[0][1]];
                            let remaining = |edge: [f64; 2], axis: [f64; 2]| {
                                let dot = |v: [f64; 2]| v[0] * axis[0] + v[1] * axis[1];
                                let extent =
                                    dot([edge[0] - corners[0][0], edge[1] - corners[0][1]]).abs();
                                dot(delta) - dot(delta).clamp(0., extent)
                            };
                            let dx = remaining(corners[1], f.along);
                            let dy = remaining(corners[3], f.outward);
                            dx * dx + dy * dy <= radius_mm * radius_mm
                        })
                    })
                {
                    return Err("Move the captive fastener clear of the bend relief".into());
                }
                profile
                    .holes
                    .push(vec![CurvedEdge2d::Circle { center, radius_mm }]);
            }
        }
        let count = profile.outer.len() + profile.holes.iter().map(Vec::len).sum::<usize>();
        let origins = (0..count)
            .map(|index| Origin {
                source: layout.forming_feature,
                role: format!("seat.check.{index}"),
            })
            .collect::<Vec<_>>();
        Solid::rust_extrude_normal_profile_named(&profile, layout.thickness_mm, layout.forming_feature, &origins, policy)
            .map_err(|e| format!("Keep each captive body on its mounting face, clear of openings, edges and adjacent seats: {e}"))?;
    }
    Ok(())
}

//! A tangent chain of exact translations and revolutions. Adjacent legs
//! must prove that they meet at one cap and have disjoint interiors.
use super::*;
use crate::RevolutionAxis;
use multicad_core::model::spatial::Sketch;

impl Solid {
    pub fn rust_sweep_spatial_named(
        section: &CurvedProfile,
        path: &Sketch,
        feature: EntityId,
        origins: &[Origin],
        loft_end: Option<(&CurvedProfile, &[Origin])>,
        policy: GeometryPolicy,
    ) -> Result<Self, GeometryError> {
        path.validate().map_err(|e| input(e.to_string()))?;
        if path.segments.is_empty() || !section.holes.is_empty() {
            return Err(input(
                "Sweep needs a path and one outer profile without holes",
            ));
        }
        if let Some((end, end_origins)) = loft_end {
            certify(end, feature, end_origins, policy)?;
            if !end.holes.is_empty() || end.outer.len() != section.outer.len() {
                return Err(input(
                    "A curved Loft needs two matching profiles without holes",
                ));
            }
        }
        let mut profile = section.clone();
        let mut from = path.start;
        let mut result: Option<Self> = None;
        let mut sign = None;
        for segment in &path.segments {
            let frame = profile.frame;
            let normal = frame.normal();
            let bend = segment.bend(from).map_err(|e| input(e.to_string()))?;
            let direction = unit(if let Some(arc) = bend {
                cross(arc.axis, sub(from, arc.center))
            } else {
                sub(segment.end, from)
            })?;
            let alignment = dot(normal, direction).signum();
            if norm(cross(normal, direction)) > 1e-10
                || dot(normal, sub(from, frame.origin)).abs() > policy.linear_tolerance_mm
                || sign.is_some_and(|s| s != alignment)
            {
                return Err(input(
                    "Start normal to the profile. Join each arc and line tangentially in the forward direction.",
                ));
            }
            sign = Some(alignment);
            let leg = if let Some(arc) = bend {
                let axis = RevolutionAxis {
                    origin_mm: arc.center,
                    direction: arc.axis,
                };
                let radial = unit(sub(from, arc.center))?;
                let [min, _] = linear_range(
                    &profile.outer,
                    [dot(radial, frame.u), dot(radial, frame.v)],
                    policy,
                )?;
                if min + dot(sub(frame.origin, arc.center), radial) <= policy.linear_tolerance_mm {
                    return Err(input(
                        "Increase the bend radius so the profile clears the rotation axis",
                    ));
                }
                let leg = Self::rust_authored_revolution(
                    &profile,
                    axis,
                    arc.radians,
                    feature,
                    origins,
                    policy,
                )?;
                let turn = revolution::rotation(arc.center, arc.axis, arc.radians);
                profile.frame = PlaneFrame {
                    origin: turn.point(frame.origin),
                    u: turn.vector(frame.u),
                    v: turn.vector(frame.v),
                };
                leg
            } else {
                let displacement = sub(segment.end, from);
                let leg = Self::rust_authored_translation(
                    &profile,
                    displacement,
                    feature,
                    origins,
                    policy,
                )?;
                profile.frame.origin = add(frame.origin, displacement);
                leg
            };
            let body = leg
                .imported_brep_body()
                .ok_or_else(|| input("Missing retained sweep boundary"))?;
            let mut names = body
                .authored_naming()
                .ok_or_else(|| input("Missing sweep wall identities"))?
                .clone();
            for (edge, wall) in names.faces.iter_mut().skip(2).enumerate() {
                if let Some((_, end)) = loft_end {
                    wall.origins.push(end[edge].clone());
                }
                wall.origins[0].role = format!("side/{}/{}", segment.id, wall.origins[1].source);
                wall.origins.push(Origin {
                    source: segment.id,
                    role: "path.edge".into(),
                });
            }
            let leg = Self::from_authored_brep(body.solid.clone(), feature, names, policy)?;
            result = Some(match result {
                None => leg,
                Some(previous) => previous
                    .glued_brep_union(&leg, BooleanOperation::Union, policy)
                    .ok_or_else(|| input("Expected retained sweep boundaries"))??
                    .ok_or_else(|| input("The sweep legs have no shared cap"))?,
            });
            from = segment.end;
        }
        if let Some((end, _)) = loft_end {
            check_end(&profile, end, policy.linear_tolerance_mm)?;
        }
        result.ok_or_else(|| input("Empty 3D sweep path"))
    }
}

/// A constant-section curved Loft is exact only when the transported section
/// lands on every corresponding seam of the authored destination.
fn check_end(moved: &CurvedProfile, end: &CurvedProfile, tol: f64) -> Result<(), GeometryError> {
    let same = |p, q| norm(sub(moved.frame.point(p), end.frame.point(q))) <= tol;
    if norm(cross(moved.frame.normal(), end.frame.normal())) > 1e-10
        || !moved
            .outer
            .iter()
            .zip(&end.outer)
            .all(|(a, b)| match (a, b) {
                (
                    CurvedEdge2d::Circle {
                        center: p,
                        radius_mm: r,
                    },
                    CurvedEdge2d::Circle {
                        center: q,
                        radius_mm: s,
                    },
                ) => same(*p, *q) && (r - s).abs() <= tol,
                (CurvedEdge2d::Line { a: p, b: q }, CurvedEdge2d::Line { a: r, b: s }) => {
                    same(*p, *r) && same(*q, *s)
                }
                _ => false,
            })
    {
        return Err(input(
            "The curved centerline must carry the first circle or polygon exactly onto the final profile and seam",
        ));
    }
    Ok(())
}

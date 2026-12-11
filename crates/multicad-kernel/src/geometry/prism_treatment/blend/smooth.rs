//! Exact circular sections with a quintic radius from zero to the full fillet.
use super::{
    Chart, Curve, Edge, EntityId, Face, FaceName, GeometryError, GeometryPolicy, Loop, NurbsCurve,
    P2, P3, Plan, Seg, Solid, Surface, build_boundary, cross3, failure, finish_plan, flat, invalid,
    mix3, profile, refused, section_volume, sub3,
};
use multicad_rust_kernel::brep::NurbsSurface;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};

const RISE: [f64; 6] = [0., 0., 0., 1., 1., 1.];
const FALL: [f64; 6] = [1., 1., 1., 0., 0., 0.];

pub(in super::super) fn build_smooth(
    plan: &Plan,
    feature: EntityId,
    policy: GeometryPolicy,
) -> Result<Solid, GeometryError> {
    if let Some(runout) = super::arc_runout::Runout::for_pair(plan, false) {
        return runout.build(plan, feature, policy);
    }
    let chart = Chart {
        frame: plan.frame,
        normal: plan.frame.normal(),
    };
    let selected: Vec<_> = (0..2)
        .flat_map(|level| (0..plan.ring.len()).map(move |k| (level, k)))
        .filter(|&(level, k)| plan.flag(level, k))
        .collect();
    let [(level, k)] = selected.as_slice() else {
        let boundary = selected.iter().find_map(|&(level, k)| {
            if !plan.flag(level, plan.prev[k]) {
                Some((level, plan.seg(k).start(), "start"))
            } else if !plan.flag(level, plan.next[k]) {
                Some((level, plan.seg(k).end(), "end"))
            } else {
                None
            }
        });
        return Err(match boundary {
            Some((level, point, end)) => boundary_error(
                &chart,
                plan.at(level, point, 0.),
                end,
                "Smooth supports one straight rim edge",
            ),
            None => refused(
                "Smooth termination needs an untreated edge at each end. Choose Cut for a closed rim.",
            ),
        });
    };
    let (level, k) = (*level, *k);
    let segment = plan.seg(k);
    let Seg::Line { a, b } = segment else {
        return Err(boundary_error(
            &chart,
            plan.at(level, segment.start(), 0.),
            "start",
            "Smooth requires a straight edge",
        ));
    };
    let start = plan.at(level, a, 0.);
    let end = plan.at(level, b, 0.);
    let axis = segment.start_tangent();
    let inset = segment.inward(a);
    let minimum = policy.minimum_feature_mm;
    let radius = plan.size;
    let length = profile::norm(profile::sub(b, a));
    let runout = 2. * radius;
    let previous = plan.prev[k];
    let next = plan.next[k];
    let before = plan.seg(previous);
    let after = plan.seg(next);
    let tolerance = policy.linear_tolerance_mm;
    for (point, end, preceding, following, clear) in [
        (
            start,
            "start",
            before.end_tangent(),
            axis,
            projected_range(before, a, axis)[1] <= tolerance,
        ),
        (
            end,
            "end",
            axis,
            after.start_tangent(),
            projected_range(after, a, axis)[0] >= length - tolerance,
        ),
    ] {
        let square = profile::dot(preceding, following).abs() <= 1e-8
            && profile::cross(preceding, following) > 0.;
        let tangent = profile::norm(profile::sub(preceding, following)) <= 1e-8;
        if !clear || (!square && !tangent) {
            return Err(boundary_error(
                &chart,
                point,
                end,
                "Smooth requires a tangent or square untreated neighbour outside the runout",
            ));
        }
    }
    if length - 2. * runout < minimum || plan.span[1] - plan.span[0] - radius < minimum {
        return Err(boundary_error(
            &chart,
            start,
            "start and end",
            "There is insufficient room for the runouts. Reduce the radius",
        ));
    }
    // Test the whole swept strip against other profile segments, including holes.
    for (index, other) in plan.ring.iter().copied().enumerate() {
        if [previous, k, next].contains(&index) {
            continue;
        }
        let along = projected_range(other, a, axis);
        let across = projected_range(other, a, inset);
        if along[1] >= 0. && along[0] <= length && across[0] <= radius + minimum && across[1] >= 0.
        {
            return Err(boundary_error(
                &chart,
                start,
                "start and end",
                "The fillet strip is too close to another profile edge. Reduce the radius",
            ));
        }
    }
    let mut untreated = plan.clone();
    let origins = untreated.caps[level][k].take().ok_or_else(invalid)?;
    let expected = section_volume(&untreated)
        - (1. - FRAC_PI_4) * radius * radius * (length - 2. * runout + 2. * runout * 181. / 462.);
    let (mut boundary, mut names) = build_boundary(&untreated, policy)?;
    let cap = level;
    let side = k + 2;
    let side_uses = &boundary.faces[side].loops[0].uses;
    let edge = boundary.faces[cap]
        .loops
        .iter()
        .flat_map(|ring| &ring.uses)
        .map(|&(edge, _)| edge)
        .find(|edge| side_uses.iter().any(|&(other, _)| *edge == other))
        .ok_or_else(invalid)?;
    let [a_vertex, b_vertex] = boundary.edges[edge].vertices;
    let t = flat(axis);
    let h = flat(inset);
    let d = [0., 0., plan.level(level).1];
    let left = mix3(start, runout, t);
    let right = mix3(end, -runout, t);
    let mut vertex = |p| {
        boundary.vertices.push(chart.point(p));
        boundary.vertices.len() - 1
    };
    let stations = [left, right].map(|p| [vertex(mix3(p, radius, h)), vertex(mix3(p, radius, d))]);
    let mut add_edge = |existing, curve, vertices: [usize; 2]| {
        let new_edge = Edge::new(
            curve,
            vertices,
            vertices.map(|v| boundary.vertices[v]),
            tolerance,
        )
        .map_err(failure)?;
        Ok::<_, GeometryError>(if let Some(index) = existing {
            boundary.edges[index] = new_edge;
            index
        } else {
            boundary.edges.push(new_edge);
            boundary.edges.len() - 1
        })
    };
    let mut chain = |direction: P3, column, existing| {
        let first = mix3(left, radius, direction);
        let last = mix3(right, radius, direction);
        let trim = |from, along, law: [f64; 6]| {
            let points = law
                .into_iter()
                .enumerate()
                .map(|(i, weight)| {
                    let center = mix3(from, i as f64 * runout / 5., along);
                    chart.point(mix3(center, radius * weight, direction))
                })
                .collect();
            NurbsCurve::new(5, points, None, vec![0., 1.], vec![6, 6])
                .map(|curve| Curve::nurbs(curve, tolerance))
                .map_err(failure)
        };
        let first_vertex = stations[0][column];
        let last_vertex = stations[1][column];
        Ok::<_, GeometryError>([
            add_edge(existing, trim(start, t, RISE)?, [a_vertex, first_vertex])?,
            add_edge(
                None,
                Curve::Line {
                    origin: chart.point(first),
                    direction: chart.vector(sub3(last, first)),
                },
                [first_vertex, last_vertex],
            )?,
            add_edge(None, trim(right, t, FALL)?, [last_vertex, b_vertex])?,
        ])
    };
    let rim = chain(h, 0, Some(edge))?;
    let tangent = chain(d, 1, None)?;
    let negative_h = h.map(|x| -x);
    let seam = |at| Curve::Circle {
        frame: chart.frame(
            mix3(mix3(at, radius, h), radius, d),
            negative_h,
            d.map(|x| -x),
        ),
        radius,
    };
    let [s0, s1] = [
        add_edge(None, seam(left), [stations[0][1], stations[0][0]])?,
        add_edge(None, seam(right), [stations[1][1], stations[1][0]])?,
    ];
    replace_edge(&mut boundary.faces[cap], edge, rim);
    replace_edge(&mut boundary.faces[side], edge, tangent);
    let taper = |from, axis| {
        let mut points = Vec::with_capacity(18);
        let mut weights = Vec::with_capacity(18);
        for (offset, weight) in [(d, 1.), ([0.; 3], FRAC_1_SQRT_2), (h, 1.)] {
            for (i, coefficient) in RISE.into_iter().enumerate() {
                let center = mix3(from, i as f64 * runout / 5., axis);
                points.push(chart.point(mix3(center, radius * coefficient, offset)));
                weights.push(weight);
            }
        }
        NurbsSurface::new(
            [2, 5],
            [3, 6],
            points,
            Some(weights),
            [vec![0., 1.], vec![0., 1.]],
            [vec![3, 3], vec![6, 6]],
        )
        .map(|surface| Surface::nurbs(surface, tolerance))
        .map_err(failure)
    };
    let cylinder = Surface::Cylinder {
        frame: chart.frame(
            mix3(mix3(left, radius, h), radius, d),
            negative_h,
            cross3(t, negative_h),
        ),
        radius,
    };
    let top = level == 1;
    for (region, surface, same_sense, mut uses) in [
        (
            "start",
            taper(start, t)?,
            !top,
            vec![(tangent[0], true), (s0, true), (rim[0], false)],
        ),
        (
            "middle",
            cylinder,
            true,
            vec![(tangent[1], true), (s1, true), (rim[1], false), (s0, false)],
        ),
        (
            "end",
            taper(end, t.map(|c| -c))?,
            top,
            vec![(tangent[2], true), (rim[2], false), (s1, false)],
        ),
    ] {
        if !top {
            uses.reverse();
            for (_, forward) in &mut uses {
                *forward = !*forward;
            }
        }
        boundary.shells[0].faces.push(boundary.faces.len());
        boundary.faces.push(Face {
            surface,
            same_sense,
            loops: vec![Loop { uses, vertex: None }],
        });
        let mut face_origins = origins.clone();
        face_origins.push(super::Origin {
            source: feature,
            role: format!("smooth-runout/{region}"),
        });
        names.push(FaceName {
            origins: face_origins,
            support: None,
            anchor: None,
        });
    }
    finish_plan(plan, boundary, names, feature, policy, expected).map_err(|error| {
        boundary_error(
            &chart,
            start,
            "start and end",
            &format!("The runout could not form a closed solid ({error})"),
        )
    })
}

fn boundary_error(chart: &Chart, point: P3, end: &str, reason: &str) -> GeometryError {
    let [x, y, z] = chart.point(point);
    refused(format!(
        "Smooth termination at the {end} near ({x:.3}, {y:.3}, {z:.3}) mm in Part coordinates is unavailable. {reason}. Choose Cut to keep the selection."
    ))
}

fn projected_range(segment: Seg, origin: P2, axis: P2) -> [f64; 2] {
    let projection = |point| profile::dot(axis, profile::sub(point, origin));
    let a = projection(segment.start());
    let b = projection(segment.end());
    let mut range = [a.min(b), a.max(b)];
    if let Seg::Arc { c, r, .. } = segment {
        for (i, sign) in [-1., 1.].into_iter().enumerate() {
            let p = profile::add(c, profile::scale(axis, sign * r));
            let at = segment.position(p);
            if segment.full() || (at >= 0. && at <= segment.sweep()) {
                range[i] = projection(p);
            }
        }
    }
    range
}

fn replace_edge(face: &mut Face, edge: usize, chain: [usize; 3]) {
    for ring in &mut face.loops {
        if let Some(index) = ring.uses.iter().position(|&(id, _)| id == edge) {
            let forward = ring.uses[index].1;
            let ids = if forward {
                chain
            } else {
                [chain[2], chain[1], chain[0]]
            };
            ring.uses.splice(index..=index, ids.map(|id| (id, forward)));
        }
    }
}

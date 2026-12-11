//! Circular fillet whose radius tapers along a previously rounded rim corner.

use super::{
    Chart, Corner, Curve, EntityId, FaceName, GeometryError, GeometryPolicy, Kind, NurbsCurve,
    Origin, P2, P3, Plan, Seg, Solid, Surface, build_boundary_with_runout, failure, finish_plan,
    profile, section_volume,
};
use multicad_rust_kernel::brep::NurbsSurface;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};

pub(super) struct Runout {
    level: usize,
    arc: usize,
    joint: usize,
    center: P3,
    radial: [P2; 3],
    arc_radius: f64,
    radius: f64,
    depth_direction: f64,
    origin: Origin,
}

impl Runout {
    pub(super) fn for_pair(plan: &Plan, require_collapsed: bool) -> Option<Self> {
        if plan.kind != Kind::Fillet || plan.loops.len() != 1 {
            return None;
        }
        let picked: Vec<_> = (0..2)
            .flat_map(|level| (0..plan.ring.len()).map(move |k| (level, k)))
            .filter(|&(level, k)| plan.flag(level, k))
            .collect();
        let &[(level, first), (other_level, second)] = picked.as_slice() else {
            return None;
        };
        if level != other_level {
            return None;
        }
        let (arc, line) = if matches!(plan.seg(first), Seg::Line { .. }) {
            (second, first)
        } else {
            (first, second)
        };
        let segment = plan.seg(arc);
        let Seg::Arc {
            c,
            r,
            a,
            b,
            cw: false,
        } = segment
        else {
            return None;
        };
        if !matches!(plan.seg(line), Seg::Line { .. })
            || plan.size > r
            || (require_collapsed && !plan.collapsed(level, arc))
            || segment.sweep() > FRAC_PI_2 + 1e-10
            || segment.full()
        {
            return None;
        }
        let joint = if plan.prev[arc] == line {
            arc
        } else if plan.next[arc] == line {
            line
        } else {
            return None;
        };
        // The narrow construction is a convex rim whose rounded segment
        // meets both neighbours tangentially.
        if (0..plan.ring.len()).any(|k| {
            !matches!(
                profile::corner(plan.previous(k), plan.seg(k)),
                Some(Corner::Smooth | Corner::Convex)
            )
        }) || [arc, plan.next[arc]]
            .into_iter()
            .any(|k| profile::corner(plan.previous(k), plan.seg(k)) != Some(Corner::Smooth))
        {
            return None;
        }
        let (z, depth_direction) = plan.level(level);
        Some(Self {
            level,
            arc,
            joint,
            center: [c[0], c[1], z],
            radial: [
                profile::unit(profile::sub(a, c)),
                segment.bisector(),
                profile::unit(profile::sub(b, c)),
            ],
            arc_radius: r,
            radius: plan.size,
            depth_direction,
            origin: plan.caps[level][arc].as_ref()?.first()?.clone(),
        })
    }

    pub(super) fn matches(&self, level: usize, k: usize) -> bool {
        level == self.level && k == self.arc
    }

    pub(super) fn joins(&self, level: usize, k: usize) -> bool {
        level == self.level && k == self.joint
    }

    pub(super) fn joint(&self) -> usize {
        self.joint
    }

    pub(super) fn face_name(&self) -> FaceName {
        FaceName {
            origins: vec![self.origin.clone()],
            support: None,
            anchor: None,
        }
    }

    pub(super) fn build(
        &self,
        plan: &Plan,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Solid, GeometryError> {
        let mut straight = plan.clone();
        straight.caps[self.level][self.arc] = None;
        let (boundary, names) = build_boundary_with_runout(&straight, policy, Some(self))?;
        let expected = section_volume(&straight) - self.removed_volume();
        finish_plan(&straight, boundary, names, feature, policy, expected)
    }

    fn radius_controls(&self) -> [f64; 6] {
        if self.joint == self.arc {
            [self.radius, self.radius, self.radius, 0., 0., 0.]
        } else {
            [0., 0., 0., self.radius, self.radius, self.radius]
        }
    }

    pub(super) fn geometry(
        &self,
        chart: &Chart,
        tolerance: f64,
    ) -> Result<(Curve, Curve, Surface), GeometryError> {
        // Homogeneous product of a rational quadratic arc with the quintic
        // radius law. The three meridian rows form an exact quarter circle
        // at every station, including the zero-radius endpoint.
        const QUADRATIC: [f64; 3] = [1., 2., 1.];
        const QUINTIC: [f64; 6] = [1., 5., 10., 10., 5., 1.];
        const PRODUCT: [f64; 8] = [1., 7., 21., 35., 35., 21., 7., 1.];
        let middle_weight = (0.5 * (1. + profile::dot(self.radial[0], self.radial[2]))).sqrt();
        let arc_weights = [1., middle_weight, 1.];
        let controls = self.radius_controls();
        let mut weights = [0.; 8];
        let mut rows = [[[0.; 3]; 8]; 3];
        for (i, weighted_radial) in self.radial.into_iter().enumerate() {
            for (j, radius) in controls.into_iter().enumerate() {
                let k = i + j;
                let factor = QUADRATIC[i] * QUINTIC[j] / PRODUCT[k];
                let weight = factor * arc_weights[i];
                weights[k] += weight;
                for (row, reach, depth) in [
                    (0, self.arc_radius, radius * self.depth_direction),
                    (1, self.arc_radius, 0.),
                    (2, self.arc_radius - radius, 0.),
                ] {
                    for (axis, coordinate) in weighted_radial.into_iter().enumerate() {
                        rows[row][k][axis] += factor * reach * coordinate;
                    }
                    rows[row][k][2] += weight * depth;
                }
            }
        }
        for row in &mut rows {
            for (point, weight) in row.iter_mut().zip(weights) {
                *point = chart.point(std::array::from_fn(|i| self.center[i] + point[i] / weight));
            }
        }
        let trim = |row: [P3; 8]| {
            NurbsCurve::new(
                7,
                row.to_vec(),
                Some(weights.to_vec()),
                vec![0., 1.],
                vec![8, 8],
            )
            .map(|curve| Curve::nurbs(curve, tolerance))
            .map_err(failure)
        };
        let tangent = trim(rows[0])?;
        let rim = trim(rows[2])?;
        let surface_weights = [1., FRAC_1_SQRT_2, 1.]
            .into_iter()
            .flat_map(|meridian| weights.map(|weight| weight * meridian))
            .collect();
        let surface = NurbsSurface::new(
            [2, 7],
            [3, 8],
            rows.into_iter().flatten().collect(),
            Some(surface_weights),
            [vec![0., 1.], vec![0., 1.]],
            [vec![3, 3], vec![8, 8]],
        )
        .map(|surface| Surface::nurbs(surface, tolerance))
        .map_err(failure)?;
        Ok((rim, tangent, surface))
    }

    fn removed_volume(&self) -> f64 {
        let [a, mid, b] = self.radial;
        profile::gauss_legendre(64)
            .into_iter()
            .map(|(x, weight)| {
                let t = (x + 1.) / 2.;
                let p = std::array::from_fn(|i| {
                    (1. - t).powi(2) * a[i] + 2. * t * (1. - t) * mid[i] + t * t * b[i]
                });
                let rate = std::array::from_fn(|i| {
                    -2. * (1. - t) * a[i] + 2. * (1. - 2. * t) * mid[i] + 2. * t * b[i]
                });
                let angle_rate = profile::cross(p, rate) / profile::dot(p, p);
                let u = if self.joint == self.arc { 1. - t } else { t };
                let radius = self.radius * u.powi(3) * (10. - 15. * u + 6. * u * u);
                let removed_section = (1. - FRAC_PI_4) * radius.powi(2)
                    - (5. / 6. - FRAC_PI_4) * radius.powi(3) / self.arc_radius;
                removed_section * self.arc_radius * angle_rate * weight / 2.
            })
            .sum()
    }
}

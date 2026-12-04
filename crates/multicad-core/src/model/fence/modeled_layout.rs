//! Rigid section placement on the same solved route used by the Wall tool.
use super::MAX_FENCE_MEMBERS;
use crate::{
    constraint_sketch::SplineBasis,
    document::DocumentError,
    model::{ResolvedWallRoute, RigidPose, common::cardinal_sin_cos, source::invalid},
    sketch::Geometry,
};
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

// A modeled section keeps its exact native length. This tolerance only locates
// its next route contact, including on an independently evaluated spline.
const CONTACT_MM: f64 = 1e-5;
const MAX_SPLINE_SUBDIVISIONS: usize = 65_536;
const MAX_SPLINE_DEPTH: u8 = 56;

type Point = [f64; 2];

/// Native component bounds in its own coordinates. Components run along +X.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModeledFenceSection {
    pub bounds_min_mm: [f64; 3],
    pub bounds_max_mm: [f64; 3],
    pub base_z_mm: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModeledFenceLayout {
    pub placements: Vec<RigidPose>,
    pub fit_issues: Vec<String>,
}

/// Place complete modeled sections in route order. Each source edge starts a
/// new run so no section straddles a joint. Short tails remain explicit gaps.
/// The exact source points define each chord. The original component is placed
/// rigidly and centered across that chord with its bottom at the fence base.
pub fn layout_modeled_fence_route(
    route: &ResolvedWallRoute,
    section: ModeledFenceSection,
) -> Result<ModeledFenceLayout, DocumentError> {
    let [minimum, maximum] = [section.bounds_min_mm, section.bounds_max_mm];
    if minimum
        .into_iter()
        .chain(maximum)
        .chain([section.base_z_mm])
        .any(|value| !value.is_finite() || value.abs() > 1e9)
        || (0..3).any(|axis| maximum[axis] - minimum[axis] <= CONTACT_MM)
    {
        return Err(invalid(
            "Choose a modeled fence section with valid native bounds",
        ));
    }
    let mut plan = Plan {
        section,
        length: maximum[0] - minimum[0],
        half_depth: (maximum[1] - minimum[1]) / 2.,
        placements: Vec::new(),
        footprints: Vec::new(),
        fit_issues: Vec::new(),
        spline_budget: MAX_SPLINE_SUBDIVISIONS,
    };
    for (index, curve) in route.curves.iter().enumerate() {
        curve.validate()?;
        let count = plan.placements.len();
        let has_tail = match curve {
            Geometry::Line { a, b, .. } => plan.line(*a, *b)?,
            Geometry::Arc {
                center,
                a,
                b,
                clockwise,
                ..
            } => {
                let a = sub(*a, *center);
                let b = sub(*b, *center);
                let start = a[1].portable_atan2(a[0]);
                let end = b[1].portable_atan2(b[0]);
                let sign = if *clockwise { -1. } else { 1. };
                plan.circular(
                    *center,
                    norm(a),
                    start,
                    (sign * (end - start)).rem_euclid(TAU),
                    sign,
                )?
            }
            Geometry::Circle {
                center, radius_mm, ..
            } => plan.circular(*center, *radius_mm, 0., TAU, 1.)?,
            Geometry::BSpline { poles, basis, .. } => plan.spline(poles, basis)?,
            Geometry::Rectangle { .. } => {
                return Err(invalid(
                    "Choose individual lines for a rectangular fence route",
                ));
            }
        };
        let number = index + 1;
        if count == plan.placements.len() {
            plan.fit_issues.push(format!(
                "No complete {} mm section fits on route curve {number}.",
                measurement(plan.length)
            ));
        } else if has_tail {
            plan.fit_issues.push(format!(
                "Route curve {number} has an end gap. A full {} mm section cannot fit there.",
                measurement(plan.length)
            ));
        }
    }
    if plan.placements.is_empty() {
        return Err(invalid(format!(
            "No complete {} mm section fits on the chosen route. Choose a smaller modeled section or a longer or gentler route.",
            measurement(plan.length)
        )));
    }
    let mut overlaps = plan
        .footprints
        .windows(2)
        .filter(|pair| pair[0].overlaps(pair[1]))
        .count();
    if route.closed
        && plan.footprints.len() > 2
        && plan.footprints[0].overlaps(*plan.footprints.last().expect("at least three sections"))
    {
        overlaps += 1;
    }
    if overlaps > 0 {
        let joints = if overlaps == 1 { "join" } else { "joins" };
        plan.fit_issues.push(format!(
            "Modeled section bounds overlap at {overlaps} {joints}. Check the fit around turns."
        ));
    }
    Ok(ModeledFenceLayout {
        placements: plan.placements,
        fit_issues: plan.fit_issues,
    })
}

struct Plan {
    section: ModeledFenceSection,
    length: f64,
    half_depth: f64,
    placements: Vec<RigidPose>,
    footprints: Vec<Footprint>,
    fit_issues: Vec<String>,
    spline_budget: usize,
}

impl Plan {
    fn add(&mut self, start: Point, end: Point) -> Result<(), DocumentError> {
        if self.placements.len() == MAX_FENCE_MEMBERS {
            return Err(invalid(format!(
                "A fence run can place at most {MAX_FENCE_MEMBERS} modeled sections"
            )));
        }
        let chord = sub(end, start);
        let chord_length = norm(chord);
        if (chord_length - self.length).abs() > CONTACT_MM {
            return Err(invalid(
                "Cannot resolve an exact-length section chord on this fence route",
            ));
        }
        let along = scale(chord, 1. / chord_length);
        let normal = [-along[1], along[0]];
        let x = self.section.bounds_min_mm[0];
        let y = self.section.bounds_min_mm[1].midpoint(self.section.bounds_max_mm[1]);
        let origin = sub(sub(start, scale(along, x)), scale(normal, y));
        let pose = RigidPose {
            rotation: [
                [along[0], normal[0], 0.],
                [along[1], normal[1], 0.],
                [0., 0., 1.],
            ],
            translation_mm: [
                origin[0],
                origin[1],
                self.section.base_z_mm - self.section.bounds_min_mm[2],
            ],
        };
        pose.validate()?;
        self.placements.push(pose);
        self.footprints.push(Footprint {
            center: add(start, scale(along, self.length / 2.)),
            along,
            normal,
            half_length: self.length / 2.,
            half_depth: self.half_depth,
        });
        Ok(())
    }

    fn whole_steps(&self, extent: f64, step: f64) -> Result<usize, DocumentError> {
        let count = ((extent + CONTACT_MM * 0.25) / step).floor();
        if count > (MAX_FENCE_MEMBERS - self.placements.len()) as f64 {
            return Err(invalid(format!(
                "A fence run can place at most {MAX_FENCE_MEMBERS} modeled sections"
            )));
        }
        Ok(count as usize)
    }

    fn line(&mut self, a: Point, b: Point) -> Result<bool, DocumentError> {
        let length = norm(sub(b, a));
        let along = scale(sub(b, a), 1. / length);
        let count = self.whole_steps(length, self.length)?;
        let point = |index: usize| add(a, scale(along, self.length * index as f64));
        let point_data = (0..=count).map(point).collect::<Vec<_>>();
        for pair in point_data.windows(2) {
            self.add(pair[0], pair[1])?;
        }
        Ok(length - count as f64 * self.length > CONTACT_MM)
    }

    fn circular(
        &mut self,
        center: Point,
        radius: f64,
        start: f64,
        sweep: f64,
        sign: f64,
    ) -> Result<bool, DocumentError> {
        if self.length > 2. * radius + CONTACT_MM * 0.25 {
            return Ok(true);
        }
        let angle = 2. * (self.length / (2. * radius)).min(1.).portable_asin();
        let count = self.whole_steps(sweep * radius, angle * radius)?;
        let point = |index: usize| {
            let (sin, cos) = cardinal_sin_cos((sign * angle).mul_add(index as f64, start));
            add(center, scale([cos, sin], radius))
        };
        let point_data = (0..=count).map(point).collect::<Vec<_>>();
        for pair in point_data.windows(2) {
            self.add(pair[0], pair[1])?;
        }
        Ok((sweep - count as f64 * angle) * radius > CONTACT_MM)
    }

    fn spline(&mut self, poles: &[Point], basis: &SplineBasis) -> Result<bool, DocumentError> {
        let mut start = poles[0];
        let mut has_tail = false;
        for pair in basis.knots.windows(2) {
            let (local_poles, local_basis) = basis.segment(poles, pair[0], pair[1])?;
            let mut curve = Bezier::new(&local_poles, local_basis.weights.as_deref());
            loop {
                let Some((t, point)) =
                    curve.first_contact(start, self.length, &mut self.spline_budget)?
                else {
                    has_tail = curve.distance_bound(start) > CONTACT_MM;
                    break;
                };
                self.add(start, point)?;
                start = point;
                if t == 1. {
                    has_tail = false;
                    break;
                }
                curve = curve.split(t).1;
            }
        }
        Ok(has_tail)
    }
}

#[derive(Clone, Copy)]
struct Footprint {
    center: Point,
    along: Point,
    normal: Point,
    half_length: f64,
    half_depth: f64,
}
impl Footprint {
    fn overlaps(self, other: Self) -> bool {
        let delta = sub(other.center, self.center);
        [self.along, self.normal, other.along, other.normal]
            .into_iter()
            .all(|axis| {
                let reach = |rect: Self| {
                    rect.half_length * dot(rect.along, axis).abs()
                        + rect.half_depth * dot(rect.normal, axis).abs()
                };
                dot(delta, axis).abs() + CONTACT_MM < reach(self) + reach(other)
            })
    }
}

/// Positive weights bound a rational Bezier span inside its Cartesian control
/// hull. Subdivision proves the prefix cannot reach a section length before
/// locating an endpoint on the actual curve within the contact tolerance.
struct Bezier(Vec<[f64; 3]>);
impl Bezier {
    fn new(points: &[Point], weights: Option<&[f64]>) -> Self {
        Self(
            points
                .iter()
                .enumerate()
                .map(|(index, &[x, y])| {
                    let w = weights.map_or(1., |values| values[index]);
                    [x * w, y * w, w]
                })
                .collect(),
        )
    }

    fn cartesian([x, y, w]: [f64; 3]) -> Point {
        [x / w, y / w]
    }

    fn distance_bound(&self, center: Point) -> f64 {
        self.0
            .iter()
            .map(|&point| norm(sub(Self::cartesian(point), center)))
            .fold(0., f64::max)
    }

    fn split(&self, t: f64) -> (Self, Self) {
        let mut left = Vec::with_capacity(self.0.len());
        let mut right = Vec::with_capacity(self.0.len());
        let mut row = self.0.clone();
        while let Some(&first) = row.first() {
            left.push(first);
            right.push(*row.last().expect("nonempty row"));
            for i in 0..row.len() - 1 {
                row[i] = std::array::from_fn(|axis| {
                    (row[i + 1][axis] - row[i][axis]).mul_add(t, row[i][axis])
                });
            }
            row.pop();
        }
        right.reverse();
        (Self(left), Self(right))
    }

    fn first_contact(
        &self,
        center: Point,
        length: f64,
        budget: &mut usize,
    ) -> Result<Option<(f64, Point)>, DocumentError> {
        self.contact_in(center, length, [0., 1.], 0, budget)
    }

    fn contact_in(
        &self,
        center: Point,
        length: f64,
        range: [f64; 2],
        depth: u8,
        budget: &mut usize,
    ) -> Result<Option<(f64, Point)>, DocumentError> {
        let unresolved = || {
            invalid(
                "Cannot resolve this spline fence fit at the model tolerance. Choose a smaller modeled section or simplify the spline.",
            )
        };
        *budget = budget.checked_sub(1).ok_or_else(unresolved)?;
        let distance = |point| norm(sub(Self::cartesian(point), center));
        let first = self.0[0];
        let last = *self.0.last().expect("validated spline controls");
        let near = |value: f64| (value - length).abs() <= CONTACT_MM * 0.25;
        if self.distance_bound(center) < length - CONTACT_MM * 0.25 {
            return Ok(None);
        }
        if near(distance(first)) {
            return Ok(Some((range[0], Self::cartesian(first))));
        }
        let middle = range[0].midpoint(range[1]);
        if depth == MAX_SPLINE_DEPTH || middle == range[0] || middle == range[1] {
            if (distance(last) - length).abs() <= CONTACT_MM * 0.5 {
                return Ok(Some((range[1], Self::cartesian(last))));
            }
            return Err(unresolved());
        }
        let (left, right) = self.split(0.5);
        if let Some(hit) = left.contact_in(center, length, [range[0], middle], depth + 1, budget)? {
            return Ok(Some(hit));
        }
        right.contact_in(center, length, [middle, range[1]], depth + 1, budget)
    }
}

fn measurement(value: f64) -> String {
    // Avoid a message implying precision smaller than the applicable tolerance.
    format!("{value:.5}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn scale([x, y]: Point, s: f64) -> Point {
    [x * s, y * s]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0].mul_add(b[0], a[1] * b[1])
}
fn norm([x, y]: Point) -> f64 {
    x.portable_hypot(y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{document::EntityId, model::resolve_wall_route};

    const SECTION: ModeledFenceSection = ModeledFenceSection {
        bounds_min_mm: [-120., 40., -10.],
        bounds_max_mm: [880., 200., 670.],
        base_z_mm: 80.,
    };

    fn line(a: Point, b: Point) -> Geometry {
        Geometry::Line {
            id: EntityId::new(),
            a,
            b,
        }
    }

    fn contacts(pose: RigidPose) -> ([f64; 3], [f64; 3]) {
        (
            pose.point([-120., 120., -10.]),
            pose.point([880., 120., -10.]),
        )
    }

    #[test]
    fn rigid_modeled_fence_accepts_an_exact_spline_end_contact_without_a_gap() {
        let route = resolve_wall_route(&[Geometry::BSpline {
            id: EntityId::new(),
            poles: vec![[0., 0.], [250., 200.], [750., 200.], [1000., 0.]],
            basis: SplineBasis::open_uniform(3, 4).unwrap(),
        }])
        .unwrap();
        let layout = layout_modeled_fence_route(&route, SECTION).unwrap();
        assert_eq!(layout.placements.len(), 1);
        assert!(layout.fit_issues.is_empty());
        let (_, end) = contacts(layout.placements[0]);
        assert!(norm(sub([end[0], end[1]], [1000., 0.])) <= CONTACT_MM);
    }

    #[test]
    fn rigid_modeled_fence_follows_one_mixed_chain_and_leaves_unfilled_curve_ends() {
        let route = resolve_wall_route(&[
            line([500., 500.], [2500., 500.]),
            Geometry::Arc {
                id: EntityId::new(),
                center: [2500., 1500.],
                a: [2500., 500.],
                b: [3500., 1500.],
                clockwise: false,
            },
            Geometry::BSpline {
                id: EntityId::new(),
                poles: vec![
                    [3500., 1500.],
                    [3500., 2300.],
                    [4200., 3100.],
                    [4900., 3100.],
                ],
                basis: SplineBasis::open_uniform(3, 4).unwrap(),
            },
        ])
        .unwrap();
        let layout = layout_modeled_fence_route(&route, SECTION).unwrap();
        let p = layout.placements;
        assert_eq!(p.len(), 5);
        assert_eq!(contacts(p[0]), ([500., 500., 80.], [1500., 500., 80.]));
        assert_eq!(contacts(p[1]), ([1500., 500., 80.], [2500., 500., 80.]));
        let (arc_start, arc_end) = contacts(p[2]);
        assert_eq!(arc_start, [2500., 500., 80.]);
        assert!((norm([arc_end[0] - 2500., arc_end[1] - 1500.]) - 1000.).abs() < CONTACT_MM);
        assert_eq!(contacts(p[3]).0, [3500., 1500., 80.]);
        let (spline_previous_end, spline_next_start) = (contacts(p[3]).1, contacts(p[4]).0);
        assert!(
            norm([
                spline_previous_end[0] - spline_next_start[0],
                spline_previous_end[1] - spline_next_start[1]
            ]) < CONTACT_MM
        );
        for pose in p {
            pose.validate().unwrap();
            let (start, end) = contacts(pose);
            assert!((norm([end[0] - start[0], end[1] - start[1]]) - 1000.).abs() < 1e-9);
            assert_eq!(pose.point([0., 0., 670.])[2], 760.);
        }
        assert!(
            layout
                .fit_issues
                .iter()
                .any(|issue| issue.starts_with("Route curve 2 has an end gap"))
        );
        assert!(
            layout
                .fit_issues
                .iter()
                .any(|issue| issue.starts_with("Route curve 3 has an end gap"))
        );
    }

    #[test]
    fn rigid_modeled_fence_closes_a_circle_and_locates_a_rational_spline_chord() {
        let closed = resolve_wall_route(&[Geometry::Circle {
            id: EntityId::new(),
            center: [0., 0.],
            radius_mm: 1000.,
        }])
        .unwrap();
        let layout = layout_modeled_fence_route(&closed, SECTION).unwrap();
        assert_eq!(layout.placements.len(), 6);
        let (start, end) = (
            contacts(layout.placements[0]).0,
            contacts(layout.placements[5]).1,
        );
        assert!(norm([start[0] - end[0], start[1] - end[1]]) < CONTACT_MM);
        assert!(
            layout
                .fit_issues
                .iter()
                .all(|issue| !issue.contains("end gap"))
        );

        let mut basis = SplineBasis::open_uniform(2, 3).unwrap();
        basis.weights = Some(vec![1., std::f64::consts::FRAC_1_SQRT_2, 1.]);
        let rational = resolve_wall_route(&[Geometry::BSpline {
            id: EntityId::new(),
            poles: vec![[1000., 0.], [1000., 1000.], [0., 1000.]],
            basis,
        }])
        .unwrap();
        let layout = layout_modeled_fence_route(&rational, SECTION).unwrap();
        let [pose] = layout.placements.as_slice() else {
            panic!("a quarter circle admits one section")
        };
        let (start, end) = contacts(*pose);
        assert_eq!(start, [1000., 0., 80.]);
        assert!((end[0] - 500.).abs() < CONTACT_MM);
        assert!((end[1] - 500. * 3_f64.sqrt()).abs() < CONTACT_MM);
    }

    #[test]
    fn rigid_modeled_fence_reports_sharp_overlap_and_short_runs_without_resizing() {
        let route = resolve_wall_route(&[
            line([0., 0.], [1000., 0.]),
            line([1000., 0.], [1000., 1000.]),
            line([1000., 1000.], [1250., 1000.]),
        ])
        .unwrap();
        let layout = layout_modeled_fence_route(&route, SECTION).unwrap();
        assert_eq!(layout.placements.len(), 2);
        assert_eq!(
            contacts(layout.placements[1]),
            ([1000., 0., 80.], [1000., 1000., 80.])
        );
        assert!(
            layout
                .fit_issues
                .iter()
                .any(|text| text.starts_with("No complete 1000 mm section fits on route curve 3"))
        );
        assert!(
            layout
                .fit_issues
                .iter()
                .any(|text| text.contains("bounds overlap at 1 join"))
        );
        let short = resolve_wall_route(&[line([1000., 1000.], [1250., 1000.])]).unwrap();
        assert!(
            layout_modeled_fence_route(&short, SECTION)
                .unwrap_err()
                .to_string()
                .contains("No complete 1000 mm section fits")
        );
    }
}

//! Native boundaries derived from the exact authored path. Straight and round
//! spans offset analytically. General spline offsets are certified against
//! their source before the resulting cubic bounds are admitted to a solid.
use super::{error, sweep_wall_profile};
use crate::{GeometryBackend, ModelError};
use multicad_core::{
    constraint_sketch::SplineBasis,
    document::EntityId,
    model::{ResolvedWall, ResolvedWallRoute},
    references::Origin,
    sketch::{Frame, Geometry},
    sketch_regions::{ExactCurve, QueryControl, RegionQueries},
};
use multicad_kernel::{CurvedProfile, GeometryPolicy, NativeRegionQueries, PlaneFrame, Solid};
use multicad_precision::PortableMath as _;

mod spline;

type Point = [f64; 2];

pub(crate) fn world_curves(
    curves: Vec<Geometry>,
    frame: Frame,
    sketch: EntityId,
) -> Result<Vec<Geometry>, ModelError> {
    if frame.u[2].abs().max(frame.v[2].abs()) > 1e-9 {
        return Err(error(
            Some(sketch),
            "Choose a horizontal sketch for a wall path",
        ));
    }
    let world = |p| {
        let [x, y, _] = frame.point(p);
        [x, y]
    };
    curves
        .into_iter()
        .map(|curve| {
            Ok(match curve {
                Geometry::Line { id, a, b } => Geometry::Line {
                    id,
                    a: world(a),
                    b: world(b),
                },
                Geometry::Arc {
                    id,
                    center,
                    a,
                    b,
                    clockwise,
                } => Geometry::Arc {
                    id,
                    center: world(center),
                    a: world(a),
                    b: world(b),
                    clockwise: clockwise ^ (frame.n[2] < 0.),
                },
                Geometry::Circle {
                    id,
                    center,
                    radius_mm,
                } => Geometry::Circle {
                    id,
                    center: world(center),
                    radius_mm,
                },
                Geometry::BSpline { id, poles, basis } => Geometry::BSpline {
                    id,
                    poles: poles.into_iter().map(world).collect(),
                    basis,
                },
                Geometry::Rectangle { id, .. } => {
                    return Err(error(
                        Some(id),
                        "Select individual line, arc, circle, or spline curves for a wall path",
                    ));
                }
            })
        })
        .collect()
}

pub(crate) fn build(
    wall: &ResolvedWall,
    route: &ResolvedWallRoute,
    id: EntityId,
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, ModelError> {
    let (left, right) = wall
        .physical_face_offsets()
        .map_err(|e| error(Some(id), e))?;
    let native = PathGeometry {
        wall: id,
        policy,
        queries: NativeRegionQueries::analytic(policy).map_err(|e| error(Some(id), e))?,
        control: QueryControl::new(interrupt),
    };
    let [outer, hole] = native.boundaries(route, left, right)?;
    let origins = outer
        .iter()
        .chain(&hole)
        .map(|piece| piece.origin.clone())
        .collect::<Vec<_>>();
    let convert = |pieces: Vec<RegionEdge>| {
        pieces
            .iter()
            .map(|edge| NativeRegionQueries::curve(&edge.curve))
            .collect::<Vec<_>>()
    };
    let profile = CurvedProfile {
        frame: PlaneFrame {
            origin: [0., 0., wall.base_z_mm],
            ..Default::default()
        },
        outer: convert(outer),
        holes: if hole.is_empty() {
            vec![]
        } else {
            vec![convert(hole)]
        },
    };
    let solid = sweep_wall_profile(
        &profile,
        [0., 0., wall.height_mm],
        id,
        &origins,
        policy,
        backend,
    )?;
    if solid.solid_count().map_err(|e| error(Some(id), e))? != 1 {
        return Err(error(
            Some(id),
            "A curved wall path must form one connected solid",
        ));
    }
    Ok(solid)
}

#[derive(Clone)]
struct RegionEdge {
    curve: ExactCurve,
    origin: Origin,
}

struct PathGeometry<'a> {
    wall: EntityId,
    policy: GeometryPolicy,
    queries: NativeRegionQueries,
    control: QueryControl<'a>,
}

impl PathGeometry<'_> {
    fn fail(&self, message: impl std::fmt::Display) -> ModelError {
        error(Some(self.wall), message)
    }

    fn boundaries(
        &self,
        route: &ResolvedWallRoute,
        left: f64,
        right: f64,
    ) -> Result<[Vec<RegionEdge>; 2], ModelError> {
        if let [
            Geometry::Circle {
                id,
                center,
                radius_mm,
            },
        ] = route.curves.as_slice()
        {
            let ring = |offset, role| {
                let radius = radius_mm - offset;
                if radius < self.policy.minimum_feature_mm {
                    return Err(
                        self.fail("Wall alignment or thickness consumes the circular path radius")
                    );
                }
                Ok(vec![edge(
                    *id,
                    role,
                    ExactCurve::Circle {
                        center: *center,
                        radius_mm: radius,
                    },
                )])
            };
            return Ok([
                ring(right, "wall.route.right")?,
                ring(left, "wall.route.left")?,
            ]);
        }
        let mut left = self.rail(route, left, "left")?;
        let mut right = self.rail(route, right, "right")?;
        if route.closed {
            let area = |wire: &[RegionEdge]| {
                let edges = wire.iter().map(RegionEdge::query_edge).collect::<Vec<_>>();
                self.queries
                    .signed_area_with_control(
                        &edges,
                        self.policy.linear_tolerance_mm,
                        &self.control,
                    )
                    .map(f64::abs)
                    .map_err(|e| self.fail(e))
            };
            if area(&left)? > area(&right)? {
                std::mem::swap(&mut left, &mut right);
            }
            return Ok([right, left]);
        }
        let [left_start, left_end] = [
            ends(&left[0].curve).0,
            ends(&left.last().expect("route rail").curve).1,
        ];
        let [right_start, right_end] = [
            ends(&right[0].curve).0,
            ends(&right.last().expect("route rail").curve).1,
        ];
        right.push(edge(
            self.wall,
            "wall.route.end",
            ExactCurve::Line {
                a: right_end,
                b: left_end,
            },
        ));
        right.extend(left.into_iter().rev().map(|e| RegionEdge {
            curve: reversed(e.curve),
            origin: e.origin,
        }));
        right.push(edge(
            self.wall,
            "wall.route.start",
            ExactCurve::Line {
                a: left_start,
                b: right_start,
            },
        ));
        Ok([right, vec![]])
    }

    fn rail(
        &self,
        route: &ResolvedWallRoute,
        distance: f64,
        side: &str,
    ) -> Result<Vec<RegionEdge>, ModelError> {
        let mut originals = Vec::new();
        let mut rail = Vec::new();
        for geometry in &route.curves {
            self.control.step().map_err(|e| self.fail(e))?;
            let curve = match geometry {
                Geometry::Line { a, b, .. } => ExactCurve::Line { a: *a, b: *b },
                Geometry::Arc {
                    center,
                    a,
                    b,
                    clockwise,
                    ..
                } => ExactCurve::Arc {
                    center: *center,
                    a: *a,
                    b: *b,
                    clockwise: *clockwise,
                },
                Geometry::BSpline { poles, basis, .. } => ExactCurve::BSpline {
                    poles: poles.clone(),
                    basis: basis.clone(),
                },
                _ => return Err(self.fail("Unsupported member in a connected wall path")),
            };
            let offset = self.offset(&curve, distance)?;
            originals.push(curve);
            rail.push(edge(geometry.id(), &format!("wall.route.{side}"), offset));
        }
        let count = rail.len();
        let mut after = vec![None; count];
        let joins = if route.closed { count } else { count - 1 };
        for i in 0..joins {
            self.control.step().map_err(|e| self.fail(e))?;
            let j = (i + 1) % count;
            let incoming = self.tangent(&originals[i], true)?;
            let outgoing = self.tangent(&originals[j], false)?;
            let turn = cross(incoming, outgoing);
            let (_, a) = ends(&rail[i].curve);
            let (b, _) = ends(&rail[j].curve);
            let tolerance = self.policy.linear_tolerance_mm;
            if norm(sub(a, b)) <= tolerance {
                if a != b {
                    if matches!(rail[i].curve, ExactCurve::Arc { .. }) {
                        snap_spline_end(&mut rail[j].curve, false, a);
                    } else if matches!(rail[j].curve, ExactCurve::Arc { .. }) {
                        snap_spline_end(&mut rail[i].curve, true, b);
                    }
                }
                continue;
            }
            if turn.abs() <= 1e-10 {
                return Err(
                    self.fail("Wall path has an unresolved tangent join or reverses direction")
                );
            }
            if turn * distance < 0. {
                let center = ends(&originals[i]).1;
                after[i] = Some(edge(
                    rail[i].origin.source,
                    &format!("wall.route.{side}.corner"),
                    ExactCurve::Arc {
                        center,
                        a,
                        b,
                        clockwise: turn < 0.,
                    },
                ));
            } else {
                let (before, following) =
                    self.trim_inner(&rail[i].curve, &rail[j].curve, i == j)?;
                rail[i].curve = before;
                rail[j].curve = following;
            }
        }
        Ok(rail
            .into_iter()
            .zip(after)
            .flat_map(|(edge, join)| std::iter::once(edge).chain(join))
            .collect())
    }

    fn tangent(&self, curve: &ExactCurve, end: bool) -> Result<Point, ModelError> {
        let native = NativeRegionQueries::curve(curve);
        let interval = native.domain(self.policy).map_err(|e| self.fail(e))?;
        let v = native
            .evaluate(interval[usize::from(end)], self.policy)
            .map_err(|e| self.fail(e))?
            .derivative;
        let length = norm(v);
        if !length.is_finite() || length <= 1e-12 {
            return Err(self.fail("Wall path has a tangent that cannot be resolved"));
        }
        Ok(mul(v, 1. / length))
    }

    fn offset(&self, curve: &ExactCurve, distance: f64) -> Result<ExactCurve, ModelError> {
        if distance == 0.
            && !matches!(curve, ExactCurve::BSpline { basis, .. } if basis.degree > 3 || basis.weights.is_some())
        {
            return Ok(curve.clone());
        }
        Ok(match curve {
            ExactCurve::Line { a, b } => {
                let n = mul(left(self.tangent(curve, false)?), distance);
                ExactCurve::Line {
                    a: add(*a, n),
                    b: add(*b, n),
                }
            }
            ExactCurve::Arc {
                center,
                a,
                b,
                clockwise,
            } => {
                let radius = norm(sub(*a, *center));
                let offset = radius + if *clockwise { distance } else { -distance };
                if offset < self.policy.minimum_feature_mm {
                    return Err(
                        self.fail("Wall alignment or thickness consumes the path arc radius")
                    );
                }
                let radial = |point| {
                    let vector = sub(point, *center);
                    add(*center, mul(vector, offset / norm(vector)))
                };
                ExactCurve::Arc {
                    center: *center,
                    a: radial(*a),
                    b: radial(*b),
                    clockwise: *clockwise,
                }
            }
            ExactCurve::BSpline { poles, basis } => spline::offset(self, poles, basis, distance)?,
            ExactCurve::Circle { .. } => unreachable!("handled as closed wall"),
        })
    }

    fn trim_inner(
        &self,
        before: &ExactCurve,
        after: &ExactCurve,
        same_span: bool,
    ) -> Result<(ExactCurve, ExactCurve), ModelError> {
        let tolerance = self.policy.linear_tolerance_mm;
        let fail = || {
            self.fail("Wall offsets cannot meet on the inside of a corner; use a larger bend or a thinner wall")
        };
        let hits = if same_span {
            self.queries
                .self_intersections_with_control(before, tolerance, &self.control)
        } else {
            self.queries
                .intersections_with_control(before, after, tolerance, &self.control)
        }
        .map_err(|e| self.fail(e))?;
        if hits.overlap {
            return Err(fail());
        }
        let join_a = ends(before).1;
        let join_b = ends(after).0;
        let join = hits
            .points
            .into_iter()
            .min_by(|a, b| {
                let score = |p| norm(sub(p, join_a)) + norm(sub(p, join_b));
                score(*a).total_cmp(&score(*b))
            })
            .ok_or_else(fail)?;
        let parameter = |curve, end| {
            self.queries
                .project_parameters_with_control(curve, join, tolerance, &self.control)
                .map_err(|e| self.fail(e))?
                .into_iter()
                .filter(|s| s.distance_mm <= tolerance)
                .min_by(|a, b| {
                    let distance_to_join = |t: f64| if end { 1. - t } else { t };
                    distance_to_join(a.parameter).total_cmp(&distance_to_join(b.parameter))
                })
                .map(|s| s.parameter)
                .ok_or_else(fail)
        };
        let end = parameter(before, true)?;
        let start = parameter(after, false)?;
        let trim = |curve, a, b| {
            self.queries
                .curve_segment_with_control(curve, a, b, tolerance, &self.control)
                .map_err(|e| self.fail(e))
        };
        if same_span {
            let curve = trim(before, start, end)?;
            return Ok((curve.clone(), curve));
        }
        Ok((trim(before, 0., end)?, trim(after, start, 1.)?))
    }
}

impl RegionEdge {
    fn query_edge(&self) -> multicad_core::sketch_regions::Edge {
        multicad_core::sketch_regions::Edge {
            authored: self.origin.source,
            reversed: false,
            fragment: None,
            curve: self.curve.clone(),
        }
    }
}

fn edge(source: EntityId, role: &str, curve: ExactCurve) -> RegionEdge {
    RegionEdge {
        curve,
        origin: Origin {
            source,
            role: role.to_owned(),
        },
    }
}

fn ends(curve: &ExactCurve) -> (Point, Point) {
    match curve {
        ExactCurve::Line { a, b } | ExactCurve::Arc { a, b, .. } => (*a, *b),
        ExactCurve::BSpline { poles, .. } => (poles[0], poles[poles.len() - 1]),
        ExactCurve::Circle { center, radius_mm } => {
            let p = add(*center, [*radius_mm, 0.]);
            (p, p)
        }
    }
}

/// Reconcile a sub-tolerance seam with its exact circular endpoint. Moving
/// the first two or last two poles by the same amount keeps the tangent. The
/// positive-weight spline stays within this small control displacement.
fn snap_spline_end(curve: &mut ExactCurve, at_end: bool, point: Point) {
    let ExactCurve::BSpline { poles, .. } = curve else {
        return;
    };
    let (end, adjacent) = if at_end {
        (poles.len() - 1, poles.len() - 2)
    } else {
        (0, 1)
    };
    poles[adjacent] = add(poles[adjacent], sub(point, poles[end]));
    poles[end] = point;
}

fn reversed(curve: ExactCurve) -> ExactCurve {
    match curve {
        ExactCurve::Line { a, b } => ExactCurve::Line { a: b, b: a },
        ExactCurve::Arc {
            center,
            a,
            b,
            clockwise,
        } => ExactCurve::Arc {
            center,
            a: b,
            b: a,
            clockwise: !clockwise,
        },
        ExactCurve::BSpline {
            mut poles,
            mut basis,
        } => {
            poles.reverse();
            let sum = basis.knots[0] + basis.knots[basis.knots.len() - 1];
            basis.knots.reverse();
            basis.knots.iter_mut().for_each(|k| *k = sum - *k);
            basis.multiplicities.reverse();
            if let Some(weights) = &mut basis.weights {
                weights.reverse();
            }
            ExactCurve::BSpline { poles, basis }
        }
        ExactCurve::Circle { .. } => curve,
    }
}

fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}
fn mul(p: Point, s: f64) -> Point {
    [s * p[0], s * p[1]]
}
fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn norm(p: Point) -> f64 {
    p[0].portable_hypot(p[1])
}
fn left(p: Point) -> Point {
    [-p[1], p[0]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walls::{WallCut, project_plan};
    use multicad_core::drawings::{VectorCurve, VectorRole};
    use multicad_core::model::{Justification, resolve_wall_route};
    use multicad_kernel::{DrawingProjection, DrawingSolid};

    fn wall(justification: Justification) -> ResolvedWall {
        ResolvedWall {
            junctions: vec![],
            layers: None,
            points: vec![],
            closed: false,
            base_z_mm: 100.,
            thickness_mm: 200.,
            height_mm: 2400.,
            justification,
            openings: vec![],
            cutouts: vec![],
        }
    }

    fn native(route: &[Geometry], alignment: Justification) -> Solid {
        build(
            &wall(alignment),
            &resolve_wall_route(route).unwrap(),
            EntityId::new(),
            GeometryPolicy::default(),
            GeometryBackend::Rust,
            None,
        )
        .unwrap()
    }

    #[test]
    fn round_wall_is_an_exact_annular_prism_for_all_alignment_options() {
        let source = [Geometry::Circle {
            id: EntityId::new(),
            center: [1000., 1500.],
            radius_mm: 1000.,
        }];
        for (alignment, [inside, outside]) in [
            (Justification::Left, [800., 1000.]),
            (Justification::Center, [900., 1100.]),
            (Justification::Right, [1000., 1200.]),
        ] {
            let solid = native(&source, alignment);
            let (annulus, frame) = solid.rust_annulus_data().unwrap();
            assert_eq!(frame.origin, [1000., 1500., 100.]);
            assert_eq!(annulus.inner_radius_mm(), inside);
            assert_eq!(annulus.outer_radius_mm(), outside);
            assert_eq!(annulus.height_mm(), 2400.);
        }
    }

    #[test]
    fn mixed_wall_native_plan_keeps_analytic_arcs_and_spline_edges() {
        let source = [
            Geometry::Line {
                id: EntityId::new(),
                a: [500., 500.],
                b: [2500., 500.],
            },
            Geometry::Arc {
                id: EntityId::new(),
                center: [2500., 1500.],
                a: [2500., 500.],
                b: [3500., 1500.],
                clockwise: false,
            },
            Geometry::BSpline {
                id: EntityId::new(),
                // Independently solved spline and arc endpoints can differ
                // below the native linear tolerance at a tangent join.
                poles: vec![
                    [3500., 1500. + 4e-8],
                    [3500., 2300. + 4e-8],
                    [4200., 3100.],
                    [4900., 3100.],
                ],
                basis: SplineBasis::open_uniform(3, 4).unwrap(),
            },
        ];
        let mixed = native(&source, Justification::Center);
        assert_eq!(mixed.solid_count().unwrap(), 1);
        let bounds = mixed.bounds().unwrap();
        assert_eq!([bounds.min[2], bounds.max[2]], [100., 2500.]);
        let legacy = native(
            &[Geometry::Line {
                id: EntityId::new(),
                a: [0., -400.],
                b: [3500., -400.],
            }],
            Justification::Center,
        );
        let projected = project_plan(
            &[
                DrawingSolid {
                    solid: &mixed,
                    hatch: None,
                },
                DrawingSolid {
                    solid: &legacy,
                    hatch: None,
                },
            ],
            DrawingProjection {
                chord_tolerance_mm: 0.25,
                ..Default::default()
            },
            0.,
            &[
                WallCut {
                    index: 0,
                    feature: EntityId::new(),
                    base_z: 100.,
                    cut_z: 1100.,
                    top_z: 2500.,
                    curved: true,
                },
                WallCut {
                    index: 1,
                    feature: EntityId::new(),
                    base_z: 100.,
                    cut_z: 1100.,
                    top_z: 2500.,
                    curved: false,
                },
            ],
        )
        .unwrap();
        let curved: Vec<_> = projected
            .iter()
            .filter(|v| v.source_index == 0 && v.role == VectorRole::Section)
            .collect();
        for radius in [900., 1100.] {
            assert!(curved.iter().any(|v| matches!(v.curve, VectorCurve::Ellipse { major_mm, .. } if (major_mm - radius).abs() < 1e-6)));
        }
        assert!(
            curved
                .iter()
                .any(|v| matches!(v.curve, VectorCurve::BSpline { .. }))
        );
        assert!(
            projected
                .iter()
                .any(|p| p.source_index == 1 && p.role == VectorRole::Section)
        );
    }

    #[test]
    fn spline_boundary_stays_on_requested_normal_offset() {
        let poles = [[0., 0.], [400., 800.], [1000., 900.], [1500., 600.]];
        let mut basis = SplineBasis::open_uniform(3, 4).unwrap();
        basis.weights = Some(vec![1., 0.85, 1.2, 1.]);
        let policy = GeometryPolicy::default();
        let path = PathGeometry {
            wall: EntityId::new(),
            policy,
            queries: NativeRegionQueries::analytic(policy).unwrap(),
            control: QueryControl::new(None),
        };
        for offset in [-135., 135.] {
            let result = spline::offset(&path, &poles, &basis, offset).unwrap();
            let exact = NativeRegionQueries::curve(&result);
            for i in 0..=1000 {
                let t = f64::from(i) / 1000.;
                let source = basis.evaluate(&poles, t).unwrap();
                let expected = add(
                    source.point,
                    mul(left(source.derivative), offset / norm(source.derivative)),
                );
                let observed = exact.evaluate(t, policy).unwrap().point;
                assert!(
                    norm(sub(expected, observed)) < 0.01,
                    "{t}: {observed:?} vs {expected:?}"
                );
            }
        }
    }
}

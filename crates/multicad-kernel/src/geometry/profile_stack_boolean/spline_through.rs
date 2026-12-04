//! Full-depth subtraction in a shared extrusion chart. The arrangement uses
//! native curve intersections and retained parameters, including spline trims.
use super::{Chart, GeometryError, GeometryErrorKind, Origin, Shape, Solid, error};
use crate::{CurvedEdge2d, CurvedProfile, GeometryPolicy, NativeRegionQueries, PlaneFrame};
use multicad_core::{
    document::EntityId,
    project_file::ContentHash,
    sketch_regions::{
        Edge, ExactCurve, PointLocation, QueryControl, QueryError, Region, RegionQueries,
        extract_cells,
    },
};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};

fn failure(kind: GeometryErrorKind, message: impl Into<String>) -> GeometryError {
    error("profile through-cut", kind, message)
}

fn region_edge(feature: EntityId, index: usize, curve: ExactCurve) -> Edge {
    let mut key = feature.uuid_bits().to_be_bytes().to_vec();
    key.extend((index as u64).to_be_bytes());
    let hash = ContentHash::of(&key);
    let authored = EntityId::from_uuid_bits(u128::from_be_bytes(hash.0[..16].try_into().unwrap()));
    Edge {
        authored,
        reversed: false,
        fragment: None,
        curve,
    }
}

fn stock_curve(shape: Shape) -> ExactCurve {
    let [a, b] = shape.ends();
    match shape {
        Shape::Line { .. } => ExactCurve::Line { a, b },
        Shape::Arc { center, sweep, .. } => ExactCurve::Arc {
            center,
            a,
            b,
            clockwise: sweep < 0.,
        },
    }
}

fn cutter_curve(curve: &CurvedEdge2d) -> ExactCurve {
    match curve {
        CurvedEdge2d::Line { a, b } => ExactCurve::Line { a: *a, b: *b },
        CurvedEdge2d::Arc {
            center,
            a,
            b,
            clockwise,
        } => ExactCurve::Arc {
            center: *center,
            a: *a,
            b: *b,
            clockwise: *clockwise,
        },
        CurvedEdge2d::Circle { center, radius_mm } => ExactCurve::Circle {
            center: *center,
            radius_mm: *radius_mm,
        },
        CurvedEdge2d::BSpline(spline) => ExactCurve::BSpline {
            poles: spline.poles.clone(),
            basis: spline.basis(),
        },
    }
}

impl Solid {
    /// Subtract a curved outline from a prismatic stock component over its
    /// entire extrusion span. `None` represents zero overlap. An ambiguous
    /// contact, partial-depth cut, or disconnected remainder is refused.
    pub fn rust_cut_profile_through(
        &self,
        profile: &CurvedProfile,
        height_mm: f64,
        feature: EntityId,
        origins: &[Origin],
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Option<Self>, GeometryError> {
        let policy = self.geometry_policy();
        policy.length(height_mm)?;
        if !profile.holes.is_empty() || policy.boolean_fuzzy_mm != 0. {
            return Err(failure(
                GeometryErrorKind::Input,
                "Profile through-cut needs one simple outline and an exact geometry policy",
            ));
        }
        let cutter = extrude(profile, height_mm, feature, origins, policy, interrupt)?;
        let bounds = self.bounds()?;
        let tool = cutter.bounds()?;
        if (0..3).any(|axis| bounds.max[axis] < tool.min[axis] || tool.max[axis] < bounds.min[axis])
        {
            return Ok(None);
        }
        let chart = Chart::new(profile.frame);
        let stock = self.profile_extrusion(&chart, policy).ok_or_else(|| {
            failure(GeometryErrorKind::Unsupported, "The curved cut needs an exact prismatic receiver with a constant profile over its height")
        })?;
        let tolerance = policy.linear_tolerance_mm;
        if stock.span[0] < -tolerance || stock.span[1] > height_mm + tolerance {
            return Err(failure(
                GeometryErrorKind::Unsupported,
                "Extend the curved cut through the full receiving height",
            ));
        }
        let mut names = BTreeMap::new();
        let mut stock_lines = BTreeMap::new();
        let mut index = 0;
        let mut input_edge = |curve, name: Option<Origin>| {
            let edge = region_edge(feature, index, curve);
            index += 1;
            names.insert(edge.authored, name);
            edge
        };
        let stock_rings: Vec<Vec<_>> = stock
            .rings
            .into_iter()
            .zip(stock.sides)
            .map(|(ring, sides)| {
                ring.into_iter()
                    .zip(sides)
                    .map(|(shape, sources)| {
                        let source = sources
                            .into_iter()
                            .find(|source| !source.role.starts_with("component/"));
                        let input = input_edge(stock_curve(shape), source);
                        if let Shape::Line { a, b } = shape {
                            stock_lines.insert(input.authored, [a, b]);
                        }
                        input
                    })
                    .collect()
            })
            .collect();
        let cutter_ring: Vec<_> = profile
            .outer
            .iter()
            .zip(origins)
            .map(|(curve, origin)| input_edge(cutter_curve(curve), Some(origin.clone())))
            .collect();
        let edges: Vec<_> = stock_rings
            .iter()
            .flatten()
            .chain(&cutter_ring)
            .cloned()
            .collect();
        let queries = NativeRegionQueries::analytic(policy)?;
        let arrangement =
            extract_cells(&edges, tolerance, &queries, interrupt).map_err(query_error)?;
        let membership = Membership {
            queries: &queries,
            policy,
            control: QueryControl::new(interrupt),
        };
        let mut overlap = false;
        let mut retained = Vec::new();
        for region in &arrangement.regions {
            let [inside_stock, inside_cutter] =
                membership.classify(region, &stock_rings, &cutter_ring)?;
            overlap |= inside_stock && inside_cutter;
            if inside_stock && !inside_cutter {
                retained.push(region);
            }
        }
        crate::sketch_queries::query_checkpoint(&membership.control)?;
        if !overlap {
            return Ok(None);
        }
        let [retained] = retained.as_slice() else {
            return Err(failure(
                GeometryErrorKind::InvalidResult,
                "The curved cut would remove or split the receiving solid",
            ));
        };
        let frame = PlaneFrame {
            origin: chart.world([0.; 2], stock.span[0]),
            ..profile.frame
        };
        let mut retained = (**retained).clone();
        close_stock_joins(&mut retained.outer.edges, &stock_lines, tolerance)?;
        for hole in &mut retained.holes {
            close_stock_joins(&mut hole.edges, &stock_lines, tolerance)?;
        }
        let retained_profile = NativeRegionQueries::profile(&retained, frame);
        let mut used = BTreeSet::new();
        let retained_origins: Vec<_> = retained
            .outer
            .edges
            .iter()
            .chain(retained.holes.iter().flat_map(|hole| &hole.edges))
            .enumerate()
            .map(|(index, edge)| {
                if let Some(origin) = names[&edge.authored].as_ref()
                    && edge.fragment.is_none()
                    && used.insert(origin.clone())
                {
                    return origin.clone();
                }
                Origin {
                    source: feature,
                    role: format!("cutout.profile/{}/{index}", edge.authored),
                }
            })
            .collect();
        let depth = stock.span[1] - stock.span[0];
        let mut result = extrude(
            &retained_profile,
            depth,
            feature,
            &retained_origins,
            policy,
            interrupt,
        )?;
        result.rust_origins.clone_from(&self.rust_origins);
        if self.volume_mm3()? - result.volume_mm3()? <= policy.minimum_feature_mm.powi(3) {
            return Err(failure(
                GeometryErrorKind::InvalidResult,
                "The closed profile removes no verifiable material from the receiving solid",
            ));
        }
        Ok(Some(result))
    }
}

fn close_stock_joins(
    edges: &mut [Edge],
    stock_lines: &BTreeMap<EntityId, [[f64; 2]; 2]>,
    tolerance: f64,
) -> Result<(), GeometryError> {
    for next in 1..edges.len() {
        let (before, after) = edges.split_at_mut(next);
        join_stock_line_and_spline(&mut before[next - 1], &mut after[0], stock_lines, tolerance)?;
    }
    if let Some((first, rest)) = edges.split_first_mut()
        && let Some(last) = rest.last_mut()
    {
        join_stock_line_and_spline(last, first, stock_lines, tolerance)?;
    }
    Ok(())
}

fn join_stock_line_and_spline(
    before: &mut Edge,
    after: &mut Edge,
    stock_lines: &BTreeMap<EntityId, [[f64; 2]; 2]>,
    tolerance: f64,
) -> Result<(), GeometryError> {
    let (line, spline, [start, end]) = match (&mut before.curve, &mut after.curve) {
        (ExactCurve::Line { b, .. }, ExactCurve::BSpline { poles, .. })
            if after.fragment.is_some() =>
        {
            let Some(&support) = stock_lines.get(&before.authored) else {
                return Ok(());
            };
            (b, &mut poles[0], support)
        }
        (ExactCurve::BSpline { poles, .. }, ExactCurve::Line { a, .. })
            if before.fragment.is_some() =>
        {
            let Some(&support) = stock_lines.get(&after.authored) else {
                return Ok(());
            };
            (
                a,
                poles.last_mut().expect("validated spline poles"),
                support,
            )
        }
        _ => return Ok(()),
    };
    if *line == *spline {
        return Ok(());
    }
    // The exact arrangement pairs the endpoints, but curve evaluation and
    // trimming may round them differently. Retain the stock support and bound
    // any adjustment to the clamped spline pole. Its positive weights bound
    // the whole curve change by that same small displacement.
    let [dx, dy] = std::array::from_fn(|i| end[i] - start[i]);
    let [x, y] = std::array::from_fn(|i| spline[i] - start[i]);
    let parameter = dx.mul_add(x, dy * y) / dx.mul_add(dx, dy * dy);
    let point = [
        dx.mul_add(parameter, start[0]),
        dy.mul_add(parameter, start[1]),
    ];
    if !point.into_iter().all(f64::is_finite)
        || [*line, *spline]
            .into_iter()
            .any(|old| (old[0] - point[0]).portable_hypot(old[1] - point[1]) > tolerance / 128.)
    {
        return Err(failure(
            GeometryErrorKind::InvalidResult,
            "The spline and stock line intersection cannot be closed within the geometry tolerance",
        ));
    }
    *line = point;
    *spline = point;
    Ok(())
}

fn extrude(
    profile: &CurvedProfile,
    height: f64,
    feature: EntityId,
    origins: &[Origin],
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, GeometryError> {
    if profile
        .outer
        .iter()
        .chain(profile.holes.iter().flatten())
        .any(|edge| matches!(edge, CurvedEdge2d::BSpline(_)))
    {
        Solid::rust_extrude_spline_profile_with_interrupt(
            profile, height, feature, origins, policy, interrupt,
        )
    } else {
        Solid::rust_extrude_normal_profile_named(profile, height, feature, origins, policy)
    }
}

fn query_error(error: QueryError) -> GeometryError {
    failure(GeometryErrorKind::InvalidResult, error.message)
}

struct Membership<'a> {
    queries: &'a NativeRegionQueries,
    policy: GeometryPolicy,
    control: QueryControl<'a>,
}

impl Membership<'_> {
    fn location(&self, ring: &[Edge], point: [f64; 2]) -> Result<PointLocation, GeometryError> {
        self.queries
            .classify_boundary_with_control(
                ring,
                point,
                self.policy.linear_tolerance_mm,
                &self.control,
            )
            .map_err(query_error)
    }

    fn inside(
        &self,
        mut rings: impl Iterator<Item = impl AsRef<[Edge]>>,
        point: [f64; 2],
    ) -> Result<Option<bool>, GeometryError> {
        let outer = rings.next().expect("profile with an outer ring");
        match self.location(outer.as_ref(), point)? {
            PointLocation::Outside => return Ok(Some(false)),
            PointLocation::Boundary => return Ok(None),
            PointLocation::Inside => {}
        }
        for hole in rings {
            match self.location(hole.as_ref(), point)? {
                PointLocation::Inside => return Ok(Some(false)),
                PointLocation::Boundary => return Ok(None),
                PointLocation::Outside => {}
            }
        }
        Ok(Some(true))
    }

    fn classify(
        &self,
        region: &Region,
        stock: &[Vec<Edge>],
        cutter: &[Edge],
    ) -> Result<[bool; 2], GeometryError> {
        let profile = NativeRegionQueries::profile(region, PlaneFrame::default());
        let cell = std::iter::once(region.outer.edges.as_slice())
            .chain(region.holes.iter().map(|hole| hole.edges.as_slice()));
        // Candidate witnesses only choose a query location. Exact inside/outside
        // predicates must confirm both the cell and the two authored boundaries.
        for edge in &profile.outer {
            let [start, end] = edge.domain(self.policy)?;
            let sample = edge.evaluate(start.midpoint(end), self.policy)?;
            let [u, v] = sample.derivative;
            let speed = u.portable_hypot(v);
            if speed <= self.policy.linear_tolerance_mm {
                continue;
            }
            let inward = [-v / speed, u / speed];
            let mut distance = (speed * (end - start)).min(self.policy.maximum_coordinate_mm) / 16.;
            while distance >= 4. * self.policy.linear_tolerance_mm {
                crate::sketch_queries::query_checkpoint(&self.control)?;
                let point =
                    std::array::from_fn(|axis| sample.point[axis] + inward[axis] * distance);
                if self.inside(cell.clone(), point)? == Some(true)
                    && let (Some(stock), Some(cutter)) = (
                        self.inside(stock.iter(), point)?,
                        self.inside(std::iter::once(cutter), point)?,
                    )
                {
                    return Ok([stock, cutter]);
                }
                distance *= 0.5;
            }
        }
        Err(failure(
            GeometryErrorKind::InvalidResult,
            "The spline outline and stock do not form clearly separated cut regions",
        ))
    }
}

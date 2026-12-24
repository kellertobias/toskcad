//! Derive openings from the exact plan of flights, landings and hatches. The slab
//! profile receives the boundary of the remaining material in one operation.
use crate::{ModelError, error};
use multicad_core::{
    document::{Document, EntityId},
    model::{self, StairDefinition},
    parameters::EvaluatedParameters,
    project_file::ContentHash,
    references::Origin,
    sketch_regions::{
        AnalyticQueries, Edge, ExactCurve, PointLocation, QueryControl, QueryError, Region,
        RegionQueries, extract_overlapping_line_cells,
    },
};
use multicad_kernel::{CurvedEdge2d, CurvedProfile, GeometryPolicy};
use multicad_precision::PortableMath as _;
use std::collections::{BTreeMap, BTreeSet};

type Point = [f64; 2];
type PointKey = [u64; 2];

fn ends(edge: &Edge) -> (Point, Point) {
    let ExactCurve::Line { a, b } = edge.curve else {
        unreachable!("stairwell arrangements admit straight lines only")
    };
    (a, b)
}

struct BoundaryInput {
    names: BTreeMap<EntityId, Origin>,
}

impl BoundaryInput {
    fn edge(&mut self, a: Point, b: Point, origin: Origin) -> Edge {
        let hash = ContentHash::of(format!("{}/{}", origin.source, origin.role).as_bytes());
        let authored = EntityId::from_uuid_bits(u128::from_be_bytes(
            hash.0[..16].try_into().expect("16 hash bytes"),
        ));
        self.names.insert(authored, origin);
        Edge {
            authored,
            reversed: false,
            fragment: None,
            curve: ExactCurve::Line { a, b },
        }
    }
}

fn bounds(points: impl Iterator<Item = Point>) -> [Point; 2] {
    points.fold(
        [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]],
        |[min, max], point| {
            [
                std::array::from_fn(|axis| min[axis].min(point[axis])),
                std::array::from_fn(|axis| max[axis].max(point[axis])),
            ]
        },
    )
}

pub(super) struct Footprint {
    pub id: EntityId,
    pub role: String,
    pub corners: [Point; 4],
    pub base_mm: f64,
}

impl Footprint {
    pub fn outline(&self) -> impl Iterator<Item = (Point, Point, Origin)> + '_ {
        self.corners
            .iter()
            .zip(self.corners.iter().cycle().skip(1))
            .enumerate()
            .map(|(index, (&a, &b))| {
                (
                    a,
                    b,
                    Origin {
                        source: self.id,
                        role: format!("{}.side.{index}", self.role),
                    },
                )
            })
    }
}

pub(super) fn footprints(
    document: &Document,
    parameters: &EvaluatedParameters,
    receiver: EntityId,
    stairs: Vec<(EntityId, StairDefinition)>,
) -> Result<Vec<Footprint>, ModelError> {
    let mut footprints = Vec::new();
    for (id, stair) in stairs {
        let stair = model::resolve_stair(document, parameters, &stair)
            .map_err(|cause| error(Some(receiver), cause))?;
        footprints.extend(stair.pieces.into_iter().map(|piece| Footprint {
            id,
            corners: piece.plan_corners(),
            role: format!("stairwell.{}", piece.role),
            base_mm: piece.base_z_mm,
        }));
    }
    Ok(footprints)
}

fn overlaps(a: [Point; 2], b: [Point; 2], tolerance: f64) -> bool {
    (0..2).all(|axis| a[1][axis].min(b[1][axis]) - a[0][axis].max(b[0][axis]) > tolerance)
}

struct Membership<'a> {
    tolerance: f64,
    control: QueryControl<'a>,
}

impl Membership<'_> {
    fn in_ring(&self, ring: &[Edge], point: Point) -> Result<Option<bool>, QueryError> {
        Ok(
            match AnalyticQueries.classify_boundary_with_control(
                ring,
                point,
                self.tolerance,
                &self.control,
            )? {
                PointLocation::Outside => Some(false),
                PointLocation::Inside => Some(true),
                PointLocation::Boundary => None,
            },
        )
    }

    fn in_material(
        &self,
        outer: &[Edge],
        holes: impl Iterator<Item = impl AsRef<[Edge]>>,
        point: Point,
    ) -> Result<Option<bool>, QueryError> {
        match self.in_ring(outer, point)? {
            Some(true) => {}
            other => return Ok(other),
        }
        for hole in holes {
            match self.in_ring(hole.as_ref(), point)? {
                Some(true) => return Ok(Some(false)),
                None => return Ok(None),
                Some(false) => {}
            }
        }
        Ok(Some(true))
    }

    fn in_cutters(&self, cutters: &[Vec<Edge>], point: Point) -> Result<Option<bool>, QueryError> {
        for cutter in cutters {
            match self.in_ring(cutter, point)? {
                Some(true) => return Ok(Some(true)),
                None => return Ok(None),
                Some(false) => {}
            }
        }
        Ok(Some(false))
    }

    fn cell(
        &self,
        region: &Region,
        stock: &[Vec<Edge>],
        cutters: &[Vec<Edge>],
    ) -> Result<[bool; 2], QueryError> {
        for edge in &region.outer.edges {
            let (a, b) = ends(edge);
            let direction = [b[0] - a[0], b[1] - a[1]];
            let length = direction[0].portable_hypot(direction[1]);
            let inward = [-direction[1] / length, direction[0] / length];
            let midpoint = std::array::from_fn::<_, 2, _>(|axis| a[axis].midpoint(b[axis]));
            let mut distance = length / 16.;
            // Only choose a witness here. Exact line predicates certify which
            // derived cell, original slab and cutter interiors contain it.
            while distance >= 4. * self.tolerance {
                let point = std::array::from_fn(|axis| midpoint[axis] + inward[axis] * distance);
                if self.in_material(
                    &region.outer.edges,
                    region.holes.iter().map(|hole| hole.edges.as_slice()),
                    point,
                )? == Some(true)
                    && let (Some(stock), Some(cutter)) = (
                        self.in_material(&stock[0], stock[1..].iter(), point)?,
                        self.in_cutters(cutters, point)?,
                    )
                {
                    return Ok([stock, cutter]);
                }
                distance *= 0.5;
            }
        }
        Err(QueryError {
            kind: Default::default(),
            message: "The opening and slab boundaries are too close. Move the opening or adjust the slab.".into(),
        })
    }
}

fn point_key(point: Point) -> PointKey {
    point.map(|value| if value == 0. { 0 } else { value.to_bits() })
}

fn add_boundary(
    boundary: &mut BTreeMap<(PointKey, PointKey), Edge>,
    edges: &[Edge],
    hole: bool,
) -> Result<(), &'static str> {
    for edge in edges {
        let (a, b) = ends(edge);
        let (a, b) = if hole { (b, a) } else { (a, b) };
        let key = (point_key(a), point_key(b));
        // Adjacent retained cells or adjacent cut holes contribute the same
        // segment in opposite senses. That segment is not a slab boundary.
        if boundary.remove(&(key.1, key.0)).is_some() {
            continue;
        }
        if boundary
            .insert(
                key,
                Edge {
                    curve: ExactCurve::Line { a, b },
                    ..edge.clone()
                },
            )
            .is_some()
        {
            return Err(
                "The opening would leave overlapping slab edges. Move the opening or adjust the slab.",
            );
        }
    }
    Ok(())
}

fn closed_boundaries(
    boundary: BTreeMap<(PointKey, PointKey), Edge>,
    slab: EntityId,
) -> Result<Vec<Vec<Edge>>, ModelError> {
    let bad_boundary = || {
        error(
            Some(slab),
            "The opening would leave touching or disconnected slab edges. Move the opening or adjust the slab.",
        )
    };
    let mut pending = BTreeMap::new();
    for ((start, _), edge) in boundary {
        if pending.insert(start, edge).is_some() {
            return Err(bad_boundary());
        }
    }
    let mut rings = vec![];
    while let Some((start, edge)) = pending.pop_first() {
        let mut ring = vec![edge];
        loop {
            let end = point_key(ends(ring.last().expect("ring contains an edge")).1);
            if end == start {
                break;
            }
            ring.push(pending.remove(&end).ok_or_else(bad_boundary)?);
        }
        rings.push(ring);
    }
    Ok(rings)
}

pub(super) fn cut_profile(
    profile: &CurvedProfile,
    origins: &[Origin],
    footprints: impl Iterator<Item = Footprint>,
    slab_id: EntityId,
    policy: GeometryPolicy,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Option<(CurvedProfile, Vec<Origin>)>, ModelError> {
    let tolerance = policy.linear_tolerance_mm;
    let slab_bounds = bounds(profile.outer.iter().flat_map(|edge| match edge {
        CurvedEdge2d::Line { a, b } => [*a, *b],
        _ => unreachable!("stairwell line arrangements require straight stock"),
    }));
    let mut inputs = BoundaryInput {
        names: BTreeMap::new(),
    };
    let cutters: Vec<Vec<_>> = footprints
        .filter(|footprint| {
            overlaps(
                slab_bounds,
                bounds(footprint.corners.into_iter()),
                tolerance,
            )
        })
        .map(|footprint| {
            footprint
                .outline()
                .map(|(a, b, origin)| inputs.edge(a, b, origin))
                .collect()
        })
        .collect();
    if cutters.is_empty() {
        return Ok(None);
    }
    let mut origins = origins.iter();
    let stock: Vec<Vec<_>> = std::iter::once(&profile.outer)
        .chain(&profile.holes)
        .map(|ring| {
            ring.iter()
                .map(|edge| {
                    let CurvedEdge2d::Line { a, b } = edge else {
                        unreachable!("stairwell line arrangements require straight stock");
                    };
                    let origin = origins.next().expect("profile edges carry origins");
                    inputs.edge(*a, *b, origin.clone())
                })
                .collect()
        })
        .collect();
    let edges: Vec<_> = stock.iter().chain(&cutters).flatten().cloned().collect();
    let query_error = |cause: QueryError| error(Some(slab_id), &cause.message);
    let arrangement =
        extract_overlapping_line_cells(&edges, tolerance, interrupt).map_err(query_error)?;
    let membership = Membership {
        tolerance,
        control: QueryControl::new(interrupt),
    };
    let mut removed = false;
    let mut boundary = BTreeMap::new();
    for region in &arrangement.regions {
        let [inside_stock, inside_cutter] = membership
            .cell(region, &stock, &cutters)
            .map_err(query_error)?;
        if !inside_stock {
            continue;
        }
        if inside_cutter {
            removed = true;
        } else {
            let boundary_error = |cause| error(Some(slab_id), cause);
            add_boundary(&mut boundary, &region.outer.edges, false).map_err(boundary_error)?;
            for hole in &region.holes {
                add_boundary(&mut boundary, &hole.edges, true).map_err(boundary_error)?;
            }
        }
    }
    if let Some(cause) = membership.control.failure() {
        return Err(error(Some(slab_id), cause));
    }
    if !removed {
        return Ok(None);
    }
    let mut outer = vec![];
    let mut holes = vec![];
    for ring in closed_boundaries(boundary, slab_id)? {
        let area = AnalyticQueries
            .signed_area(&ring, tolerance)
            .map_err(query_error)?;
        if area > tolerance * tolerance {
            outer.push(ring);
        } else if area < -tolerance * tolerance {
            holes.push(ring);
        }
    }
    let [outer] = outer.as_slice() else {
        return Err(error(
            Some(slab_id),
            "The opening would remove or split the receiving slab. Move the opening or adjust the slab.",
        ));
    };
    let mut used = BTreeSet::new();
    let origins = outer
        .iter()
        .chain(holes.iter().flatten())
        .map(|edge| {
            let base = &inputs.names[&edge.authored];
            let mut origin = base.clone();
            if let Some(fragment) = edge.fragment {
                origin.role = format!("{}.{}", origin.role, fragment);
            }
            if !used.insert(origin.clone()) {
                return Err(error(
                    Some(slab_id),
                    "Ambiguous slab opening edge provenance",
                ));
            }
            Ok(origin)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let ring = |edges: &[Edge]| {
        edges
            .iter()
            .map(|edge| {
                let (a, b) = ends(edge);
                CurvedEdge2d::Line { a, b }
            })
            .collect()
    };
    let profile = CurvedProfile {
        frame: profile.frame,
        outer: ring(outer),
        holes: holes.iter().map(|hole| ring(hole)).collect(),
    };
    Ok(Some((profile, origins)))
}

/// Intersect two straight outlines, retaining distinct islands at reentrant corners.
pub(super) fn clip_tile(
    field: &[Point],
    tile: &[Point],
    id: EntityId,
    tolerance: f64,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Vec<Vec<Point>>, ModelError> {
    let mut inputs = BoundaryInput {
        names: BTreeMap::new(),
    };
    let mut ring = |points: &[Point], role: &str| {
        points
            .iter()
            .zip(points.iter().cycle().skip(1))
            .enumerate()
            .map(|(i, (&a, &b))| {
                inputs.edge(
                    a,
                    b,
                    Origin {
                        source: id,
                        role: format!("{role}.{i}"),
                    },
                )
            })
            .collect::<Vec<_>>()
    };
    let stock = [ring(field, "room")];
    let cutters = [ring(tile, "tile")];
    let edges: Vec<_> = stock.iter().chain(&cutters).flatten().cloned().collect();
    let fail = |cause: QueryError| {
        error(
            Some(id),
            format!("Ceiling tile intersection failed: {}", cause.message),
        )
    };
    let arrangement = extract_overlapping_line_cells(&edges, tolerance, interrupt).map_err(fail)?;
    let membership = Membership {
        tolerance,
        control: QueryControl::new(interrupt),
    };
    let mut pieces = vec![];
    for region in &arrangement.regions {
        if membership.cell(region, &stock, &cutters).map_err(fail)? == [true, true] {
            pieces.push(region.outer.edges.iter().map(|e| ends(e).0).collect());
        }
    }
    if let Some(cause) = membership.control.failure() {
        return Err(error(Some(id), cause));
    }
    Ok(pieces)
}

//! Native cutter profile and the exact reconstruction of a perforated slab.
use super::{box_solid, union};
use crate::{GeometryBackend, ModelError, error};
use multicad_core::{
    document::{Document, EntityId},
    manufacturing::PlanarEdge,
    model::{self, ResolvedCompoundBox, ResolvedCompoundReceiver, ResolvedWallRoute},
    parameters::EvaluatedParameters,
    references::Origin,
    sketch::Geometry,
    sketch_regions::ExactCurve,
};
use multicad_kernel::{
    CurvedEdge2d, CurvedProfile, GeometryError, GeometryErrorKind, GeometryPolicy,
    NativeRegionQueries, PlaneFrame, Solid,
};
use multicad_precision::PortableMath as _;

pub(super) struct Outline {
    edges: Vec<CurvedEdge2d>,
    origins: Vec<Origin>,
}

impl Outline {
    pub fn new(route: &ResolvedWallRoute, owner: EntityId) -> Result<Self, ModelError> {
        let edges = route
            .curves
            .iter()
            .map(|curve| {
                let exact = match curve {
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
                    Geometry::Circle {
                        center, radius_mm, ..
                    } => ExactCurve::Circle {
                        center: *center,
                        radius_mm: *radius_mm,
                    },
                    Geometry::BSpline { poles, basis, .. } => ExactCurve::BSpline {
                        poles: poles.clone(),
                        basis: basis.clone(),
                    },
                    Geometry::Rectangle { .. } => {
                        return Err(error(
                            Some(owner),
                            "Choose a closed outline of exact sketch curves",
                        ));
                    }
                };
                Ok(NativeRegionQueries::curve(&exact))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let origins = route
            .curves
            .iter()
            .map(|curve| Origin {
                source: owner,
                role: format!("cutout.outline.{}", curve.id()),
            })
            .collect();
        Ok(Self { edges, origins })
    }

    pub fn solid(
        &self,
        owner: EntityId,
        range: [f64; 2],
        policy: GeometryPolicy,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Solid, ModelError> {
        let profile = self.at(range[0]);
        let height = range[1] - range[0];
        if backend == GeometryBackend::Rust
            && matches!(profile.outer.as_slice(), [CurvedEdge2d::Circle { .. }])
            && let Ok(cylinder) =
                crate::rust_backend::stock_profile(owner, &profile, &self.origins, height, policy)
        {
            // The orthogonal Boolean can also remove an exact axial cylinder
            // after disjoint rectangular openings have changed the stock.
            return Ok(cylinder);
        }
        extrude(
            &profile,
            height,
            owner,
            &self.origins,
            policy,
            backend,
            interrupt,
        )
        .map_err(|cause| {
            let help = match cause.kind {
                GeometryErrorKind::Input | GeometryErrorKind::InvalidResult => {
                    "Close the cutout outline and remove any crossings, self-touching joins, or duplicate or tiny segments"
                }
                _ => "Could not build the closed cutout outline",
            };
            error(Some(owner), format!("{help}: {cause}"))
        })
    }

    fn at(&self, elevation: f64) -> CurvedProfile {
        CurvedProfile {
            frame: PlaneFrame {
                origin: [0., 0., elevation],
                ..Default::default()
            },
            outer: self.edges.clone(),
            holes: vec![],
        }
    }

    pub fn contains_spline(&self) -> bool {
        self.edges
            .iter()
            .any(|edge| matches!(edge, CurvedEdge2d::BSpline(_)))
    }

    pub fn cut_through_wall(
        &self,
        stock: Solid,
        range: [f64; 2],
        member: EntityId,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Solid, GeometryError> {
        let cut = stock.rust_cut_profile_through(
            &self.at(range[0]),
            range[1] - range[0],
            member,
            &self.origins,
            interrupt,
        )?;
        Ok(cut.unwrap_or(stock))
    }
}

fn extrude(
    profile: &CurvedProfile,
    height: f64,
    owner: EntityId,
    origins: &[Origin],
    policy: GeometryPolicy,
    backend: GeometryBackend,
    interrupt: Option<&dyn Fn() -> bool>,
) -> Result<Solid, multicad_kernel::GeometryError> {
    match backend {
        GeometryBackend::OpenCascade => {
            Solid::extrude_curved_profile_named(profile, height, owner, origins, policy)
        }
        GeometryBackend::Rust
            if profile
                .outer
                .iter()
                .chain(profile.holes.iter().flatten())
                .any(|edge| matches!(edge, CurvedEdge2d::BSpline(_))) =>
        {
            Solid::rust_extrude_spline_profile_with_interrupt(
                profile, height, owner, origins, policy, interrupt,
            )
        }
        GeometryBackend::Rust => {
            Solid::rust_extrude_normal_profile_named(profile, height, owner, origins, policy)
        }
    }
}

#[derive(Clone)]
pub(super) struct SlabProfile {
    profile: CurvedProfile,
    origins: Vec<Origin>,
}

impl SlabProfile {
    pub fn source(
        document: &Document,
        parameters: &EvaluatedParameters,
        receiver: &ResolvedCompoundReceiver,
    ) -> Result<Self, ModelError> {
        let base = receiver.base.feature;
        let cause = |e| error(Some(base), e);
        let slab = model::resolve_slab(
            document,
            parameters,
            &model::read_slab(document, base).map_err(cause)?,
        )
        .map_err(cause)?;
        let (profile, origins) = crate::levels::slab_profile(&slab, base);
        Ok(Self { profile, origins })
    }

    pub fn add_outline(&mut self, outline: &Outline) {
        self.profile.holes.push(outline.edges.clone());
        self.origins.extend(outline.origins.iter().cloned());
    }

    pub fn add_boxes(
        &mut self,
        boxes: &[ResolvedCompoundBox],
        range: [f64; 2],
        owner: EntityId,
        policy: GeometryPolicy,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<f64, ModelError> {
        let tolerance = policy.linear_tolerance_mm;
        let heights = |item: &&ResolvedCompoundBox| {
            item.top_mm > range[0] + tolerance && item.bottom_mm < range[1] - tolerance
        };
        let projected = boxes
            .iter()
            .filter(heights)
            .map(|item| {
                let mut item = item.clone();
                item.bottom_mm = range[0];
                item.top_mm = range[1];
                box_solid(&item, owner, policy, backend)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if projected.is_empty() {
            return Ok(0.);
        }
        let profile = union(&projected, owner, policy, interrupt)?;
        let frame = PlaneFrame {
            origin: [0., 0., range[1]],
            ..Default::default()
        };
        let e = |cause| error(Some(owner), cause);
        // A footprint is named within its cutter source. Elsewhere in the
        // slab, independent holes can be inserted or removed during rebuild.
        let mut part = 0;
        for component in profile
            .solid_components_interruptible(policy, interrupt)
            .map_err(e)?
        {
            let top = component
                .faces()
                .map_err(e)?
                .into_iter()
                .find(|face| {
                    face.plane.is_some_and(|(origin, normal)| {
                        (origin[2] - range[1]).abs() <= tolerance && normal[2] > 1. - 1e-9
                    })
                })
                .ok_or_else(|| {
                    error(
                        Some(owner),
                        "Earlier cutout has no exact horizontal footprint",
                    )
                })?;
            let footprint = component
                .planar_face_contours(top.index, frame)
                .map_err(e)?;
            for ring in footprint.loops {
                if !ring.outer {
                    return Err(error(
                        Some(owner),
                        "A cutout must leave one connected receiving slab",
                    ));
                }
                self.origins
                    .extend((0..ring.edges.len()).map(|index| Origin {
                        source: owner,
                        role: format!("cutout.footprint.{part}.{index}"),
                    }));
                self.profile.holes.push(
                    ring.edges
                        .into_iter()
                        .map(|edge| match edge {
                            PlanarEdge::Line { a, b } => CurvedEdge2d::Line { a, b },
                            PlanarEdge::Arc {
                                a,
                                center,
                                sweep_rad,
                                ..
                            } if (sweep_rad.abs() - std::f64::consts::TAU).abs() < 1e-9 => {
                                CurvedEdge2d::Circle {
                                    center,
                                    radius_mm: (a[0] - center[0]).portable_hypot(a[1] - center[1]),
                                }
                            }
                            PlanarEdge::Arc {
                                a,
                                b,
                                center,
                                sweep_rad,
                            } => CurvedEdge2d::Arc {
                                a,
                                b,
                                center,
                                clockwise: sweep_rad < 0.,
                            },
                        })
                        .collect(),
                );
                part += 1;
            }
        }
        profile.volume_mm3().map_err(e)
    }

    pub fn build(
        &self,
        base: EntityId,
        range: [f64; 2],
        owner: EntityId,
        policy: GeometryPolicy,
        backend: GeometryBackend,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<Solid, ModelError> {
        extrude(&self.profile, range[1] - range[0], base, &self.origins, policy, backend, interrupt)
            .map_err(|cause| error(Some(owner), format!(
                "Keep this cutout completely inside the slab and clear of other openings: {cause}"
            )))
    }
}

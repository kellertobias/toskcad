//! Cut one closed solid into two with a surface body (CAD-366).
//!
//! The cutter is the surface's own exact face, never a thickened copy and
//! never its display mesh. Two families are supported:
//!
//! - **Plane**: one planar face bounded by straight edges into a convex
//!   polygon without holes.
//! - **Circular cylinder**: one cylindrical face trimmed to an axial band
//!   (two circles across the axis, the whole way round) or to a rectangular
//!   patch (two rulings and two circular arcs across the axis).
//!
//! The two pieces are built by the exact Rust Boolean providers against the
//! half-space or solid cylinder that the face's support bounds. That support
//! is unbounded, so each piece is then read back as an exact boundary and
//! every edge of its cut faces must lie inside the surface's represented
//! extent, within [`SURFACE_CUT_SPAN_FACTOR`] linear tolerances. A cut that
//! would need more surface than exists is refused as not spanning: the
//! surface is never silently extended. The pieces must conserve the
//! target's volume, and each side must be one closed connected solid.
//!
//! "Front" is the side the surface's face normal points to.
use super::*;
use crate::{CurvedEdge2d, CurvedProfile};
use multicad_rust_kernel::brep::{self, Curve, Surface as Support};
use std::f64::consts::{PI, TAU};

const OPERATION: &str = "surface cut";

/// Cut edges may lie this many linear tolerances outside the cutter.
pub const SURFACE_CUT_SPAN_FACTOR: f64 = 10.;
/// The target's volume must be conserved within this relative error, or
/// twice the linear tolerance times the half-surface of its bounds when
/// that is larger.
pub const SURFACE_CUT_VOLUME_RELATIVE: f64 = 1e-8;

/// The surface families a cutter may have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceCutFamily {
    Plane,
    Cylinder,
}

impl SurfaceCutFamily {
    pub fn label(self) -> &'static str {
        match self {
            Self::Plane => "planar",
            Self::Cylinder => "circular cylinder",
        }
    }
}

/// Why a surface cut was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceCutProblem {
    /// The surface or the target is outside the supported families.
    Unsupported,
    /// The surface does not reach the target.
    Nonintersecting,
    /// The surface only touches the target.
    Tangent,
    /// The cut would extend past the surface's edge.
    NotSpanning,
    /// A side of the cut has several separate pieces.
    Disconnected,
    /// The inputs or the pieces failed validation.
    Invalid,
    Cancelled,
}

impl SurfaceCutProblem {
    /// A stable code for tools and tests.
    pub fn code(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported_cutter",
            Self::Nonintersecting => "nonintersecting",
            Self::Tangent => "tangent",
            Self::NotSpanning => "not_spanning",
            Self::Disconnected => "disconnected_side",
            Self::Invalid => "invalid",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceCutError {
    pub problem: SurfaceCutProblem,
    pub message: String,
}

impl std::fmt::Display for SurfaceCutError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} [{}]", self.message, self.problem.code())
    }
}

impl std::error::Error for SurfaceCutError {}

impl SurfaceCutError {
    /// The refusal as a geometry error; its message keeps the code.
    pub fn into_geometry(self) -> GeometryError {
        let kind = match self.problem {
            SurfaceCutProblem::Unsupported => GeometryErrorKind::Unsupported,
            SurfaceCutProblem::Cancelled => GeometryErrorKind::Cancelled,
            SurfaceCutProblem::Invalid => GeometryErrorKind::InvalidResult,
            _ => GeometryErrorKind::Input,
        };
        error(OPERATION, kind, self.to_string())
    }
}

fn refuse(problem: SurfaceCutProblem, message: impl Into<String>) -> SurfaceCutError {
    SurfaceCutError {
        problem,
        message: message.into(),
    }
}

fn unsupported(message: impl Into<String>) -> SurfaceCutError {
    refuse(SurfaceCutProblem::Unsupported, message)
}

fn invalid(message: impl Into<String>) -> SurfaceCutError {
    refuse(SurfaceCutProblem::Invalid, message)
}

/// A provider failure in surface-cut terms.
fn provider(cause: GeometryError) -> SurfaceCutError {
    let text = cause.message.to_lowercase();
    let problem = match cause.kind {
        GeometryErrorKind::Cancelled => SurfaceCutProblem::Cancelled,
        _ if text.contains("disconnected") || text.contains("several pieces") => {
            SurfaceCutProblem::Disconnected
        }
        _ if text.contains("tangent")
            || text.contains("near contact")
            || text.contains("touch") =>
        {
            SurfaceCutProblem::Tangent
        }
        GeometryErrorKind::Unsupported => SurfaceCutProblem::Unsupported,
        _ => SurfaceCutProblem::Invalid,
    };
    let message = match problem {
        SurfaceCutProblem::Unsupported => format!(
            "No exact Rust provider cuts this target with this surface ({}). Supported targets are planar-faced solids, and boxes, extrusions and cylinders whose axis is parallel to a cylindrical cutter",
            cause.message
        ),
        SurfaceCutProblem::Tangent => format!(
            "The surface only touches the target; it must pass through the solid ({})",
            cause.message
        ),
        SurfaceCutProblem::Disconnected => format!(
            "A side of the cut falls into separate pieces; a surface cut keeps one connected solid per side ({})",
            cause.message
        ),
        _ => cause.message,
    };
    refuse(problem, message)
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn scaled(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|v| v * s)
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: [f64; 3]) -> Option<[f64; 3]> {
    let n = length(a);
    (n.is_finite() && n > 0.).then(|| scaled(a, 1. / n))
}

/// `value` turned into `(-PI, PI]`.
fn wrapped(value: f64) -> f64 {
    let turned = value - TAU * ((value + PI) / TAU).floor();
    if turned <= -PI { turned + TAU } else { turned }
}

/// A point is inside when `normal . p >= offset`.
#[derive(Clone, Copy, Debug)]
struct HalfPlane {
    normal: [f64; 3],
    offset: f64,
}

/// The analysed cutter.
#[derive(Clone, Debug)]
enum Cutter {
    Plane {
        /// `u x v` is the front normal.
        frame: PlaneFrame,
        edges: Vec<HalfPlane>,
    },
    Cylinder {
        origin: [f64; 3],
        axis: [f64; 3],
        x: [f64; 3],
        y: [f64; 3],
        radius: f64,
        /// The face normal points away from the axis.
        outward_front: bool,
        /// Axial extent along `axis` from `origin`.
        span: [f64; 2],
        /// Angular extent `(middle, half width)` about `axis` from `x`;
        /// `None` goes the whole way round.
        angle: Option<(f64, f64)>,
    },
}

impl Cutter {
    fn family(&self) -> SurfaceCutFamily {
        match self {
            Self::Plane { .. } => SurfaceCutFamily::Plane,
            Self::Cylinder { .. } => SurfaceCutFamily::Cylinder,
        }
    }
}

/// The start vertex of each use of `ring`, in loop order.
fn ring_vertices(boundary: &brep::Boundary, ring: &brep::Loop) -> Vec<[f64; 3]> {
    if let Some(vertex) = ring.vertex {
        return vec![boundary.vertices[vertex]];
    }
    ring.uses
        .iter()
        .map(|&(edge, forward)| {
            let e = &boundary.edges[edge];
            boundary.vertices[if forward {
                e.vertices[0]
            } else {
                e.vertices[1]
            }]
        })
        .collect()
}

/// Exact points along each use of `ring`, in loop order, `count` per edge.
fn ring_samples(boundary: &brep::Boundary, ring: &brep::Loop, count: usize) -> Vec<[f64; 3]> {
    let mut points = vec![];
    for &(edge, forward) in &ring.uses {
        let e = &boundary.edges[edge];
        for step in 0..count {
            let f = step as f64 / count as f64;
            let f = if forward { f } else { 1. - f };
            points.push(
                e.curve
                    .evaluate(e.range[0] + f * (e.range[1] - e.range[0]))
                    .0,
            );
        }
    }
    points
}

fn analyse(surface: &Surface, tolerance: f64) -> Result<Cutter, SurfaceCutError> {
    let boundary = surface.sheet().boundary();
    if boundary.faces.len() != 1 {
        return Err(unsupported(format!(
            "The surface has {} faces; a cutter must be one planar or circular-cylindrical face",
            boundary.faces.len()
        )));
    }
    let face = &boundary.faces[0];
    let sense = if face.same_sense { 1. } else { -1. };
    match &face.surface {
        Support::Plane(frame) => {
            let [ring] = face.loops.as_slice() else {
                return Err(unsupported(
                    "A planar cutter must have one outer boundary and no holes",
                ));
            };
            if ring
                .uses
                .iter()
                .any(|&(edge, _)| !matches!(boundary.edges[edge].curve, Curve::Line { .. }))
                || ring.uses.len() < 3
            {
                return Err(unsupported(
                    "A planar cutter must be a polygon with straight edges",
                ));
            }
            let points = ring_vertices(boundary, ring);
            let flat: Vec<[f64; 2]> = points
                .iter()
                .map(|p| {
                    let l = frame.local(*p);
                    [l[0], l[1]]
                })
                .collect();
            let n = flat.len();
            let area: f64 = (0..n)
                .map(|i| {
                    let (a, b) = (flat[i], flat[(i + 1) % n]);
                    a[0] * b[1] - a[1] * b[0]
                })
                .sum::<f64>()
                * 0.5;
            if !area.is_finite() || area.abs() <= tolerance * tolerance {
                return Err(invalid("The planar cutter has no area"));
            }
            let orientation = area.signum();
            for i in 0..n {
                let (a, b, c) = (flat[i], flat[(i + 1) % n], flat[(i + 2) % n]);
                let turn = (b[0] - a[0]) * (c[1] - b[1]) - (b[1] - a[1]) * (c[0] - b[0]);
                let scale = (b[0] - a[0]).portable_hypot(b[1] - a[1])
                    * (c[0] - b[0]).portable_hypot(c[1] - b[1]);
                if turn * orientation < -1e-12 * scale.max(f64::MIN_POSITIVE) {
                    return Err(unsupported(
                        "A planar cutter must be convex; split a concave surface into convex pieces",
                    ));
                }
            }
            let mut edges = vec![];
            for i in 0..n {
                let (a, b) = (points[i], points[(i + 1) % n]);
                let Some(normal) = unit(scaled(cross(frame.z, sub(b, a)), orientation)) else {
                    continue;
                };
                edges.push(HalfPlane {
                    normal,
                    offset: dot(normal, a),
                });
            }
            let centroid = scaled(
                points.iter().fold([0.; 3], |s, p| add(s, *p)),
                1. / n as f64,
            );
            Ok(Cutter::Plane {
                frame: PlaneFrame {
                    origin: centroid,
                    u: frame.x,
                    v: scaled(frame.y, sense),
                },
                edges,
            })
        }
        Support::Cylinder { frame, radius } => {
            let radius = *radius;
            if !(radius.is_finite() && radius > tolerance) {
                return Err(invalid("The cylindrical cutter has no radius"));
            }
            let rings: Vec<Vec<(f64, f64)>> = face
                .loops
                .iter()
                .map(|ring| {
                    ring_samples(boundary, ring, 32)
                        .into_iter()
                        .map(|p| {
                            let l = frame.local(p);
                            (l[1].portable_atan2(l[0]), l[2])
                        })
                        .collect()
                })
                .collect();
            let windings: Vec<f64> = rings
                .iter()
                .map(|ring| {
                    (0..ring.len())
                        .map(|i| wrapped(ring[(i + 1) % ring.len()].0 - ring[i].0))
                        .sum()
                })
                .collect();
            let all = rings.iter().flatten();
            let span = [
                all.clone().map(|&(_, z)| z).fold(f64::INFINITY, f64::min),
                all.clone()
                    .map(|&(_, z)| z)
                    .fold(f64::NEG_INFINITY, f64::max),
            ];
            let near_z =
                |z: f64| (z - span[0]).abs() <= tolerance || (z - span[1]).abs() <= tolerance;
            if span[1] - span[0] <= tolerance {
                return Err(invalid("The cylindrical cutter has no axial length"));
            }
            let angle = if windings.iter().any(|w| w.abs() > PI) {
                if rings.len() != 2
                    || windings.iter().any(|w| w.abs() <= PI)
                    || rings.iter().flatten().any(|&(_, z)| !near_z(z))
                {
                    return Err(unsupported(
                        "A cylindrical band cutter must end in two whole circles across its axis",
                    ));
                }
                None
            } else {
                let [ring] = rings.as_slice() else {
                    return Err(unsupported(
                        "A cylindrical cutter patch must have one boundary and no holes",
                    ));
                };
                let mut unwrapped = vec![ring[0].0];
                for i in 1..ring.len() {
                    let last = *unwrapped.last().expect("seeded");
                    unwrapped.push(last + wrapped(ring[i].0 - ring[i - 1].0));
                }
                let low = unwrapped.iter().copied().fold(f64::INFINITY, f64::min);
                let high = unwrapped.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let rectangle = unwrapped.iter().zip(ring).all(|(&t, &(_, z))| {
                    near_z(z)
                        || radius * (t - low).abs() <= tolerance
                        || radius * (t - high).abs() <= tolerance
                });
                if !rectangle
                    || high - low <= tolerance / radius
                    || high - low > TAU + tolerance / radius
                {
                    return Err(unsupported(
                        "A cylindrical cutter patch must be bounded by two rulings along its axis and two circular arcs across it",
                    ));
                }
                // A band with one seam goes the whole way round.
                (high - low < TAU - tolerance / radius)
                    .then(|| (wrapped(0.5 * (low + high)), 0.5 * (high - low)))
            };
            Ok(Cutter::Cylinder {
                origin: frame.origin,
                axis: frame.z,
                x: frame.x,
                y: frame.y,
                radius,
                outward_front: face.same_sense,
                span,
                angle,
            })
        }
        other => Err(unsupported(format!(
            "The surface is a {} face; supported cutters are one planar or circular-cylindrical face",
            match other {
                Support::Cone { .. } => "conical",
                Support::Sphere { .. } => "spherical",
                Support::Torus { .. } => "toroidal",
                Support::Extrusion { .. } => "extruded",
                Support::Revolution { .. } => "revolved",
                Support::Nurbs { .. } => "spline",
                _ => "unsupported",
            }
        ))),
    }
}

impl Surface {
    /// The cutter family of this surface, or why it cannot cut a solid.
    pub fn cutter_family(&self) -> Result<SurfaceCutFamily, SurfaceCutError> {
        analyse(
            self,
            self.policy().linear_tolerance_mm * SURFACE_CUT_SPAN_FACTOR,
        )
        .map(|cutter| cutter.family())
    }
}

impl std::fmt::Debug for SurfaceSplit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceSplit")
            .field("family", &self.family)
            .finish_non_exhaustive()
    }
}

/// The two pieces of a surface cut.
pub struct SurfaceSplit {
    /// The side the surface's face normal points to.
    pub front: Solid,
    pub back: Solid,
    pub family: SurfaceCutFamily,
}

/// The least of a linear function `value(p) = base + gradient . p` over an
/// exact edge.
fn edge_minimum(edge: &brep::Edge, gradient: [f64; 3]) -> f64 {
    let [t0, t1] = edge.range;
    let at = |t: f64| dot(gradient, edge.curve.evaluate(t).0);
    let mut least = at(t0).min(at(t1));
    let conic = match &edge.curve {
        Curve::Line { .. } => return least,
        Curve::Circle { frame, radius } => Some((frame, [*radius; 2])),
        Curve::Ellipse { frame, semiaxes } => Some((frame, *semiaxes)),
        _ => None,
    };
    match conic {
        // `a cos t gx + b sin t gy` has its extremes where
        // `tan t = b gy / (a gx)`, every half turn.
        Some((frame, [a, b])) => {
            let (p, q) = (a * dot(gradient, frame.x), b * dot(gradient, frame.y));
            let critical = q.portable_atan2(p);
            let (low, high) = (t0.min(t1), t0.max(t1));
            let first = critical + PI * ((low - critical) / PI).ceil();
            let mut t = first;
            while t <= high {
                least = least.min(at(t));
                t += PI;
            }
        }
        None => {
            for step in 1..256 {
                least = least.min(at(t0 + (t1 - t0) * step as f64 / 256.));
            }
        }
    }
    least
}

/// The unwrapped angle about the cutter axis along an edge, relative to the
/// angle `middle`: its least and greatest values.
fn edge_angles(
    edge: &brep::Edge,
    center: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    middle: f64,
) -> [f64; 2] {
    let [t0, t1] = edge.range;
    let angle = |t: f64| {
        let d = sub(edge.curve.evaluate(t).0, center);
        dot(d, y).portable_atan2(dot(d, x))
    };
    let steps = if matches!(edge.curve, Curve::Line { .. }) {
        1
    } else {
        64
    };
    let mut value = wrapped(angle(t0) - middle);
    let (mut low, mut high) = (value, value);
    let mut last = angle(t0);
    for step in 1..=steps {
        let now = angle(t0 + (t1 - t0) * step as f64 / steps as f64);
        value += wrapped(now - last);
        last = now;
        low = low.min(value);
        high = high.max(value);
    }
    [low, high]
}

impl Cutter {
    /// Whether a face of a piece lies on this cutter's support.
    fn carries(&self, surface: &Support, tolerance: f64) -> bool {
        let parallel = |a: [f64; 3], b: [f64; 3]| {
            unit(a)
                .zip(unit(b))
                .is_some_and(|(a, b)| length(cross(a, b)) <= 1e-9)
        };
        match self {
            Self::Plane { frame, .. } => {
                let normal = frame.normal();
                let on =
                    |origin: [f64; 3]| dot(normal, sub(origin, frame.origin)).abs() <= tolerance;
                match surface {
                    Support::Plane(f) => parallel(f.z, normal) && on(f.origin),
                    Support::Extrusion {
                        curve:
                            Curve::Line {
                                origin,
                                direction: line,
                            },
                        direction,
                    } => parallel(cross(*line, *direction), normal) && on(*origin),
                    _ => false,
                }
            }
            Self::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => {
                let off_axis = |p: [f64; 3]| {
                    let d = sub(p, *origin);
                    length(sub(d, scaled(*axis, dot(d, *axis))))
                };
                match surface {
                    Support::Cylinder { frame, radius: r } => {
                        parallel(frame.z, *axis)
                            && (r - radius).abs() <= tolerance
                            && off_axis(frame.origin) <= tolerance
                    }
                    Support::Extrusion {
                        curve: Curve::Circle { frame, radius: r },
                        direction,
                    } => {
                        parallel(*direction, *axis)
                            && parallel(frame.z, *axis)
                            && (r - radius).abs() <= tolerance
                            && off_axis(frame.origin) <= tolerance
                    }
                    _ => false,
                }
            }
        }
    }

    /// How far, in millimetres, an edge on the cutter's support runs
    /// outside its represented extent; zero or less when inside.
    fn excess(&self, edge: &brep::Edge) -> f64 {
        match self {
            Self::Plane { edges, .. } => edges
                .iter()
                .map(|side| side.offset - edge_minimum(edge, side.normal))
                .fold(f64::NEG_INFINITY, f64::max),
            Self::Cylinder {
                origin,
                axis,
                x,
                y,
                radius,
                span,
                angle,
                ..
            } => {
                let base = dot(*axis, *origin);
                let low = edge_minimum(edge, *axis) - base;
                let high = -edge_minimum(edge, scaled(*axis, -1.)) - base;
                let mut excess = (span[0] - low).max(high - span[1]);
                if let Some((middle, half)) = angle {
                    let [a, b] = edge_angles(edge, *origin, *x, *y, *middle);
                    excess = excess.max(radius * (-half - a).max(b - half));
                }
                excess
            }
        }
    }
}

impl Solid {
    /// The exact retained boundary of a Rust solid with one closed shell.
    fn surface_cut_boundary(&self) -> Result<brep::Boundary, SurfaceCutError> {
        let text = self.rust_step_text(OPERATION).map_err(provider)?;
        let imported =
            Self::import_rust_brep(&text, EntityId::new(), self.policy).map_err(provider)?;
        let body = imported
            .imported_brep_body()
            .ok_or_else(|| invalid("A cut piece did not read back as an exact boundary"))?;
        Ok(body.solid.boundary().clone())
    }

    /// The radius about `center` of a sphere enclosing this solid.
    fn surface_cut_reach(&self, center: [f64; 3]) -> Result<f64, SurfaceCutError> {
        let bounds = self.bounds().map_err(provider)?;
        Ok((0..8)
            .map(|corner| {
                length(std::array::from_fn(|i| {
                    if corner & (1 << i) == 0 {
                        bounds.min[i] - center[i]
                    } else {
                        bounds.max[i] - center[i]
                    }
                }))
            })
            .fold(self.policy.minimum_feature_mm.max(1.), f64::max))
    }

    fn surface_cut_tool(
        profile: CurvedProfile,
        height: f64,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Self, SurfaceCutError> {
        let origins: Vec<_> = (0..profile.outer.len())
            .map(|i| multicad_core::references::Origin {
                source: feature,
                role: format!("surface-cut/cutter/{i}"),
            })
            .collect();
        Self::rust_extrude_normal_profile_named(&profile, height, feature, &origins, policy)
            .map_err(provider)
    }

    /// `[inside, outside]` of a tool region.
    fn surface_cut_pieces(
        &self,
        tool: &Self,
        policy: GeometryPolicy,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<[Option<Self>; 2], SurfaceCutError> {
        crate::split::checkpoint(interrupt).map_err(provider)?;
        let inside = self
            .boolean(tool, BooleanOperation::Intersect, policy)
            .map_err(provider)?;
        crate::split::checkpoint(interrupt).map_err(provider)?;
        let outside = self
            .boolean(tool, BooleanOperation::Subtract, policy)
            .map_err(provider)?;
        Ok([inside, outside])
    }

    /// `[front, back]` of a plane cut. Plane Split first, then a half-space
    /// extruded along a direction in the plane for targets it does not take.
    fn surface_cut_plane(
        &self,
        frame: PlaneFrame,
        feature: EntityId,
        policy: GeometryPolicy,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<[Option<Self>; 2], SurfaceCutError> {
        match self.split_by_plane_named(frame, feature, policy, interrupt) {
            Ok(pair) => return Ok([Some(pair.positive), Some(pair.negative)]),
            Err(cause) if cause.message.contains("must cross") => return Ok([None, None]),
            Err(cause) if cause.kind != GeometryErrorKind::Unsupported => {
                return Err(provider(cause));
            }
            Err(_) => {}
        }
        let normal = frame.normal();
        let mut directions = vec![];
        if let Some((_, frame)) = self.normal_sweep_body() {
            directions.push(frame.normal());
        }
        if let Some((_, frame)) = self.axial_cylinder_frame() {
            directions.push(frame.normal());
        }
        directions.extend([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
        let reach = self.surface_cut_reach(frame.origin)? * 4.;
        let mut last = None;
        for direction in directions {
            if dot(direction, normal).abs() > 1e-12 {
                continue;
            }
            let Some(direction) = unit(direction) else {
                continue;
            };
            let profile = CurvedProfile {
                frame: PlaneFrame {
                    origin: sub(frame.origin, scaled(direction, reach)),
                    u: normal,
                    v: cross(direction, normal),
                },
                outer: [[0., -reach], [reach, -reach], [reach, reach], [0., reach]]
                    .iter()
                    .enumerate()
                    .map(|(i, &a)| CurvedEdge2d::Line {
                        a,
                        b: [[0., -reach], [reach, -reach], [reach, reach], [0., reach]]
                            [(i + 1) % 4],
                    })
                    .collect(),
                holes: vec![],
            };
            let tool = Self::surface_cut_tool(profile, 2. * reach, feature, policy)?;
            match self.surface_cut_pieces(&tool, policy, interrupt) {
                Ok(pieces) => return Ok(pieces),
                Err(cause) if cause.problem == SurfaceCutProblem::Unsupported => {
                    last = Some(cause);
                }
                Err(cause) => return Err(cause),
            }
        }
        Err(last.unwrap_or_else(|| {
            unsupported("No exact Rust provider cuts this target with this plane")
        }))
    }

    /// This solid as the exact extrusion of its cap along `axis`, when it is
    /// one closed shell of planar faces that are all parallel or
    /// perpendicular to the axis, with one straight-edged cap at each end
    /// and the same volume.
    fn surface_cut_axis_prism(
        &self,
        axis: [f64; 3],
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Option<Self> {
        if self.normal_sweep_body().is_some() || self.axial_cylinder_frame().is_some() {
            return None;
        }
        let boundary = self.surface_cut_boundary().ok()?;
        if boundary.shells.len() != 1 {
            return None;
        }
        let mut caps = vec![];
        for (index, face) in boundary.faces.iter().enumerate() {
            let Support::Plane(frame) = &face.surface else {
                return None;
            };
            let along = dot(frame.z, axis);
            if (along.abs() - 1.).abs() <= 1e-12 {
                caps.push((dot(frame.origin, axis), index));
            } else if along.abs() > 1e-12 {
                return None;
            }
        }
        caps.sort_by(|a, b| a.0.total_cmp(&b.0));
        let [(low, cap), (high, _)] = caps.as_slice() else {
            return None;
        };
        let height = high - low;
        if height.is_nan() || height <= policy.linear_tolerance_mm {
            return None;
        }
        let cap = &boundary.faces[*cap];
        let Support::Plane(plane) = &cap.surface else {
            return None;
        };
        let u = unit(sub(plane.x, scaled(axis, dot(plane.x, axis))))?;
        let v = cross(axis, u);
        let origin = plane.origin;
        let mut rings = vec![];
        for ring in &cap.loops {
            if ring
                .uses
                .iter()
                .any(|&(edge, _)| !matches!(boundary.edges[edge].curve, Curve::Line { .. }))
            {
                return None;
            }
            let points: Vec<[f64; 2]> = ring_vertices(&boundary, ring)
                .into_iter()
                .map(|p| {
                    let d = sub(p, origin);
                    [dot(d, u), dot(d, v)]
                })
                .collect();
            if points.len() < 3 {
                return None;
            }
            let area: f64 = (0..points.len())
                .map(|i| {
                    let (a, b) = (points[i], points[(i + 1) % points.len()]);
                    a[0] * b[1] - a[1] * b[0]
                })
                .sum();
            rings.push((area, points));
        }
        rings.sort_by(|a, b| b.0.abs().total_cmp(&a.0.abs()));
        let edges = |(area, mut points): (f64, Vec<[f64; 2]>), outer: bool| {
            if (area > 0.) != outer {
                points.reverse();
            }
            (0..points.len())
                .map(|i| CurvedEdge2d::Line {
                    a: points[i],
                    b: points[(i + 1) % points.len()],
                })
                .collect::<Vec<_>>()
        };
        let mut rings = rings.into_iter();
        let outer = edges(rings.next()?, true);
        let holes: Vec<_> = rings.map(|ring| edges(ring, false)).collect();
        let origins: Vec<_> = (0..outer.len() + holes.iter().map(Vec::len).sum::<usize>())
            .map(|i| multicad_core::references::Origin {
                source: feature,
                role: format!("surface-cut/target/{i}"),
            })
            .collect();
        let prism = Self::rust_extrude_normal_profile_named(
            &CurvedProfile {
                frame: PlaneFrame { origin, u, v },
                outer,
                holes,
            },
            height,
            feature,
            &origins,
            policy,
        )
        .ok()?;
        let (original, rebuilt) = (self.volume_mm3().ok()?, prism.volume_mm3().ok()?);
        ((rebuilt - original).abs() <= SURFACE_CUT_VOLUME_RELATIVE * original).then_some(prism)
    }

    /// The solid cylinder of a cylindrical cutter's support, long enough to
    /// pass through the whole target.
    fn surface_cut_cylinder_tool(
        &self,
        cutter: &Cutter,
        radius: f64,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Self, SurfaceCutError> {
        let Cutter::Cylinder {
            origin, axis, x, y, ..
        } = cutter
        else {
            unreachable!("cylinder cutter")
        };
        let reach = self.surface_cut_reach(*origin)?;
        let profile = CurvedProfile {
            frame: PlaneFrame {
                origin: sub(*origin, scaled(*axis, 2. * reach)),
                u: *x,
                v: *y,
            },
            outer: vec![CurvedEdge2d::Circle {
                center: [0., 0.],
                radius_mm: radius,
            }],
            holes: vec![],
        };
        Self::surface_cut_tool(profile, 4. * reach, feature, policy)
    }

    /// Why a cutter left one side empty: it misses the target or only
    /// touches it.
    fn surface_cut_miss(
        &self,
        cutter: &Cutter,
        inside_empty: bool,
        feature: EntityId,
        policy: GeometryPolicy,
        touch: f64,
    ) -> SurfaceCutError {
        let touching = |gap: f64| {
            if gap <= touch {
                refuse(
                    SurfaceCutProblem::Tangent,
                    "The surface only touches the target (tangent contact); it must pass through the solid with material on both sides",
                )
            } else {
                refuse(
                    SurfaceCutProblem::Nonintersecting,
                    format!(
                        "The surface does not reach the target; the nearest material is {gap:.6} mm from its support. Move the surface through the solid"
                    ),
                )
            }
        };
        match cutter {
            Cutter::Plane { frame, .. } => {
                let rotation = [frame.u, cross(frame.normal(), frame.u), frame.normal()];
                let level = dot(frame.normal(), frame.origin);
                match self
                    .transformed(RigidTransform {
                        rotation,
                        translation_mm: [0.; 3],
                    })
                    .and_then(|turned| turned.bounds())
                {
                    Ok(bounds) => {
                        let (low, high) = (bounds.min[2] - level, bounds.max[2] - level);
                        touching(if low >= 0. { low } else { (-high).max(0.) })
                    }
                    Err(_) => refuse(
                        SurfaceCutProblem::Nonintersecting,
                        "The surface does not cross the target; it misses or only touches the solid",
                    ),
                }
            }
            Cutter::Cylinder { radius, .. } => {
                // Grow (or shrink) the support by the contact tolerance: if
                // material then appears on the empty side, the surface touches.
                let probe = if inside_empty {
                    radius + touch
                } else {
                    radius - touch
                };
                let touched = self
                    .surface_cut_cylinder_tool(cutter, probe, feature, policy)
                    .and_then(|tool| {
                        let operation = if inside_empty {
                            BooleanOperation::Intersect
                        } else {
                            BooleanOperation::Subtract
                        };
                        self.boolean(&tool, operation, policy).map_err(provider)
                    });
                match touched {
                    Ok(None) => refuse(
                        SurfaceCutProblem::Nonintersecting,
                        if inside_empty {
                            "The surface does not reach the target; the solid lies wholly outside the cylinder it belongs to. Move the surface through the solid"
                        } else {
                            "The surface does not reach the target; the solid lies wholly inside the cylinder it belongs to. Move the surface through the solid"
                        },
                    ),
                    _ => touching(0.),
                }
            }
        }
    }

    /// Cut this solid with a surface body into its front and back pieces.
    /// See the module documentation for supported families and limits.
    pub fn split_by_surface(
        &self,
        surface: &Surface,
        feature: EntityId,
        policy: GeometryPolicy,
        interrupt: Option<&dyn Fn() -> bool>,
    ) -> Result<SurfaceSplit, SurfaceCutError> {
        policy.validate().map_err(provider)?;
        if feature.is_nil() {
            return Err(invalid("A surface cut needs a producing feature identity"));
        }
        if !self.uses_rust_geometry() || self.geometry_policy() != policy {
            return Err(unsupported(
                "A surface cut needs a Rust solid under its own geometry policy",
            ));
        }
        if self.solid_count().map_err(provider)? != 1 {
            return Err(unsupported(
                "A surface cut needs one connected closed target solid",
            ));
        }
        let tolerance = policy.linear_tolerance_mm * SURFACE_CUT_SPAN_FACTOR;
        let cutter = analyse(surface, tolerance)?;
        crate::split::checkpoint(interrupt).map_err(provider)?;
        let mut subject = None;
        let [front, back] = match &cutter {
            Cutter::Plane { frame, .. } => {
                self.surface_cut_plane(*frame, feature, policy, interrupt)?
            }
            Cutter::Cylinder {
                radius,
                outward_front,
                axis,
                ..
            } => {
                let tool = self.surface_cut_cylinder_tool(&cutter, *radius, feature, policy)?;
                let [inside, outside] = match self.surface_cut_pieces(&tool, policy, interrupt) {
                    Err(cause) if cause.problem == SurfaceCutProblem::Unsupported => {
                        // A retained planar prism along the axis is the same
                        // exact solid as the extrusion of its cap.
                        let Some(prism) = self.surface_cut_axis_prism(*axis, feature, policy)
                        else {
                            return Err(cause);
                        };
                        let pieces = prism.surface_cut_pieces(&tool, policy, interrupt)?;
                        subject = Some(prism);
                        pieces
                    }
                    other => other?,
                };
                if *outward_front {
                    [outside, inside]
                } else {
                    [inside, outside]
                }
            }
        };
        let (front, back) = match (front, back) {
            (Some(front), Some(back)) => (front, back),
            (front, _) => {
                let inside_empty = match &cutter {
                    Cutter::Cylinder { outward_front, .. } => *outward_front != front.is_none(),
                    Cutter::Plane { .. } => true,
                };
                return Err(subject.as_ref().unwrap_or(self).surface_cut_miss(
                    &cutter,
                    inside_empty,
                    feature,
                    policy,
                    tolerance,
                ));
            }
        };
        crate::split::checkpoint(interrupt).map_err(provider)?;
        for (side, piece) in [("front", &front), ("back", &back)] {
            let count = piece.solid_count().map_err(provider)?;
            if count != 1 {
                return Err(refuse(
                    SurfaceCutProblem::Disconnected,
                    format!(
                        "The {side} side of the cut falls into {count} separate pieces; a surface cut keeps one connected solid per side"
                    ),
                ));
            }
        }
        let bounds = self.bounds().map_err(provider)?;
        let [x, y, z] = std::array::from_fn::<_, 3, _>(|i| bounds.max[i] - bounds.min[i]);
        let original = self.volume_mm3().map_err(provider)?;
        let pieces = [
            front.volume_mm3().map_err(provider)?,
            back.volume_mm3().map_err(provider)?,
        ];
        let allowed = (original * SURFACE_CUT_VOLUME_RELATIVE)
            .max(policy.linear_tolerance_mm * 2. * (x * y + y * z + z * x));
        if pieces.iter().any(|v| !v.is_finite() || *v <= 0.)
            || (pieces[0] + pieces[1] - original).abs() > allowed
        {
            return Err(invalid(format!(
                "The cut pieces ({:.9} + {:.9} mm³) do not conserve the target's {original:.9} mm³",
                pieces[0], pieces[1]
            )));
        }
        for (side, piece) in [("front", &front), ("back", &back)] {
            crate::split::checkpoint(interrupt).map_err(provider)?;
            let boundary = piece.surface_cut_boundary()?;
            let mut found = false;
            let mut excess = f64::NEG_INFINITY;
            for face in &boundary.faces {
                if !cutter.carries(&face.surface, tolerance) {
                    continue;
                }
                found = true;
                for ring in &face.loops {
                    for &(edge, _) in &ring.uses {
                        excess = excess.max(cutter.excess(&boundary.edges[edge]));
                    }
                }
            }
            if !found {
                return Err(invalid(format!(
                    "The {side} piece has no face on the surface; the cut could not be verified"
                )));
            }
            if excess.is_nan() || excess > tolerance {
                return Err(refuse(
                    SurfaceCutProblem::NotSpanning,
                    format!(
                        "The surface does not span the target: the cut would run {:.6} mm beyond the surface's edge. Enlarge or move the surface so it crosses the whole solid; it is never extended automatically",
                        excess.max(0.)
                    ),
                ));
            }
        }
        Ok(SurfaceSplit {
            front,
            back,
            family: cutter.family(),
        })
    }
}

#[cfg(test)]
mod tests;

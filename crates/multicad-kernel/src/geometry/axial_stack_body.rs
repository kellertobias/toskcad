//! Placement and persistent references for an exact axial profile union.
use super::*;
use crate::rust_prism_topology::{Builder, position};
use multicad_core::references::{
    AnalyticGeometry, AnchoredFrame, ReferenceFrame, TopologyKind, TopologySnapshot,
};
use multicad_rust_kernel::{
    axial_profile_stack::{self, Curve, Operand, Profile, ProfileStack, Support},
    display, step,
};
use std::collections::BTreeSet;

mod blind_counterbore;

type Point = [f64; 3];

pub(crate) struct AxialStackBody {
    pub(super) feature: EntityId,
    geometry: ProfileStack,
    origins: Vec<Vec<Origin>>,
    inherited_frames: Vec<Vec<AnchoredFrame>>,
}

fn local(frame: PlaneFrame, point: Point) -> Point {
    let delta: Point = std::array::from_fn(|i| point[i] - frame.origin[i]);
    [frame.u, frame.v, frame.normal()].map(|axis| dot(delta, axis))
}

fn vector(frame: PlaneFrame, point: Point) -> Point {
    position(
        PlaneFrame {
            origin: [0.; 3],
            ..frame
        },
        point,
    )
}

fn rectangular_operand(solid: &Solid, frame: PlaneFrame) -> Option<Operand> {
    let (box_, placement) = solid.rust_prism_frame()?;
    if box_.rounded_end().is_some() || box_.inner_loops().len() != 0 {
        return None;
    }
    let target_axes = [frame.u, frame.v, frame.normal()];
    let source_axes = [placement.u, placement.v, placement.normal()];
    let dimensions = box_.dimensions().map(Rational::as_f64);
    let mut extent = [0.; 3];
    for (length, axis) in dimensions.into_iter().zip(source_axes) {
        let mapped = target_axes.map(|target| dot(axis, target));
        let coordinate = mapped.iter().position(|d| (d.abs() - 1.).abs() <= 1e-12)?;
        if extent[coordinate] != 0.
            || mapped
                .iter()
                .enumerate()
                .any(|(i, d)| i != coordinate && d.abs() > 1e-12)
        {
            return None;
        }
        extent[coordinate] = mapped[coordinate].signum() * length;
    }
    let start = local(frame, placement.origin);
    let end: Point = std::array::from_fn(|i| start[i] + extent[i]);
    let lo: Point = std::array::from_fn(|i| start[i].min(end[i]));
    let hi: Point = std::array::from_fn(|i| start[i].max(end[i]));
    Some(Operand {
        span_mm: [lo[2], hi[2]],
        profile: Profile::Rectangle {
            min: [lo[0], lo[1]],
            max: [hi[0], hi[1]],
        },
    })
}

impl Solid {
    /// Place the developed region on the selected, complete lateral face.
    /// The new shell retains the input's cap and side provenance.
    pub fn rust_cylindrical_relief(
        &self,
        face: u32,
        ring: &[[f64; 2]],
        placement: [f64; 2],
        depth_mm: f64,
        feature: EntityId,
    ) -> Result<Self, GeometryError> {
        let Some((_, _, radius, height)) = self.rust_cylinder_axis() else {
            return Err(input(
                "Select the side of an unmodified cylinder or a forward circular extrusion",
            ));
        };
        if feature.is_nil() || face != 2 {
            return Err(input(
                "Pick the curved side of the cylinder, away from its end faces",
            ));
        }
        let (_, frame) = self.axial_cylinder_frame().expect("checked cylinder axis");
        let minimum = self.policy.minimum_feature_mm;
        if depth_mm.abs() < minimum || radius + depth_mm < minimum {
            return Err(input(
                "Use a nonzero depth and leave material between the recess and the cylinder axis",
            ));
        }
        let geometry=ProfileStack::cylindrical_relief(radius,height,ring,placement[0],placement[1],depth_mm,self.policy.linear_tolerance_mm,minimum).map_err(|e|match e{
            axial_profile_stack::Error::Limit=>input("Simplify the outline to at most 128 edges and fewer distinct stations"),
            axial_profile_stack::Error::Unsupported=>input("Use horizontal and vertical sketch lines, keep the outline between the ends and narrower than one circumference"),
            _=>input("Use one simple closed profile with distinct corners and enough clearance from the cylinder ends"),
        })?;
        let source = self.rust_topology().expect("native cylinder")?;
        let origins = geometry
            .faces()
            .iter()
            .enumerate()
            .map(|(index, patch)| {
                let tag = patch.sources[0];
                let mut origins = vec![Origin {
                    source: feature,
                    role: format!("surface-normal.{tag}.{index}"),
                }];
                if tag <= 2
                    && let Some(original) = source
                        .elements
                        .iter()
                        .find(|e| e.key.kind == TopologyKind::Face && e.key.ordinal == tag as u32)
                {
                    origins.extend(original.origins.iter().cloned());
                }
                origins
            })
            .collect();
        AxialStackBody::place_with_origins(geometry, frame, feature, origins, self.policy)
    }

    pub fn union_round_rectangular_stack(
        solids: &[&Self],
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Option<Result<Self, GeometryError>> {
        if solids.len() < 2
            || policy.boolean_fuzzy_mm != 0.
            || solids.iter().any(|s| s.policy != policy)
        {
            return None;
        }
        let mut rounds = solids.iter().enumerate().filter_map(|(i, solid)| {
            solid
                .axial_cylinder_frame()
                .map(|(cylinder, frame)| (i, cylinder, frame))
        });
        let (round, cylinder, frame) = rounds.next()?;
        if rounds.next().is_some() {
            return None;
        }
        let operands = solids
            .iter()
            .enumerate()
            .map(|(i, solid)| {
                if i == round {
                    Some(Operand {
                        span_mm: [0., cylinder.height().as_f64()],
                        profile: Profile::Circle {
                            center: [0.; 2],
                            radius_mm: cylinder.circle().radius().as_f64(),
                        },
                    })
                } else {
                    rectangular_operand(solid, frame)
                }
            })
            .collect::<Option<Vec<_>>>()?;
        let geometry = match ProfileStack::union(
            &operands,
            policy.linear_tolerance_mm,
            policy.minimum_feature_mm,
        ) {
            Ok(geometry) => geometry,
            Err(axial_profile_stack::Error::Limit) => {
                return Some(Err(error(
                    "axial profile union",
                    GeometryErrorKind::Limit,
                    "The union exceeds its analytic profile budget",
                )));
            }
            Err(_) => return None,
        };
        Some(AxialStackBody::place(
            geometry, frame, solids, feature, policy,
        ))
    }

    pub(crate) fn axial_stack_body(&self) -> Option<(&AxialStackBody, PlaneFrame)> {
        match &self.body {
            SolidBody::AxialStack(body, frame) => Some((body, *frame)),
            _ => None,
        }
    }

    pub fn rust_rectangular_blind_counterbore_source(
        &self,
    ) -> Option<(axial_profile_stack::BlindCounterboreSource<'_>, PlaneFrame)> {
        let (body, frame) = self.axial_stack_body()?;
        Some((body.geometry.rectangular_blind_counterbore_source()?, frame))
    }

    pub(super) fn from_imported_axial_stack(
        geometry: ProfileStack,
        frame: PlaneFrame,
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Self, GeometryError> {
        let origins = (0..geometry.faces().len())
            .map(|index| {
                vec![Origin {
                    source: feature,
                    role: format!("step.axial-face.{index}"),
                }]
            })
            .collect();
        AxialStackBody::place_with_origins(geometry, frame, feature, origins, policy)
    }
}

impl AxialStackBody {
    pub(super) fn append_step(
        &self,
        writer: &mut step::Writer,
        frame: PlaneFrame,
    ) -> Result<(), step::StepError> {
        writer.append_axial_profile_stack(&self.geometry, frame.origin, frame.u, frame.v)
    }

    fn place(
        geometry: ProfileStack,
        frame: PlaneFrame,
        solids: &[&Solid],
        feature: EntityId,
        policy: GeometryPolicy,
    ) -> Result<Solid, GeometryError> {
        if feature.is_nil() {
            return Err(input("Axial union requires a source feature"));
        }
        let snapshots = solids
            .iter()
            .map(|solid| solid.rust_topology().expect("Rust operand"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut origins = Vec::with_capacity(geometry.faces().len());
        for (i, face) in geometry.faces().iter().enumerate() {
            let mut ancestry = BTreeSet::new();
            let center = position(frame, face.center_mm);
            for &source in &face.sources {
                for original in &snapshots[source].elements {
                    if original.key.kind != TopologyKind::Face {
                        continue;
                    }
                    let coplanar = match (face.support, original.geometry) {
                        (
                            Support::Plane { normal },
                            Some(AnalyticGeometry::Plane { frame: plane }),
                        ) => {
                            let normal = vector(frame, normal);
                            let delta: Point =
                                std::array::from_fn(|j| center[j] - plane.origin_mm[j]);
                            dot(normal, plane.normal()) > 1. - 1e-10
                                && dot(delta, normal).abs() <= policy.linear_tolerance_mm
                        }
                        (Support::Cylinder { .. }, None) => true,
                        _ => false,
                    };
                    if coplanar {
                        ancestry.extend(original.origins.iter().cloned());
                    }
                }
            }
            origins.push(
                std::iter::once(Origin {
                    source: feature,
                    role: format!("axial.face.{i}"),
                })
                .chain(ancestry)
                .collect(),
            );
        }
        Self::place_with_origins(geometry, frame, feature, origins, policy)
    }

    fn place_with_origins(
        geometry: ProfileStack,
        frame: PlaneFrame,
        feature: EntityId,
        origins: Vec<Vec<Origin>>,
        policy: GeometryPolicy,
    ) -> Result<Solid, GeometryError> {
        Self::place_with_frames(geometry, frame, feature, origins, vec![], policy)
    }

    fn place_with_frames(
        geometry: ProfileStack,
        frame: PlaneFrame,
        feature: EntityId,
        origins: Vec<Vec<Origin>>,
        inherited_frames: Vec<Vec<AnchoredFrame>>,
        policy: GeometryPolicy,
    ) -> Result<Solid, GeometryError> {
        let body = Self {
            feature,
            geometry,
            origins,
            inherited_frames,
        };
        frame.checked_metric_bounds(body.bounds(PlaneFrame::default()), policy)?;
        let bounds = body.bounds(frame);
        policy.point(bounds.min)?;
        policy.point(bounds.max)?;
        Ok(Solid {
            body: SolidBody::AxialStack(Rc::new(body), frame),
            policy,
            provenance: vec![],
            rust_origins: vec![],
            retained_placement: None,
        })
    }

    /// Chart subdivisions on the very same cylinder have no visible crease.
    pub(super) fn smooth_edges(&self) -> BTreeSet<u32> {
        let mut supports = vec![None; self.geometry.edges().len()];
        let mut seams = BTreeSet::new();
        for face in self.geometry.faces() {
            if !matches!(face.support, Support::Cylinder { .. }) {
                continue;
            }
            for side in &face.boundary {
                if supports[side.edge].replace(face.support) == Some(face.support) {
                    seams.insert(side.edge as u32);
                }
            }
        }
        seams
    }

    pub(super) fn volume_mm3(&self) -> f64 {
        self.geometry.volume_mm3()
    }

    pub(super) fn bounds(&self, frame: PlaneFrame) -> Bounds {
        let mut bounds = Bounds {
            min: [f64::INFINITY; 3],
            max: [f64::NEG_INFINITY; 3],
        };
        let mut include = |point| {
            let point = position(frame, point);
            for (i, value) in point.into_iter().enumerate() {
                bounds.min[i] = bounds.min[i].min(value);
                bounds.max[i] = bounds.max[i].max(value);
            }
        };
        for &point in self.geometry.vertices() {
            include(point);
        }
        // A coordinate extremum can occur between the endpoints of a rim.
        for edge in self.geometry.edges() {
            let Curve::Arc {
                center_mm,
                radius_mm,
                sweep_rad,
            } = edge.curve
            else {
                continue;
            };
            let a = self.geometry.vertices()[edge.vertices[0]];
            let phase = (a[1] - center_mm[1]).portable_atan2(a[0] - center_mm[0]);
            for i in 0..3 {
                let phase_max = frame.v[i].portable_atan2(frame.u[i]);
                for angle in [phase_max, phase_max + std::f64::consts::PI] {
                    let progress =
                        ((angle - phase) * sweep_rad.signum()).rem_euclid(std::f64::consts::TAU);
                    if progress <= sweep_rad.abs() {
                        include([
                            center_mm[0] + radius_mm * angle.portable_cos(),
                            center_mm[1] + radius_mm * angle.portable_sin(),
                            center_mm[2],
                        ]);
                    }
                }
            }
        }
        bounds
    }

    fn plane(&self, face: usize, frame: PlaneFrame) -> Option<ReferenceFrame> {
        let face = &self.geometry.faces()[face];
        let Support::Plane { normal } = face.support else {
            return None;
        };
        let edge = &self.geometry.edges()[face.boundary[0].edge];
        let origin = self.geometry.vertices()[edge.vertices[0]];
        let basis = normal.iter().position(|coordinate| *coordinate != 0.)?;
        let u = if normal[0] != 0. && normal[1] != 0. {
            [0., 0., 1.]
        } else {
            std::array::from_fn(|i| f64::from(i == (basis + 1) % 3))
        };
        Some(ReferenceFrame {
            origin_mm: position(frame, origin),
            u: vector(frame, u),
            v: vector(frame, cross(normal, u)),
        })
    }

    pub(super) fn faces(&self, frame: PlaneFrame) -> Vec<Face> {
        self.geometry
            .faces()
            .iter()
            .enumerate()
            .map(|(index, face)| Face {
                index: index as u32,
                plane: self
                    .plane(index, frame)
                    .map(|plane| (plane.origin_mm, plane.normal())),
                center_mm: position(frame, face.center_mm),
                area_mm2: face.area_mm2,
            })
            .collect()
    }

    pub(crate) fn planar_loops(&self, face: u32) -> Vec<Vec<(u32, bool)>> {
        self.geometry
            .faces()
            .get(face as usize)
            .and_then(|face| {
                matches!(face.support, Support::Plane { .. }).then(|| {
                    face.boundary
                        .iter()
                        .map(|use_| (use_.edge as u32, !use_.forward))
                        .collect()
                })
            })
            .into_iter()
            .collect()
    }

    pub(crate) fn topology(
        &self,
        frame: PlaneFrame,
        owner: EntityId,
        revision: u64,
    ) -> TopologySnapshot {
        let mut builder = Builder::new(self.origins.clone());
        let mut edge_faces = vec![Vec::new(); self.geometry.edges().len()];
        let mut vertex_faces = vec![BTreeSet::new(); self.geometry.vertices().len()];
        for (i, face) in self.geometry.faces().iter().enumerate() {
            for use_ in &face.boundary {
                edge_faces[use_.edge].push(i);
                for vertex in self.geometry.edges()[use_.edge].vertices {
                    vertex_faces[vertex].insert(i);
                }
            }
        }
        for (i, edge) in self.geometry.edges().iter().enumerate() {
            let [a, b] = edge.vertices.map(|j| self.geometry.vertices()[j]);
            let geometry = match edge.curve {
                Curve::Line => AnalyticGeometry::Line {
                    a_mm: position(frame, a),
                    b_mm: position(frame, b),
                },
                Curve::Arc {
                    center_mm,
                    radius_mm,
                    sweep_rad,
                } => {
                    let u = [
                        (a[0] - center_mm[0]) / radius_mm,
                        (a[1] - center_mm[1]) / radius_mm,
                        0.,
                    ];
                    let v = [-u[1], u[0], 0.];
                    AnalyticGeometry::CircularArc {
                        frame: ReferenceFrame {
                            origin_mm: position(frame, center_mm),
                            u: vector(frame, u),
                            v: vector(frame, v),
                        },
                        radius_mm,
                        start_rad: 0.,
                        sweep_rad,
                    }
                }
            };
            builder.non_face(geometry, &edge_faces[i]);
        }
        for (i, &vertex) in self.geometry.vertices().iter().enumerate() {
            let incident: Vec<_> = vertex_faces[i].iter().copied().collect();
            builder.non_face(
                AnalyticGeometry::Point {
                    position_mm: position(frame, vertex),
                },
                &incident,
            );
        }
        for (i, face) in self.geometry.faces().iter().enumerate() {
            let plane = self.plane(i, frame);
            builder.face(
                i,
                plane,
                plane,
                face.boundary
                    .iter()
                    .flat_map(|use_| edge_faces[use_.edge].iter().copied())
                    .filter(|neighbor| *neighbor != i),
            );
        }
        let mut elements = builder.into_elements();
        for element in &mut elements {
            if element.key.kind == TopologyKind::Face
                && let Some(anchors) = self.inherited_frames.get(element.key.ordinal as usize)
            {
                element
                    .frames
                    .extend(anchors.iter().map(|anchor| AnchoredFrame {
                        origin: anchor.origin.clone(),
                        frame: crate::rust_prism_topology::place_frame(frame, anchor.frame),
                    }));
            }
        }
        TopologySnapshot {
            owner,
            revision,
            elements: elements.into(),
        }
    }

    pub(super) fn mesh(
        &self,
        frame: PlaneFrame,
        options: display::Tessellation,
    ) -> Result<Mesh, GeometryError> {
        crate::rust_display::placed_mesh(
            display::axial_profile_stack(&self.geometry, options),
            frame,
            false,
        )
    }
}

#[cfg(test)]
mod metric_frame_tests {
    use super::*;
    #[test]
    fn axial_stack_constructor_checks_negative_local_levels() {
        let policy = GeometryPolicy::default();
        let frame = PlaneFrame {
            u: [1. + 4e-11, 0., 0.],
            ..Default::default()
        };
        for length in [10., 1_000_000.] {
            let geometry = ProfileStack::union(
                &[
                    Operand {
                        span_mm: [-length, 1.],
                        profile: Profile::Rectangle {
                            min: [-1.; 2],
                            max: [1.; 2],
                        },
                    },
                    Operand {
                        span_mm: [0., 2.],
                        profile: Profile::Circle {
                            center: [0.; 2],
                            radius_mm: 1.,
                        },
                    },
                ],
                policy.linear_tolerance_mm,
                policy.minimum_feature_mm,
            )
            .unwrap();
            let result = Solid::from_imported_axial_stack(geometry, frame, EntityId::new(), policy);
            if length > 100. {
                assert_eq!(
                    result
                        .err()
                        .expect("remote negative level metric displacement")
                        .kind,
                    GeometryErrorKind::Unsupported
                );
            } else {
                result.unwrap();
            }
        }
    }
}

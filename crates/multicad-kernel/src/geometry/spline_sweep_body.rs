//! Exact source curves for a verified imported normal sweep.
use super::normal_sweep_body::StockHistory;
use super::{
    GeometryError, GeometryErrorKind, Mesh, PlaneFrame, Solid, SolidBody, normal_sweep_body,
};
use crate::{
    Bounds, Face,
    rust_prism_topology::{Builder, place_frame, position},
};
use multicad_core::{
    document::EntityId,
    references::{AnalyticGeometry, Origin, ReferenceFrame, TopologySnapshot},
};
use multicad_precision::PortableMath as _;
use multicad_rust_kernel::{
    display::{MeshError, Tessellation},
    normal_sweep::Edge as AnalyticEdge,
    spline_sweep::{Edge, Sweep},
    step_read::SplineEdge,
};

mod authored;
mod identity;

pub(crate) struct SplineSweepBody {
    pub(super) feature: EntityId,
    pub(super) sweep: Sweep,
    wall_areas: Vec<f64>,
    wall_offsets: Vec<usize>,
    wall_origins: Vec<Vec<Origin>>,
    authored: Option<AuthoredFrames>,
    opaque_caps: Option<[Origin; 2]>,
    /// Per wall, the exact authored Bézier span the wall lies in. Rim
    /// references use it, so manufacturing patches never become sketch
    /// geometry. Empty for imported or unauthored sweeps.
    wall_sources: Vec<Option<std::rc::Rc<SourceSpan>>>,
    stock_history: Option<StockHistory>,
}

/// One exact authored Bézier span in the sweep frame, with its source
/// weights and its knot interval in the authored parameter.
pub(super) struct SourceSpan {
    pub(super) poles: Vec<[f64; 2]>,
    pub(super) weights: Vec<f64>,
    pub(super) interval: [f64; 2],
}

struct AuthoredFrames {
    reverse: bool,
    walls: Vec<Option<ReferenceFrame>>,
    source_error_mm: f64,
}

/// One exact world Bézier span for a rim reference.
pub(crate) struct RimSpan {
    pub(crate) poles: Vec<[f64; 3]>,
    pub(crate) weights: Vec<f64>,
    /// The span's knot interval in the authored source parameter.
    pub(crate) interval: [f64; 2],
}

impl Solid {
    /// Authoritative retained source loops and their current solid placement.
    pub fn rust_spline_sweep_data(&self) -> Option<(&Sweep, PlaneFrame)> {
        self.spline_sweep_body()
            .map(|(body, frame)| (&body.sweep, frame))
    }
    pub(crate) fn spline_sweep_body(&self) -> Option<(&SplineSweepBody, PlaneFrame)> {
        if let SolidBody::SplineSweep(body, frame) = &self.body {
            Some((body, *frame))
        } else {
            None
        }
    }

    /// The exact world Bézier span of a spline sweep rim edge, in authored
    /// source order with its source weights and knot interval: the
    /// authored span the edge lies in, or the edge itself when it is one
    /// span. References report source parameters, not ring traversal.
    pub(crate) fn spline_rim_bezier(&self, ordinal: u32) -> Option<RimSpan> {
        let (body, frame) = self.spline_sweep_body()?;
        body.rim_bezier(frame, ordinal)
    }
}

impl SplineSweepBody {
    pub(super) fn new(
        feature: EntityId,
        sweep: Sweep,
        frame: PlaneFrame,
        tolerance: f64,
    ) -> Result<Self, GeometryError> {
        Self::new_controlled(feature, sweep, frame, tolerance, None)
    }
    pub(super) fn new_controlled(
        feature: EntityId,
        sweep: Sweep,
        frame: PlaneFrame,
        tolerance: f64,
        checkpoint: crate::spline_edits::QueryCheckpoint<'_>,
    ) -> Result<Self, GeometryError> {
        let wall_areas = sweep
            .edges()
            .map(|edge| {
                if let Some(checkpoint) = checkpoint {
                    checkpoint()?;
                }
                let [_, upper] = edge.length_bounds_mm(tolerance).map_err(|cause| {
                    super::error(
                        "spline sweep",
                        match cause {
                            multicad_rust_kernel::spline_sweep::Error::Invalid => {
                                GeometryErrorKind::InvalidResult
                            }
                            multicad_rust_kernel::spline_sweep::Error::Limit => {
                                GeometryErrorKind::Limit
                            }
                        },
                        "Cannot bound the spline wall area",
                    )
                })?;
                if let Some(checkpoint) = checkpoint {
                    checkpoint()?;
                }
                Ok(upper * sweep.height_mm())
            })
            .collect::<Result<_, GeometryError>>()?;
        let wall_origins = identity::walls(feature, &sweep, frame);
        let mut count = 0;
        let wall_offsets = sweep
            .rings()
            .map(|ring| {
                let offset = count;
                count += ring.len();
                offset
            })
            .collect();
        let opaque_caps = Some(identity::caps(feature, &sweep, frame));
        Ok(Self {
            feature,
            sweep,
            wall_areas,
            wall_offsets,
            wall_origins,
            authored: None,
            opaque_caps,
            wall_sources: Vec::new(),
            stock_history: None,
        })
    }

    pub(super) fn name_box_blends(
        &mut self,
        frame: PlaneFrame,
        origins: Vec<Origin>,
        stock: &TopologySnapshot,
        tolerance: f64,
    ) -> Result<(), GeometryError> {
        self.opaque_caps = None;
        self.wall_origins = origins
            .iter()
            .map(|origin| authored::aliases(self.feature, origin))
            .collect();
        self.stock_history = Some(StockHistory::capture(
            stock,
            &self.topology(frame, self.feature, 0),
            frame,
            tolerance,
        )?);
        Ok(())
    }

    pub(super) fn source_enclosure(&self) -> (f64, f64) {
        self.authored
            .as_ref()
            .map_or((0., 0.), |a| (a.source_error_mm, 1e-6))
    }
    fn cap(&self, frame: PlaneFrame, top: bool) -> ReferenceFrame {
        let height = if top { self.sweep.height_mm() } else { 0. };
        ReferenceFrame {
            origin_mm: position(frame, [0., 0., height]),
            u: frame.u,
            v: frame.v,
        }
    }

    pub(crate) fn legacy_drawing_rims_supported(&self) -> bool {
        self.sweep.holes().is_empty() || self.sweep.hole().is_some()
    }
    pub(crate) fn axial_drawing_rims(
        &self,
        frame: PlaneFrame,
        top: bool,
    ) -> (
        PlaneFrame,
        &[Edge],
        impl Iterator<Item = AnalyticGeometry> + '_,
    ) {
        let cap = self.cap(frame, top);
        let positioned = PlaneFrame {
            origin: cap.origin_mm,
            ..frame
        };
        let rims = self
            .sweep
            .outline()
            .iter()
            .filter_map(|edge| match edge {
                Edge::Analytic(edge) => Some(*edge),
                Edge::Cubic(_) | Edge::Rational(_) => None,
            })
            .chain(self.sweep.hole())
            .map(move |edge| normal_sweep_body::rim_in_frame(edge, cap));
        (positioned, self.sweep.outline(), rims)
    }

    fn side_plane(frame: PlaneFrame, edge: &Edge) -> Option<ReferenceFrame> {
        let Edge::Analytic(AnalyticEdge::Line { a, b }) = edge else {
            return None;
        };
        let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
        let length = dx.portable_hypot(dy);
        Some(ReferenceFrame {
            origin_mm: frame.point(*a),
            u: std::array::from_fn(|i| (dx * frame.u[i] + dy * frame.v[i]) / length),
            v: frame.normal(),
        })
    }

    pub(super) fn bounds(&self, frame: PlaneFrame) -> Bounds {
        let normal = frame.normal();
        let support = |i: usize, sign: f64| {
            self.sweep
                .support([sign * frame.u[i], sign * frame.v[i], sign * normal[i]])
        };
        Bounds {
            min: std::array::from_fn(|i| frame.origin[i] - support(i, -1.)),
            max: std::array::from_fn(|i| frame.origin[i] + support(i, 1.)),
        }
    }

    pub(super) fn faces(&self, frame: PlaneFrame) -> Vec<Face> {
        let [cx, cy, middle] = self.sweep.centroid_mm();
        let normal = frame.normal();
        let caps = [false, true].into_iter().map(|top| {
            let cap = self.cap(frame, top);
            Face {
                index: u32::from(top),
                plane: Some((cap.origin_mm, normal.map(|v| if top { v } else { -v }))),
                center_mm: position(frame, [cx, cy, if top { 2. * middle } else { 0. }]),
                area_mm2: self.sweep.area_mm2(),
            }
        });
        let wall = |index: usize, [x, y]: [f64; 2], support: Option<ReferenceFrame>| Face {
            index: index as u32 + 2,
            plane: support.map(|plane| (plane.origin_mm, plane.normal())),
            center_mm: position(frame, [x, y, middle]),
            area_mm2: self.wall_areas[index],
        };
        caps.chain(self.sweep.edges().enumerate().map(|(i, edge)| {
            let center = match edge {
                Edge::Analytic(edge) => edge.centroid(),
                Edge::Cubic(_) | Edge::Rational(_) => edge.point(0.5),
            };
            wall(i, center, Self::side_plane(frame, edge))
        }))
        .collect()
    }

    pub(super) fn mesh(
        &self,
        frame: PlaneFrame,
        mut options: Tessellation,
    ) -> Result<Mesh, GeometryError> {
        if let Some(authored) = &self.authored {
            options.deflection -= authored.source_error_mm;
            options.angle -= 1e-6;
            if options.deflection <= 0. || options.angle <= 0. {
                return Err(super::error(
                    "spline mesh",
                    GeometryErrorKind::InvalidResult,
                    "Requested mesh error is below the certified source conversion enclosure",
                ));
            }
        }
        crate::rust_display::placed_mesh(self.sweep.mesh(options), frame, false)
    }

    pub(crate) fn topology(
        &self,
        frame: PlaneFrame,
        owner: EntityId,
        revision: u64,
    ) -> TopologySnapshot {
        let wall_count = self.wall_areas.len();
        let mut origins: Vec<_> = ["cap.start", "cap.end"]
            .into_iter()
            .enumerate()
            .map(|(index, role)| {
                vec![self.opaque_caps.as_ref().map_or_else(
                    || Origin {
                        source: self.feature,
                        role: role.into(),
                    },
                    |caps| caps[index].clone(),
                )]
            })
            .chain(self.wall_origins.iter().cloned())
            .collect();
        if let Some(history) = &self.stock_history {
            history.add_face_origins(&mut origins);
        }
        let mut build = Builder::new(origins);
        for top in [false, true] {
            let cap_index = usize::from(top);
            let cap = self.cap(frame, top);
            let outward = if top {
                cap
            } else {
                ReferenceFrame {
                    v: cap.v.map(|v| -v),
                    ..cap
                }
            };
            let anchor = ReferenceFrame {
                v: cap.v.map(|v| {
                    if self.authored.as_ref().is_some_and(|a| a.reverse) {
                        -v
                    } else {
                        v
                    }
                }),
                ..cap
            };
            build.face(cap_index, Some(outward), Some(anchor), 2..wall_count + 2);
            let mut offset = 0;
            for ring in self.sweep.rings() {
                let circle = matches!(ring, [Edge::Analytic(AnalyticEdge::Circle { .. })]);
                for (i, edge) in ring.iter().enumerate() {
                    let index = offset + i;
                    let incident = [cap_index, index + 2];
                    match edge {
                        Edge::Analytic(edge) => {
                            let rim = if circle && let Some(authored) = &self.authored {
                                let AnalyticEdge::Circle {
                                    center, radius_mm, ..
                                } = *edge
                                else {
                                    unreachable!("circle ring")
                                };
                                normal_sweep_body::rim_in_frame(
                                    AnalyticEdge::Circle {
                                        center: [
                                            center[0],
                                            if authored.reverse {
                                                -center[1]
                                            } else {
                                                center[1]
                                            },
                                        ],
                                        radius_mm,
                                        clockwise: false,
                                    },
                                    ReferenceFrame {
                                        v: cap.v.map(|v| if authored.reverse { -v } else { v }),
                                        ..cap
                                    },
                                )
                            } else {
                                normal_sweep_body::rim_in_frame(*edge, cap)
                            };
                            build.non_face(rim, &incident);
                        }
                        Edge::Cubic(_) | Edge::Rational(_) => build.non_analytic_edge(&incident),
                    }
                    if !circle {
                        let [x, y] = edge.point(0.);
                        let previous = offset + (i + ring.len() - 1) % ring.len();
                        build.non_face(
                            AnalyticGeometry::Point {
                                position_mm: position(
                                    frame,
                                    [x, y, if top { self.sweep.height_mm() } else { 0. }],
                                ),
                            },
                            &[cap_index, previous + 2, index + 2],
                        );
                    }
                }
                offset += ring.len();
            }
        }
        let mut offset = 0;
        for ring in self.sweep.rings() {
            if matches!(ring, [Edge::Analytic(AnalyticEdge::Circle { .. })]) {
                build.face(offset + 2, None, None, [0, 1]);
            } else {
                for (i, edge) in ring.iter().enumerate() {
                    let index = offset + i;
                    let wall = index + 2;
                    let previous = offset + (i + ring.len() - 1) % ring.len() + 2;
                    let next = offset + (i + 1) % ring.len() + 2;
                    let plane = Self::side_plane(frame, edge);
                    let anchor = self.authored.as_ref().map_or(plane, |authored| {
                        authored.walls[index].map(|anchor| place_frame(frame, anchor))
                    });
                    build.face(wall, plane, anchor, [0, 1, previous, next]);
                    let [x, y] = edge.point(0.);
                    build.non_face(
                        AnalyticGeometry::Line {
                            a_mm: position(frame, [x, y, 0.]),
                            b_mm: position(frame, [x, y, self.sweep.height_mm()]),
                        },
                        &[previous, wall],
                    );
                }
            }
            offset += ring.len();
        }
        let mut elements = build.into_elements();
        if let Some(history) = &self.stock_history {
            history.restore(frame, &mut elements);
        }
        TopologySnapshot {
            owner,
            revision,
            elements: elements.into(),
        }
    }

    pub(super) fn matches_splines(
        &self,
        frame: PlaneFrame,
        readback: &[SplineEdge],
        tolerance: f64,
    ) -> bool {
        let project = |point: [f64; 3]| super::dot(point, frame.u);
        let mut starts: Vec<_> = readback
            .iter()
            .enumerate()
            .flat_map(|(i, curve)| {
                let poles = curve.poles_mm();
                [
                    (project(poles[0]), i, false),
                    (project(poles[poles.len() - 1]), i, true),
                ]
            })
            .collect();
        starts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut used = vec![false; readback.len()];
        let mut count = 0;
        for cubic in self.sweep.edges().filter_map(|edge| match edge {
            Edge::Cubic(cubic) => Some(cubic),
            Edge::Analytic(_) | Edge::Rational(_) => None,
        }) {
            for z in [0., self.sweep.height_mm()] {
                let place = |[x, y]: [f64; 2]| position(frame, [x, y, z]);
                let start = project(place(cubic.point(0.)));
                let index = starts.partition_point(|entry| entry.0 < start - tolerance * 2.);
                let Some((_, found, _)) = starts[index..]
                    .iter()
                    .take_while(|entry| entry.0 <= start + tolerance * 2.)
                    .find(|&&(_, i, reversed)| {
                        if used[i] || readback[i].weights().is_some() {
                            return false;
                        }
                        let mut actual = readback[i].bezier_spans();
                        let mut expected = cubic.bezier_spans();
                        actual.len() == expected.len()
                            && expected.all(|span| {
                                let actual = if reversed {
                                    let mut span =
                                        actual.next_back().expect("matching span counts");
                                    span.reverse();
                                    span
                                } else {
                                    actual.next().expect("matching span counts")
                                };
                                // A cubic remains inside its Bezier control hull.
                                // Comparing every matched control bounds the whole trim.
                                span.map(place).into_iter().zip(actual).all(|(a, b)| {
                                    a.into_iter()
                                        .zip(b)
                                        .all(|(a, b)| (a - b).abs() <= tolerance)
                                })
                            })
                    })
                else {
                    return false;
                };
                used[*found] = true;
                count += 1;
            }
        }
        for curve in self.sweep.edges().filter_map(|edge| match edge {
            Edge::Rational(curve) => Some(curve),
            Edge::Cubic(_) | Edge::Analytic(_) => None,
        }) {
            let mut poles = curve.poles().to_vec();
            let mut weights = curve.weights().to_vec();
            if curve.reversed() {
                poles.reverse();
                weights.reverse();
            }
            // Positive weights keep both curves in their control hulls. A
            // relative weight change δ moves a point by at most 2δ times
            // the hull diameter, so bound it by a quarter of the tolerance.
            let diameter = poles
                .iter()
                .flat_map(|a| {
                    poles
                        .iter()
                        .map(move |b| (a[0] - b[0]).portable_hypot(a[1] - b[1]))
                })
                .fold(0., f64::max);
            let weight_tolerance = tolerance / (8. * (diameter + 1.));
            for z in [0., self.sweep.height_mm()] {
                let place = |[x, y]: [f64; 2]| position(frame, [x, y, z]);
                let start = project(place(poles[0]));
                let index = starts.partition_point(|entry| entry.0 < start - tolerance * 2.);
                let Some((_, found, _)) = starts[index..]
                    .iter()
                    .take_while(|entry| entry.0 <= start + tolerance * 2.)
                    .find(|&&(_, i, reversed)| {
                        let Some(actual_weights) = readback[i].weights() else {
                            return false;
                        };
                        let mut actual_poles = readback[i].poles_mm().to_vec();
                        let mut actual_weights = actual_weights.to_vec();
                        if reversed {
                            actual_poles.reverse();
                            actual_weights.reverse();
                        }
                        !used[i]
                            && actual_poles.len() == poles.len()
                            && poles.iter().zip(&actual_poles).all(|(&a, b)| {
                                place(a)
                                    .into_iter()
                                    .zip(b)
                                    .all(|(a, b)| (a - b).abs() <= tolerance)
                            })
                            && weights.iter().zip(&actual_weights).all(|(a, b)| {
                                (a / weights[0] - b / actual_weights[0]).abs()
                                    <= weight_tolerance * (a / weights[0])
                            })
                    })
                else {
                    return false;
                };
                used[*found] = true;
                count += 1;
            }
        }
        count == readback.len()
    }

    fn rim_edge(&self, ordinal: u32) -> Option<(&Edge, f64)> {
        let stride = self.wall_areas.len();
        let index = ordinal as usize;
        if index >= 2 * stride {
            return None;
        }
        let wall = index % stride;
        let ring = self.wall_offsets.partition_point(|&offset| offset <= wall) - 1;
        let edges = if ring == 0 {
            self.sweep.outline()
        } else {
            &self.sweep.holes()[ring - 1]
        };
        let edge = edges.get(wall - self.wall_offsets[ring])?;
        let height = if index >= stride {
            self.sweep.height_mm()
        } else {
            0.
        };
        Some((edge, height))
    }

    fn rim_bezier(&self, frame: PlaneFrame, ordinal: u32) -> Option<RimSpan> {
        let (edge, height) = self.rim_edge(ordinal)?;
        let wall = ordinal as usize % self.wall_areas.len();
        let (poles, weights, interval) = match (self.wall_sources.get(wall), edge) {
            (Some(Some(source)), _) => (
                source.poles.clone(),
                source.weights.clone(),
                source.interval,
            ),
            (_, Edge::Rational(curve)) => {
                (curve.poles().to_vec(), curve.weights().to_vec(), [0., 1.])
            }
            (_, Edge::Cubic(cubic)) if cubic.knots().len() == 2 => {
                (cubic.poles().to_vec(), vec![1.; 4], [0., 1.])
            }
            (_, Edge::Cubic(_) | Edge::Analytic(_)) => return None,
        };
        Some(RimSpan {
            poles: poles
                .into_iter()
                .map(|[x, y]| position(frame, [x, y, height]))
                .collect(),
            weights,
            interval,
        })
    }

    pub(super) fn sample_rim(
        &self,
        frame: PlaneFrame,
        ordinal: u32,
        options: Tessellation,
    ) -> Option<Result<Vec<[f64; 3]>, MeshError>> {
        let stride = self.wall_areas.len();
        let index = ordinal as usize;
        let wall = index % stride;
        let ring = self.wall_offsets.partition_point(|&offset| offset <= wall) - 1;
        let edges = if ring == 0 {
            self.sweep.outline()
        } else {
            &self.sweep.holes()[ring - 1]
        };
        let edge = edges.get(wall - self.wall_offsets[ring])?;
        if index >= 2 * stride || !matches!(edge, Edge::Cubic(_) | Edge::Rational(_)) {
            return None;
        }
        let height = if index >= stride {
            self.sweep.height_mm()
        } else {
            0.
        };
        Some(edge.sample(options).map(|points| {
            points
                .into_iter()
                .map(|[x, y]| position(frame, [x, y, height]))
                .collect()
        }))
    }
}

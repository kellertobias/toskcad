use multicad_core::{
    document::EntityId,
    drawings::{
        self, AnnotationGraphic, AnnotationKind, DimensionMeasure, DimensionPoint, DrawingView,
        LinearDirection, Page, SheetDimensionMeasure,
    },
    inspection::{GeometryReference, ScalarMetric, analytic_metrics},
    references::AnalyticGeometry,
};
use multicad_precision::PortableMath as _;

pub(super) const PRECISION: u8 = 3;

#[derive(Clone, Debug)]
pub(super) struct Pick {
    pub view: Option<EntityId>,
    pub reference: Option<GeometryReference>,
    pub geometry: AnalyticGeometry,
    pub center: bool,
    pub hole: Option<drawings::HoleDetails>,
}

impl Pick {
    pub fn paper(geometry: AnalyticGeometry, center: bool) -> Self {
        Self {
            view: None,
            hole: None,
            reference: None,
            geometry,
            center,
        }
    }

    pub fn fresh(mut self) -> Self {
        if let Some(reference) = &mut self.reference {
            reference.intent.id = EntityId::new();
        }
        self
    }

    pub fn distinct_from(&self, other: &Self) -> bool {
        self.view == other.view && self.geometry != other.geometry
    }

    pub fn point(&self) -> Option<[f64; 3]> {
        match self.geometry {
            AnalyticGeometry::Point { position_mm } => Some(position_mm),
            AnalyticGeometry::CircularArc { frame, .. } => Some(frame.origin_mm),
            _ => None,
        }
    }

    fn line(&self) -> Option<([f64; 3], [f64; 3])> {
        let AnalyticGeometry::Line { a_mm, b_mm } = self.geometry else {
            return None;
        };
        Some((a_mm, b_mm))
    }

    fn dimension_point(&self) -> Option<DimensionPoint> {
        let reference = self.reference.clone()?;
        Some(match self.geometry {
            AnalyticGeometry::Point { .. } => DimensionPoint::Vertex { vertex: reference },
            AnalyticGeometry::CircularArc { .. } => DimensionPoint::Center { edge: reference },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy)]
pub(super) enum Measure<'a> {
    Distance(&'a Pick, &'a Pick),
    Perpendicular { point: &'a Pick, line: &'a Pick },
    Radial { circle: &'a Pick, diameter: bool },
    Lines(&'a Pick, &'a Pick),
    Points(&'a Pick, &'a Pick, &'a Pick),
}

impl<'a> Measure<'a> {
    pub fn from_picks(picks: &[&'a Pick], diameter: Option<bool>) -> Option<Self> {
        match picks {
            [circle] if !circle.center => {
                let AnalyticGeometry::CircularArc { sweep_rad, .. } = circle.geometry else {
                    return None;
                };
                Some(Self::Radial {
                    circle,
                    diameter: diameter.unwrap_or(sweep_rad.abs() >= std::f64::consts::TAU - 1e-8),
                })
            }
            [a, b] if a.distinct_from(b) => match (a.line(), b.line()) {
                (Some(a_line), Some(b_line)) => {
                    line_angle(a_line, b_line).map(|_| Self::Lines(a, b))
                }
                (Some(_), None) => Some(Self::Perpendicular { point: b, line: a }),
                (None, Some(_)) => Some(Self::Perpendicular { point: a, line: b }),
                (None, None) => (drawings::model_point_distance(a.point()?, b.point()?) > 1e-8)
                    .then_some(Self::Distance(a, b)),
            },
            [a, b, c] if c.distinct_from(a) && c.distinct_from(b) => {
                match (Self::from_picks(&[a, b], diameter)?, c.line()) {
                    (Self::Distance(_, _), None) => point_angle(a.point()?, b.point()?, c.point()?)
                        .map(|_| Self::Points(a, b, c)),
                    (Self::Perpendicular { line, .. }, Some(other)) => {
                        line_angle(line.line()?, other).map(|_| Self::Lines(line, c))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    pub fn value(self) -> Option<(f64, &'static str)> {
        Some(match self {
            Self::Distance(a, b) => (drawings::model_point_distance(a.point()?, b.point()?), "mm"),
            Self::Perpendicular { point, line } => {
                let point = point.point()?;
                let (a, b) = line.line()?;
                let foot = drawings::perpendicular_foot(point, a, b)?;
                (drawings::model_point_distance(point, foot), "mm")
            }
            Self::Radial { circle, diameter } => {
                let AnalyticGeometry::CircularArc { radius_mm, .. } = circle.geometry else {
                    return None;
                };
                (if diameter { 2. * radius_mm } else { radius_mm }, "mm")
            }
            Self::Lines(a, b) => (line_angle(a.line()?, b.line()?)?, "°"),
            Self::Points(a, vertex, b) => {
                (point_angle(a.point()?, vertex.point()?, b.point()?)?, "°")
            }
        })
    }

    pub fn placement(
        self,
        page: &Page,
        view: Option<&DrawingView>,
        pointer: [f64; 2],
        callout: bool,
    ) -> Option<(AnnotationKind, AnnotationGraphic)> {
        let p = |world| paper_point(view, world);
        match self {
            Self::Distance(a, b) => {
                let (first, last) = (a.point()?, b.point()?);
                let source = if view.is_some() {
                    if matches!(a.geometry, AnalyticGeometry::Point { .. })
                        && matches!(b.geometry, AnalyticGeometry::Point { .. })
                    {
                        Some(DimensionMeasure::Linear {
                            a: a.reference.clone()?,
                            b: b.reference.clone()?,
                            direction: LinearDirection::TrueLength,
                        })
                    } else {
                        Some(DimensionMeasure::PointDistance {
                            a: a.dimension_point()?,
                            b: b.dimension_point()?,
                        })
                    }
                } else {
                    None
                };
                linear(page, view, [first, last], source, pointer)
            }
            Self::Perpendicular { point, line } => {
                let (a, b) = line.line()?;
                let origin = point.point()?;
                let foot = drawings::perpendicular_foot(origin, a, b)?;
                let measure = view.and_then(|_| {
                    Some(DimensionMeasure::Perpendicular {
                        point: point.dimension_point()?,
                        line: line.reference.clone()?,
                    })
                });
                linear(page, view, [origin, foot], measure, pointer)
            }
            Self::Radial { circle, diameter } => {
                let AnalyticGeometry::CircularArc {
                    frame,
                    radius_mm,
                    start_rad,
                    sweep_rad,
                } = circle.geometry
                else {
                    return None;
                };
                let center_mm = p(frame.origin_mm);
                let parameter = if let Some(view) = view {
                    drawings::circular_parameter_at(view, frame, start_rad, sweep_rad, pointer)?
                } else {
                    angle(center_mm, pointer)
                };
                let rim = drawings::circular_rim(frame, radius_mm, start_rad, sweep_rad, parameter);
                let rim_mm = p(rim);
                let direction = sub2(rim_mm, center_mm);
                let length = length2(direction);
                if length <= 1e-8 {
                    return None;
                }
                let toward = sub2(pointer, rim_mm);
                let offset =
                    ((toward[0] * direction[0] + toward[1] * direction[1]) / length).max(2.);
                if let Some(view) = view {
                    if callout {
                        let hole = circle.hole.as_ref()?;
                        return Some((
                            model(
                                view,
                                DimensionMeasure::HoleCallout {
                                    edge: circle.reference.clone()?,
                                    feature: hole.feature,
                                    parameter_rad: parameter,
                                },
                                offset,
                            ),
                            hole.graphic(view, frame.origin_mm, rim, offset, false),
                        ));
                    }
                    let graphic = drawings::radial_dimension(
                        view,
                        frame.origin_mm,
                        rim,
                        radius_mm,
                        diameter,
                        offset,
                        PRECISION,
                        false,
                    );
                    Some((
                        model(
                            view,
                            DimensionMeasure::RadialAt {
                                edge: circle.reference.clone()?,
                                diameter,
                                parameter_rad: parameter,
                            },
                            offset,
                        ),
                        graphic,
                    ))
                } else {
                    sheet(
                        SheetDimensionMeasure::Radial {
                            center_mm,
                            rim_mm,
                            diameter,
                        },
                        offset,
                    )
                }
            }
            Self::Lines(a, b) => {
                let (first, second) = (a.line()?, b.line()?);
                let ([a0, a1], [b0, b1]) = ([p(first.0), p(first.1)], [p(second.0), p(second.1)]);
                let vertex = intersection(a0, a1, b0, b1)?;
                let offset = length2(sub2(pointer, vertex));
                if let Some(view) = view {
                    let graphic = drawings::angle_dimension(
                        view,
                        first,
                        second,
                        line_angle(first, second)?,
                        offset,
                        PRECISION,
                        false,
                    );
                    Some((
                        model(
                            view,
                            DimensionMeasure::Angle {
                                a: a.reference.clone()?,
                                b: b.reference.clone()?,
                            },
                            offset,
                        ),
                        graphic,
                    ))
                } else {
                    let a = farther(a0, a1, vertex);
                    let other = farther(b0, b1, vertex);
                    let direction = sub2(a, vertex);
                    let dot = direction[0] * (other[0] - vertex[0])
                        + direction[1] * (other[1] - vertex[1]);
                    let b = if dot >= 0. {
                        other
                    } else {
                        [2. * vertex[0] - other[0], 2. * vertex[1] - other[1]]
                    };
                    sheet(
                        SheetDimensionMeasure::Angle {
                            a_mm: a,
                            vertex_mm: vertex,
                            b_mm: b,
                        },
                        offset,
                    )
                }
            }
            Self::Points(a, vertex, b) => {
                let (first, middle, last) = (a.point()?, vertex.point()?, b.point()?);
                let offset = length2(sub2(pointer, p(middle)));
                if let Some(view) = view {
                    let graphic = drawings::three_point_angle_dimension(
                        view, first, middle, last, offset, PRECISION, false,
                    )?;
                    Some((
                        model(
                            view,
                            DimensionMeasure::ThreePointAngle {
                                a: a.dimension_point()?,
                                vertex: vertex.dimension_point()?,
                                b: b.dimension_point()?,
                            },
                            offset,
                        ),
                        graphic,
                    ))
                } else {
                    sheet(
                        SheetDimensionMeasure::Angle {
                            a_mm: p(first),
                            vertex_mm: p(middle),
                            b_mm: p(last),
                        },
                        offset,
                    )
                }
            }
        }
    }
}

pub(super) fn paper_point(view: Option<&DrawingView>, world: [f64; 3]) -> [f64; 2] {
    view.map_or([world[0], world[1]], |view| {
        view.paper_point(drawings::view_coordinates(view, world))
    })
}

fn model(view: &DrawingView, measure: DimensionMeasure, offset_mm: f64) -> AnnotationKind {
    AnnotationKind::Dimension {
        view: view.id,
        measure: Box::new(measure),
        offset_mm,
        precision: PRECISION,
        reference: false,
    }
}

fn sheet(
    measure: SheetDimensionMeasure,
    offset_mm: f64,
) -> Option<(AnnotationKind, AnnotationGraphic)> {
    let graphic = drawings::sheet_geometry_dimension(&measure, offset_mm, PRECISION)?;
    Some((
        AnnotationKind::SheetDimension {
            measure,
            offset_mm,
            precision: PRECISION,
        },
        graphic,
    ))
}

fn linear(
    page: &Page,
    view: Option<&DrawingView>,
    [a, b]: [[f64; 3]; 2],
    measure: Option<DimensionMeasure>,
    pointer: [f64; 2],
) -> Option<(AnnotationKind, AnnotationGraphic)> {
    let (a_mm, b_mm) = (paper_point(view, a), paper_point(view, b));
    let delta = sub2(b_mm, a_mm);
    let relative = sub2(pointer, a_mm);
    let length = length2(delta);
    if length <= 1e-8 {
        return None;
    }
    let offset_mm = (relative[0] * delta[1] - relative[1] * delta[0]) / length;
    if let Some(view) = view {
        let graphic = drawings::linear_dimension(
            view,
            a,
            b,
            LinearDirection::TrueLength,
            offset_mm,
            PRECISION,
            false,
        );
        Some((model(view, measure?, offset_mm), graphic))
    } else {
        let precision = 1;
        Some((
            AnnotationKind::DraftDimension {
                a: a_mm,
                b: b_mm,
                offset_mm,
                precision,
                paper_space: true,
            },
            drawings::sheet_dimension(page, a_mm, b_mm, offset_mm, precision, true),
        ))
    }
}

fn line_angle(a: ([f64; 3], [f64; 3]), b: ([f64; 3], [f64; 3])) -> Option<f64> {
    let line = |(a_mm, b_mm)| Some(AnalyticGeometry::Line { a_mm, b_mm });
    let (ScalarMetric::Radians { value }, _) = analytic_metrics(line(a), line(b)).ok()? else {
        return None;
    };
    (value > 1e-8).then_some(value.to_degrees())
}

fn point_angle(a: [f64; 3], vertex: [f64; 3], b: [f64; 3]) -> Option<f64> {
    vector_angle(
        std::array::from_fn(|i| a[i] - vertex[i]),
        std::array::from_fn(|i| b[i] - vertex[i]),
    )
}

fn vector_angle(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    let lengths =
        drawings::model_point_distance([0.; 3], a) * drawings::model_point_distance([0.; 3], b);
    if lengths <= 1e-12 {
        return None;
    }
    let cosine = a.into_iter().zip(b).map(|(x, y)| x * y).sum::<f64>() / lengths;
    let angle = cosine.clamp(-1., 1.).portable_acos().to_degrees();
    (1e-6..180. - 1e-6).contains(&angle).then_some(angle)
}

fn sub2(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn length2([x, y]: [f64; 2]) -> f64 {
    x.portable_hypot(y)
}

fn angle(origin: [f64; 2], point: [f64; 2]) -> f64 {
    let [x, y] = sub2(point, origin);
    y.portable_atan2(x)
}

fn intersection(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> Option<[f64; 2]> {
    let a = sub2(a1, a0);
    let b = sub2(b1, b0);
    let cross = a[0] * b[1] - a[1] * b[0];
    if cross.abs() <= 1e-9 {
        return None;
    }
    let d = sub2(b0, a0);
    let t = (d[0] * b[1] - d[1] * b[0]) / cross;
    Some([a0[0] + t * a[0], a0[1] + t * a[1]])
}

fn farther(a: [f64; 2], b: [f64; 2], origin: [f64; 2]) -> [f64; 2] {
    if length2(sub2(a, origin)) > length2(sub2(b, origin)) {
        a
    } else {
        b
    }
}

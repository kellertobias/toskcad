//! Attach the block anchor by distance along a chain of solved curves.
//! Sample one local frame per glyph so its quadratic outlines stay exact.
use super::{DocumentError, EntityId, invalid};
use crate::sketch::Geometry;
use multicad_precision::PortableMath as _;
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextPath {
    pub curves: Vec<EntityId>,
    pub along_mm: f64,
    pub offset_mm: f64,
    pub reverse: bool,
}
type Point = [f64; 2];
fn length([x, y]: Point) -> f64 {
    x.portable_hypot(y)
}
fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

impl TextPath {
    pub(super) fn validate(&self) -> Result<(), DocumentError> {
        if self.curves.is_empty()
            || self.curves.len() > 512
            || [self.along_mm, self.offset_mm]
                .iter()
                .any(|d| !d.is_finite() || d.abs() > 1e9)
        {
            return Err(invalid("Select a text path and enter finite distances"));
        }
        Ok(())
    }
    pub fn length_mm(&self, geometry: &[Geometry]) -> Result<f64, DocumentError> {
        Ok(self.resolve(geometry)?.total)
    }
    pub fn frame(&self, geometry: &[Geometry]) -> Result<(Point, Point), DocumentError> {
        let route = self.resolve(geometry)?;
        route.frame(0.)
    }
    pub(super) fn resolve(&self, geometry: &[Geometry]) -> Result<Route<'_>, DocumentError> {
        self.validate()?;
        let curves = self
            .curves
            .iter()
            .map(|id| {
                geometry
                    .iter()
                    .find(|c| c.id() == *id)
                    .cloned()
                    .ok_or_else(|| {
                        invalid("Text path is missing. Pick another path or detach the text.")
                    })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let route = crate::model::resolve_wall_route(&curves).map_err(|_| {
            invalid("Select a single circle or one connected text path without branches")
        })?;
        let pieces = route
            .curves
            .into_iter()
            .map(Piece::new)
            .collect::<Result<Vec<_>, _>>()?;
        let total: f64 = pieces.iter().map(|p| p.length).sum();
        Ok(Route {
            path: self,
            pieces,
            total,
            closed: route.closed,
        })
    }
}
pub(super) struct Route<'a> {
    path: &'a TextPath,
    pieces: Vec<Piece>,
    total: f64,
    closed: bool,
}
impl Route<'_> {
    pub(super) fn check_fit(&self, width: f64, anchor: f64) -> Result<(), DocumentError> {
        if width > self.total + 1e-7
            || (!self.closed
                && (self.path.along_mm - anchor < -1e-7
                    || self.path.along_mm - anchor + width > self.total + 1e-7))
        {
            return Err(invalid(format!(
                "Text does not fit this {:.2} mm path. Change the start distance, anchor or size.",
                self.total
            )));
        }
        Ok(())
    }
    pub(super) fn frame(&self, dx: f64) -> Result<(Point, Point), DocumentError> {
        let mut d = self.path.along_mm + dx;
        if self.path.reverse {
            d = self.total - d;
        }
        if self.closed {
            d = d.rem_euclid(self.total);
        }
        d = d.clamp(0., self.total);
        let mut iter = self.pieces.iter().peekable();
        while let Some(piece) = iter.next() {
            if d < piece.length || iter.peek().is_none() {
                let (p, v) = piece.sample((d / piece.length).clamp(0., 1.))?;
                let norm = length(v);
                if !norm.is_finite() || norm < 1e-12 {
                    return Err(invalid("Text path has no tangent here"));
                }
                let [x, y] = v.map(|a| {
                    if self.path.reverse {
                        -a / norm
                    } else {
                        a / norm
                    }
                });
                let offset = self.path.offset_mm;
                return Ok(([p[0] - offset * y, p[1] + offset * x], [x, y]));
            }
            d -= piece.length;
        }
        Err(invalid("Missing text path"))
    }
}
struct Piece {
    curve: Geometry,
    length: f64,
    start: f64,
    sweep: f64,
    // Cumulative chord distances invert arc length on splines only. The
    // point and tangent are evaluated on the basis, never the display mesh.
    stations: Vec<(f64, f64)>,
}
impl Piece {
    fn new(curve: Geometry) -> Result<Self, DocumentError> {
        let (mut start, mut sweep) = (0., TAU);
        let mut stations = vec![];
        let distance = match &curve {
            Geometry::Line { a, b, .. } => length(sub(*b, *a)),
            Geometry::Circle { radius_mm, .. } => radius_mm * TAU,
            Geometry::Arc {
                a,
                b,
                center,
                clockwise,
                ..
            } => {
                let [x, y] = sub(*a, *center);
                let [u, v] = sub(*b, *center);
                start = y.portable_atan2(x);
                let delta = v.portable_atan2(u) - start;
                sweep = if *clockwise {
                    -(-delta).rem_euclid(TAU)
                } else {
                    delta.rem_euclid(TAU)
                };
                length([x, y]) * sweep.abs()
            }
            Geometry::BSpline { poles, basis, .. } => {
                let mut last = poles[0];
                let mut s = 0.;
                stations.push((s, basis.knots[0]));
                for pair in basis.knots.windows(2) {
                    for i in 1..=16 {
                        let t = if i == 16 {
                            pair[1]
                        } else {
                            pair[0] + (pair[1] - pair[0]) * i as f64 / 16.
                        };
                        let p = basis.evaluate(poles, t)?.point;
                        s += length(sub(p, last));
                        stations.push((s, t));
                        last = p;
                    }
                }
                s
            }
            Geometry::Rectangle { .. } => {
                return Err(invalid("Choose the rectangle's sketch edges"));
            }
        };
        if !distance.is_finite() || distance <= 1e-9 {
            return Err(invalid("Text path contains a zero-length edge"));
        }
        Ok(Self {
            curve,
            length: distance,
            start,
            sweep,
            stations,
        })
    }
    fn sample(&self, t: f64) -> Result<(Point, Point), DocumentError> {
        match &self.curve {
            Geometry::Line { a, b, .. } => {
                let v = sub(*b, *a);
                Ok(([a[0] + v[0] * t, a[1] + v[1] * t], v))
            }
            Geometry::Circle { center, .. } | Geometry::Arc { center, .. } => {
                let (s, c) = (self.start + t * self.sweep).portable_sin_cos();
                let radius = self.length / self.sweep.abs();
                Ok((
                    [center[0] + radius * c, center[1] + radius * s],
                    [-s * self.sweep, c * self.sweep],
                ))
            }
            Geometry::BSpline { poles, basis, .. } => {
                let d = t * self.length;
                let i = self
                    .stations
                    .partition_point(|(s, _)| *s < d)
                    .clamp(1, self.stations.len() - 1);
                let (a, u) = self.stations[i - 1];
                let (b, v) = self.stations[i];
                let param = if b <= a {
                    u
                } else {
                    (u + (v - u) * (d - a) / (b - a)).clamp(u, v)
                };
                let sample = basis.evaluate(poles, param)?;
                Ok((sample.point, sample.derivative))
            }
            Geometry::Rectangle { .. } => unreachable!(),
        }
    }
}

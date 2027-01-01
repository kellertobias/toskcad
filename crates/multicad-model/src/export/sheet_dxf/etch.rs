//! Face-specific marking files preserve the exact authored curves, with
//! registration geometry kept separate from the artwork.
use super::{DevelopedPattern, EtchSide, ExactCurve, LengthUnit, Writer, finish, header, vertices};
use multicad_core::{
    manufacturing::{PlanarEdge, PlanarLoop},
    model::CutoutFace,
    sketch_regions::{AnalyticQueries, PointLocation, RegionQueries},
};
use multicad_precision::PortableMath as _;

pub(super) fn layer(side: EtchSide) -> &'static str {
    match side {
        EtchSide::Front => "ETCH_FRONT",
        EtchSide::Back => "ETCH_BACK",
    }
}

pub(super) fn write_curve(
    w: &mut Writer,
    layer: &str,
    curve: &ExactCurve,
    scale: f64,
    flip: Option<f64>,
) {
    let point = |w: &mut Writer, code: u16, p: [f64; 2]| {
        w.pair(code, flip.map_or(p[0], |sum| sum - p[0]) * scale);
        w.pair(code + 10, p[1] * scale);
        w.pair(code + 20, 0);
    };
    match *curve {
        ExactCurve::Line { a, b } => {
            w.entity("LINE", layer, "AcDbLine");
            point(w, 10, a);
            point(w, 11, b);
        }
        ExactCurve::Circle { center, radius_mm } => {
            w.entity("CIRCLE", layer, "AcDbCircle");
            point(w, 10, center);
            w.pair(40, radius_mm * scale);
        }
        ExactCurve::Arc {
            a,
            b,
            center,
            clockwise,
        } => {
            w.entity("ARC", layer, "AcDbCircle");
            point(w, 10, center);
            w.pair(
                40,
                (a[0] - center[0]).portable_hypot(a[1] - center[1]) * scale,
            );
            w.pair(100, "AcDbArc");
            let angle = |p: [f64; 2]| {
                let dx = p[0] - center[0];
                (p[1] - center[1])
                    .portable_atan2(if flip.is_some() { -dx } else { dx })
                    .to_degrees()
                    .rem_euclid(360.)
            };
            let (start, end) = if clockwise ^ flip.is_some() {
                (b, a)
            } else {
                (a, b)
            };
            w.pair(50, angle(start));
            w.pair(51, angle(end));
        }
        ExactCurve::BSpline {
            ref poles,
            ref basis,
        } => {
            w.entity("SPLINE", layer, "AcDbSpline");
            w.pair(210, 0);
            w.pair(220, 0);
            w.pair(230, 1);
            let rational = if basis.weights.is_some() { 4 } else { 0 };
            w.pair(70, 8 | rational | i32::from(poles.first() == poles.last()));
            w.pair(71, basis.degree);
            w.pair(72, basis.multiplicities.iter().sum::<u32>());
            w.pair(73, poles.len());
            w.pair(74, 0);
            for (k, n) in basis.knots.iter().zip(&basis.multiplicities) {
                for _ in 0..*n {
                    w.pair(40, k);
                }
            }
            if let Some(weights) = &basis.weights {
                for weight in weights {
                    w.pair(41, weight);
                }
            }
            for p in poles {
                point(w, 10, *p);
            }
        }
    }
}

fn contour(pattern: &DevelopedPattern, face: CutoutFace) -> Result<PlanarLoop, String> {
    match face {
        CutoutFace::Base => Ok(pattern.chart.base.clone()),
        CutoutFace::Flange { index } => {
            let q = pattern
                .chart
                .legs
                .iter()
                .find(|f| f.index == index)
                .ok_or("Etched flange is missing")?
                .quad;
            Ok(PlanarLoop {
                outer: true,
                edges: (0..4)
                    .map(|i| PlanarEdge::Line {
                        a: q[i],
                        b: q[(i + 1) % 4],
                    })
                    .collect(),
            })
        }
    }
}

pub type EtchFile = (CutoutFace, EtchSide, Vec<u8>);

/// One 1:1 file for each marked planar face and side, looking at that face
/// from outside. Mirror the registration contours and artwork together.
pub fn encode_etch_faces(pattern: &DevelopedPattern) -> Result<Vec<EtchFile>, String> {
    let mut files = Vec::new();
    for stroke in &pattern.etchings {
        let (face, side) = (stroke.face, stroke.side);
        if files.iter().any(|(f, s, _)| (*f, *s) == (face, side)) {
            continue;
        }
        let outline = contour(pattern, face)?;
        let boundary = crate::sheet_metal::etch_boundary(&outline, pattern.feature);
        let flip = stroke.reflected.then(|| {
            let (lo, hi) = outline
                .edges
                .iter()
                .map(PlanarEdge::bounds)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), b| {
                    (lo.min(b[0][0]), hi.max(b[1][0]))
                });
            lo + hi
        });
        let mut w = header(LengthUnit::Millimeter, &["REFERENCE", layer(side)]);
        let reference = |w: &mut Writer, wire: &PlanarLoop| {
            let points = vertices(wire);
            w.entity("LWPOLYLINE", "REFERENCE", "AcDbPolyline");
            w.pair(90, points.len());
            w.pair(70, 1);
            for v in points {
                w.pair(10, flip.map_or(v.p[0], |sum| sum - v.p[0]));
                w.pair(20, v.p[1]);
                w.pair(42, if flip.is_some() { -v.bulge } else { v.bulge });
            }
        };
        reference(&mut w, &outline);
        for wire in pattern.cut.loops.iter().filter(|l| !l.outer) {
            let point = wire.edges.first().ok_or("Empty sheet opening")?.ends().0;
            if AnalyticQueries
                .classify_boundary(&boundary, point, 1e-7)
                .map_err(|e| e.message)?
                == PointLocation::Inside
            {
                reference(&mut w, wire);
            }
        }
        for mark in pattern
            .etchings
            .iter()
            .filter(|s| s.face == face && s.side == side)
        {
            write_curve(&mut w, layer(side), &mark.flat_curve, 1., flip);
        }
        files.push((face, side, finish(w)?));
    }
    Ok(files)
}

//! Bounded cubic approximation of a spline's normal offset. Bernstein
//! bounds certify the position over the whole span, including between the
//! endpoints used to fit each cubic.
use super::*;

// Reserve half of the 0.01 mm wall-offset allowance for numeric conditioning
// and final conversion into the model frame.
const OFFSET_PROOF_MM: f64 = 0.005;
const MAX_PATCHES: usize = 85;
const MAX_DEPTH: u8 = 10;

type Cubic = [Point; 4];

pub(super) fn offset(
    path: &PathGeometry<'_>,
    poles: &[Point],
    basis: &SplineBasis,
    distance: f64,
) -> Result<ExactCurve, ModelError> {
    basis.validate(poles.len()).map_err(|e| path.fail(e))?;
    let mut patches = vec![];
    for interval in basis.knots.windows(2) {
        let [a, b] = [interval[0], interval[1]];
        let (poles, local) = basis.segment(poles, a, b).map_err(|e| path.fail(e))?;
        let weights = local.weights.unwrap_or_else(|| vec![1.; poles.len()]);
        let coordinate = poles[0];
        let weight_scale = weights.iter().copied().fold(0., f64::max);
        let controls = poles
            .iter()
            .zip(weights)
            .map(|(&pole, weight)| {
                let [x, y] = sub(pole, coordinate);
                let w = weight / weight_scale;
                [x * w, y * w, w]
            })
            .collect::<Vec<_>>();
        subdivide(
            path,
            &controls,
            [a, b],
            coordinate,
            distance,
            0,
            &mut patches,
        )?;
    }
    let Some((first, from, _)) = patches.first() else {
        return Err(path.fail("A wall spline needs at least one usable span"));
    };
    let mut output = vec![first[0]];
    let mut knots = vec![*from];
    for (patch, _, to) in patches {
        if norm(sub(*output.last().expect("preceding control"), patch[0]))
            > path.policy.linear_tolerance_mm
        {
            return Err(
                path.fail("Spline offset has a sharp internal knot; split the route at that knot")
            );
        }
        output.extend_from_slice(&patch[1..]);
        knots.push(to);
    }
    let mut multiplicities = vec![3; knots.len()];
    multiplicities[0] = 4;
    *multiplicities.last_mut().expect("last clamped knot") = 4;
    let basis = SplineBasis {
        degree: 3,
        knots,
        multiplicities,
        weights: None,
    };
    basis.validate(output.len()).map_err(|e| path.fail(e))?;
    Ok(ExactCurve::BSpline {
        poles: output,
        basis,
    })
}

fn subdivide(
    path: &PathGeometry<'_>,
    poles: &[[f64; 3]],
    range: [f64; 2],
    origin: Point,
    distance: f64,
    depth: u8,
    patches: &mut Vec<(Cubic, f64, f64)>,
) -> Result<(), ModelError> {
    path.control.step().map_err(|e| path.fail(e))?;
    let failure = || {
        path.fail("Cannot certify this spline wall offset within 0.01 mm; use a larger bend, fewer sharp spline knots, or a thinner wall")
    };
    if patches.len() >= MAX_PATCHES {
        return Err(failure());
    }
    if let Some(cubic) = checked_patch(poles, distance) {
        patches.push((cubic.map(|p| add(origin, p)), range[0], range[1]));
        return Ok(());
    }
    if depth == MAX_DEPTH {
        return Err(failure());
    }
    let [first, second] = split_half(poles);
    let mid = range[0].midpoint(range[1]);
    subdivide(
        path,
        &first,
        [range[0], mid],
        origin,
        distance,
        depth + 1,
        patches,
    )?;
    subdivide(
        path,
        &second,
        [mid, range[1]],
        origin,
        distance,
        depth + 1,
        patches,
    )
}

fn split_half(controls: &[[f64; 3]]) -> [Vec<[f64; 3]>; 2] {
    let mut a = Vec::with_capacity(controls.len());
    let mut b = Vec::with_capacity(controls.len());
    let mut row = controls.to_vec();
    while !row.is_empty() {
        a.push(row[0]);
        b.push(*row.last().expect("nonempty control row"));
        for i in 0..row.len() - 1 {
            row[i] = std::array::from_fn(|j| row[i][j].midpoint(row[i + 1][j]));
        }
        row.pop();
    }
    b.reverse();
    [a, b]
}

fn checked_patch(poles: &[[f64; 3]], d: f64) -> Option<Cubic> {
    let polynomials: [_; 3] = std::array::from_fn(|i| Poly(poles.iter().map(|p| p[i]).collect()));
    let [x, y, w] = &polynomials;
    let w_min = w.lower();
    if w_min <= w.upper() * 1e-5 {
        return None;
    }
    // Derivative of (x/w,y/w) is D / w². D can be used without the
    // denominator when normalizing the tangent.
    let wd = w.derivative();
    let dx = x.derivative().product(w).difference(&x.product(&wd));
    let dy = y.derivative().product(w).difference(&y.product(&wd));
    let acceleration = [dx.derivative(), dy.derivative()];
    let tangent = |at_end| [dx.endpoint(at_end), dy.endpoint(at_end)];
    let norm_squared = dx.product(&dx).sum(&dy.product(&dy));
    let speed_squared = norm_squared.lower();
    if !speed_squared.is_finite() || speed_squared <= 1e-15 {
        return None;
    }
    let speed = speed_squared.sqrt();
    let weight_squared = w.product(w);
    if d != 0. {
        // k = w² cross(D,D') / |D|³. A regular constant offset has
        // derivative (1 - d*k) times the source derivative.
        let signed_curvature = dx
            .product(&acceleration[1])
            .difference(&dy.product(&acceleration[0]));
        let toward_offset = signed_curvature.product(&weight_squared).scale(d).upper();
        if toward_offset >= speed_squared * speed {
            return None;
        }
    }
    let endpoint = |at_end| {
        let p = [x.endpoint(at_end), y.endpoint(at_end)];
        let m = w.endpoint(at_end);
        let velocity = tangent(at_end);
        let speed = norm(velocity);
        let unit = mul(velocity, 1. / speed);
        let dd = acceleration.each_ref().map(|p| p.endpoint(at_end));
        let unit_d = mul(sub(dd, mul(unit, dot(unit, dd))), 1. / speed);
        (
            add(mul(p, 1. / m), mul(left(unit), d)),
            add(mul(velocity, 1. / m.powi(2)), mul(left(unit_d), d)),
        )
    };
    let (a, da) = endpoint(false);
    let (b, db) = endpoint(true);
    let patch = [a, add(a, mul(da, 1. / 3.)), sub(b, mul(db, 1. / 3.)), b];
    let [rx, ry]: [Poly; 2] = std::array::from_fn(|i| {
        Poly(patch.iter().map(|p| p[i]).collect())
            .product(w)
            .difference([x, y][i])
    });
    if d == 0. {
        let bound = rx.absolute_bound().portable_hypot(ry.absolute_bound()) / w_min;
        return (bound < OFFSET_PROOF_MM).then_some(patch);
    }
    // R = w*(patch - source). The exact offset displacement is normal to D
    // and has length |d|. A strictly signed normal dot product selects the
    // intended side. The two remaining polynomials bound tangential and
    // radial error independently throughout the span.
    let signed_normal = ry
        .product(&dx)
        .difference(&rx.product(&dy))
        .scale(d.signum());
    if signed_normal.lower() <= 0. {
        return None;
    }
    let tangential = rx.product(&dx).sum(&ry.product(&dy)).absolute_bound() / (w_min * speed);
    let residual = rx
        .product(&rx)
        .sum(&ry.product(&ry))
        .difference(&weight_squared.scale(d.powi(2)));
    let radial = residual.absolute_bound() / (w_min.powi(2) * d.abs());
    (2. * tangential + radial < OFFSET_PROOF_MM).then_some(patch)
}

/// One Bernstein polynomial on [0,1]. Its coefficient hull is a value enclosure.
struct Poly(Vec<f64>);

impl Poly {
    fn endpoint(&self, end: bool) -> f64 {
        self.0[if end { self.0.len() - 1 } else { 0 }]
    }

    fn derivative(&self) -> Self {
        let degree = (self.0.len() - 1) as f64;
        if degree == 0. {
            return Self(vec![0.]);
        }
        Self(self.0.windows(2).map(|v| degree * (v[1] - v[0])).collect())
    }

    fn scale(&self, factor: f64) -> Self {
        Self(self.0.iter().map(|x| x * factor).collect())
    }

    fn product(&self, rhs: &Self) -> Self {
        let n = self.0.len() - 1;
        let m = rhs.0.len() - 1;
        let [cn, cm, denominator] = [n, m, n + m].map(binomial_row);
        let mut result = vec![0.; n + m + 1];
        for (i, &a) in self.0.iter().enumerate() {
            for (j, &b) in rhs.0.iter().enumerate() {
                let weight = cn[i] * cm[j] / denominator[i + j];
                result[i + j] = (weight * a).mul_add(b, result[i + j]);
            }
        }
        Self(result)
    }

    fn combine(&self, rhs: &Self, sign: f64) -> Self {
        let count = self.0.len().max(rhs.0.len());
        let expand = |p: &Self| p.product(&Self(vec![1.; count - p.0.len() + 1]));
        let [a, b] = [expand(self), expand(rhs)];
        Self(
            a.0.into_iter()
                .zip(b.0)
                .map(|(a, b)| sign.mul_add(b, a))
                .collect(),
        )
    }

    fn sum(&self, rhs: &Self) -> Self {
        self.combine(rhs, 1.)
    }
    fn difference(&self, rhs: &Self) -> Self {
        self.combine(rhs, -1.)
    }

    fn bounds(&self) -> [f64; 2] {
        let low = self.0.iter().copied().fold(f64::INFINITY, f64::min);
        let high = self.0.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let slack = low.abs().max(high.abs()) * 1e-10;
        [low - slack, high + slack]
    }
    fn lower(&self) -> f64 {
        self.bounds()[0]
    }
    fn upper(&self) -> f64 {
        self.bounds()[1]
    }
    fn absolute_bound(&self) -> f64 {
        self.lower().abs().max(self.upper().abs())
    }
}

fn binomial_row(n: usize) -> Vec<f64> {
    let mut row = Vec::with_capacity(n + 1);
    row.push(1.);
    for i in 0..n {
        row.push(row[i] * (n - i) as f64 / (i + 1) as f64);
    }
    row
}

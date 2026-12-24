//! Clipping of exact paths to the retained region and their arrangement in
//! the paper plane. Chords only locate events; every event parameter is then
//! refined on the exact path.
use super::*;
use multicad_precision::PortableMath as _;
use multicad_rust_kernel::curved_projection::Ellipse;
use std::collections::HashSet;

mod spatial;
pub(in crate::drawing) use spatial::Index;

/// A clipped range of a candidate path with its certified chords.
pub(in crate::drawing) struct Strand {
    pub member: usize,
    pub path: Arc<dyn Path>,
    pub ts: Vec<f64>,
    pub pts: Vec<P3>,
    /// Index of the plane limit the whole strand lies on.
    pub plane: Option<usize>,
}

/// One limit of the retained region: retained where `value <= 0`.
pub(in crate::drawing) struct Limit {
    pub value: Box<dyn Fn(P3) -> f64>,
    /// Unit normal into the retained side for a plane limit.
    pub inward: Option<P3>,
    /// Center and radius of a circular paper limit. A chord can pass through
    /// such a convex region between two outside ends.
    pub disc: Option<(P2, f64, Option<DetailCrop>)>,
}

fn paper(p: P3) -> P2 {
    [p[0], p[1]]
}

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub(in crate::drawing) fn distance(a: P2, b: P2) -> f64 {
    (a[0] - b[0]).portable_hypot(a[1] - b[1])
}

/// Whether two published ellipses are the same paper conic.
pub(in crate::drawing) fn same_conic(a: Ellipse, b: Ellipse, eps: f64) -> bool {
    distance(a.center, b.center) <= eps
        && (a.major - b.major).abs() <= eps
        && (a.minor - b.minor).abs() <= eps
        && ((a.major - a.minor).abs() <= eps || cross(a.u, b.u).abs() * a.major <= eps)
}

fn segment_distance(p: P2, a: P2, b: P2) -> f64 {
    let d = sub(b, a);
    let along = (dot(sub(p, a), d) / dot(d, d).max(1e-300)).clamp(0., 1.);
    distance(p, [a[0] + along * d[0], a[1] + along * d[1]])
}

/// Bisect the exact path for the zero of a limit between two parameters.
fn root(path: &dyn Path, value: &dyn Fn(P3) -> f64, mut a: f64, mut b: f64) -> f64 {
    let inside = value(path.point(a)) <= 0.;
    for _ in 0..80 {
        let mid = 0.5 * (a + b);
        if mid == a || mid == b {
            break;
        }
        if (value(path.point(mid)) <= 0.) == inside {
            a = mid;
        } else {
            b = mid;
        }
    }
    0.5 * (a + b)
}

/// Certified chord parameters of a path; a path that certifies none
/// refuses the drawing.
pub(in crate::drawing) fn flattened(
    path: &dyn Path,
    tolerance: f64,
) -> Result<Vec<f64>, GeometryError> {
    let ts = path.flatten(tolerance);
    if ts.is_empty() {
        return Err(err(
            GeometryErrorKind::Limit,
            "Rust scene curve cannot be certified within its chord tolerance",
        ));
    }
    Ok(ts)
}

/// A clipped run of parameters and points, with the plane limit it lies on.
pub(in crate::drawing) type Run = (Vec<f64>, Vec<P3>, Option<usize>);

/// The parts of a path inside every limit, as runs of parameters and points.
pub(in crate::drawing) fn clip(
    path: &Arc<dyn Path>,
    limits: &[&Limit],
    tolerance: f64,
    eps: f64,
) -> Result<Vec<Run>, GeometryError> {
    let ts = flattened(path.as_ref(), tolerance)?;
    let pts: Vec<P3> = ts.iter().map(|&t| path.point(t)).collect();
    let mut runs = vec![(ts, pts)];
    for limit in limits {
        let mut next = Vec::new();
        for (mut ts, mut pts) in runs {
            if let Some((center, radius, crop)) = limit.disc {
                let coordinates = |p| crop.map_or_else(|| paper(p), |c| c.local(p));
                let mut i = 0;
                while i + 1 < ts.len() {
                    let [a, b] = [coordinates(pts[i]), coordinates(pts[i + 1])];
                    let direction = sub(b, a);
                    let length = dot(direction, direction);
                    let station = dot(sub(center, a), direction) / length;
                    if distance(a, center) > radius
                        && distance(b, center) > radius
                        && station > 0.
                        && station < 1.
                        && cross(sub(center, a), direction).abs() / length.sqrt() < radius - eps
                    {
                        let t = ts[i] + (ts[i + 1] - ts[i]) * station;
                        ts.insert(i + 1, t);
                        pts.insert(i + 1, path.point(t));
                        i += 1;
                    }
                    i += 1;
                }
            }
            // A curve can leave and re-enter a limit between two certified
            // stops. The exact path strays from its chord by at most the
            // flattening tolerance, so only chords ending that close to the
            // limit can hide such an excursion; its turning point, located on
            // the exact path, then separates the two crossings.
            let mut i = 0;
            while i + 1 < ts.len() {
                let [g0, g1] = [(limit.value)(pts[i]), (limit.value)(pts[i + 1])];
                if (g0 <= eps) == (g1 <= eps) && g0.abs().min(g1.abs()) <= tolerance + eps {
                    let value = |t: f64| (limit.value)(path.point(t));
                    let [a, b] = [ts[i], ts[i + 1]];
                    // Golden-section search for the extremum away from the ends' side.
                    let sign = if g0 <= eps { -1. } else { 1. };
                    let ratio = 0.618_033_988_749_894_9;
                    let [mut lo, mut hi] = [a, b];
                    let mut x1 = hi - ratio * (hi - lo);
                    let mut x2 = lo + ratio * (hi - lo);
                    let [mut f1, mut f2] = [sign * value(x1), sign * value(x2)];
                    for _ in 0..48 {
                        if f1 < f2 {
                            hi = x2;
                            x2 = x1;
                            f2 = f1;
                            x1 = hi - ratio * (hi - lo);
                            f1 = sign * value(x1);
                        } else {
                            lo = x1;
                            x1 = x2;
                            f1 = f2;
                            x2 = lo + ratio * (hi - lo);
                            f2 = sign * value(x2);
                        }
                    }
                    let t = 0.5 * (lo + hi);
                    let point = path.point(t);
                    if ((limit.value)(point) <= eps) != (g0 <= eps) && t > a && t < b {
                        ts.insert(i + 1, t);
                        pts.insert(i + 1, point);
                        i += 1;
                    }
                }
                i += 1;
            }
            let values: Vec<f64> = pts.iter().map(|&p| (limit.value)(p)).collect();
            let mut run: (Vec<f64>, Vec<P3>) = Default::default();
            for i in 0..ts.len() {
                let inside = values[i] <= eps;
                if inside {
                    run.0.push(ts[i]);
                    run.1.push(pts[i]);
                }
                if i + 1 == ts.len() {
                    break;
                }
                let ahead = values[i + 1] <= eps;
                if inside != ahead {
                    // A vertex within the band is itself the crossing.
                    let (near, far) = if inside { (i, i + 1) } else { (i + 1, i) };
                    if values[near] < 0. {
                        let t = root(path.as_ref(), &limit.value, ts[near], ts[far]);
                        run.0.push(t);
                        run.1.push(path.point(t));
                    }
                    if inside {
                        next.push(std::mem::take(&mut run));
                    }
                }
            }
            next.push(run);
        }
        next.retain(|run: &(Vec<f64>, Vec<P3>)| run.0.len() >= 2);
        runs = next;
    }
    Ok(runs
        .into_iter()
        .filter(|(_, pts)| {
            pts.windows(2)
                .map(|pair| {
                    paths::dot3(
                        paths::add(pair[1], paths::scaled(pair[0], -1.)),
                        paths::add(pair[1], paths::scaled(pair[0], -1.)),
                    )
                    .sqrt()
                })
                .sum::<f64>()
                > eps
        })
        .map(|(ts, pts)| {
            let plane = limits.iter().position(|limit| {
                limit.inward.is_some()
                    && pts.iter().all(|&p| (limit.value)(p).abs() <= eps)
                    && ts.windows(2).all(|pair| {
                        (limit.value)(path.point(0.5 * (pair[0] + pair[1]))).abs() <= eps
                    })
            });
            (ts, pts, plane)
        })
        .collect())
}

/// The parameter within chord `index` whose exact paper point has the same
/// position along the chord as `target`.
pub(in crate::drawing) fn locate(strand: &Strand, index: usize, target: P2, eps: f64) -> f64 {
    let [a, b] = [paper(strand.pts[index]), paper(strand.pts[index + 1])];
    let [mut ta, mut tb] = [strand.ts[index], strand.ts[index + 1]];
    let direction = sub(b, a);
    let length = dot(direction, direction);
    if length == 0. {
        return ta;
    }
    let offset = |t: f64| dot(sub(paper(strand.path.point(t)), target), direction) / length.sqrt();
    let guess = ta + (tb - ta) * (dot(sub(target, a), direction) / length).clamp(0., 1.);
    if offset(guess).abs() <= 1e-6 * eps {
        return guess;
    }
    let [mut fa, mut fb] = [offset(ta), offset(tb)];
    if fa * fb > 0. {
        return guess;
    }
    let mut t = guess;
    for _ in 0..100 {
        let f = offset(t);
        if f.abs() <= 1e-6 * eps {
            break;
        }
        if (f < 0.) == (fa < 0.) {
            ta = t;
            fa = f;
            fb *= 0.5;
        } else {
            tb = t;
            fb = f;
            fa *= 0.5;
        }
        let next = ta + (tb - ta) * fa / (fa - fb);
        t = if next.is_finite() && (next - ta) * (next - tb) <= 0. {
            next
        } else {
            0.5 * (ta + tb)
        };
    }
    t
}

/// Newton refinement of a transversal crossing of two exact paths.
fn crossing(a: (&Strand, usize), b: (&Strand, usize), start: [f64; 2], eps: f64) -> [f64; 2] {
    let ranges = [a, b].map(|(strand, i)| [strand.ts[i], strand.ts[i + 1]]);
    let at = |which: usize, t: f64| paper([a.0, b.0][which].path.point(t));
    let mut t = start;
    for _ in 0..8 {
        let residual = sub(at(0, t[0]), at(1, t[1]));
        if residual[0].portable_hypot(residual[1]) <= 1e-6 * eps {
            break;
        }
        let slope = |which: usize| {
            let [lo, hi] = ranges[which];
            let h = 1e-4 * (hi - lo);
            let [p, q] = [at(which, t[which] - h), at(which, t[which] + h)];
            [(q[0] - p[0]) / (2. * h), (q[1] - p[1]) / (2. * h)]
        };
        let [da, db] = [slope(0), slope(1)];
        let det = cross(da, db);
        if det == 0. || !det.is_finite() {
            break;
        }
        // residual + da * dt - db * du = 0
        let dt = -cross(residual, db) / det;
        let du = -cross(residual, da) / det;
        let next = [t[0] + dt, t[1] + du];
        if (0..2).any(|k| !(ranges[k][0]..=ranges[k][1]).contains(&next[k])) {
            break;
        }
        t = next;
    }
    t
}

/// Pairs `[i, j]`, `i < j`, of strands on one paper conic.
pub(in crate::drawing) fn twins(strands: &[Strand], eps: f64) -> Vec<[usize; 2]> {
    // Index the conic itself, not the bounds of its trim: disjoint arcs
    // can still be twins. Both radii matter for concentric profiles.
    let conics: Vec<_> = strands
        .iter()
        .enumerate()
        .filter_map(
            |(i, s)| match s.path.paper([s.ts[0], *s.ts.last().unwrap()]) {
                Some(Curve::Ellipse(ellipse)) => Some((i, ellipse)),
                _ => None,
            },
        )
        .collect();
    let boxes: Vec<_> = conics
        .iter()
        .map(|(_, e)| [[e.center[0], e.center[1], e.major, e.minor]; 2])
        .collect();
    let index = Index::new(&boxes);
    let mut output = Vec::new();
    for (n, &(i, a)) in conics.iter().enumerate() {
        let start = output.len();
        let key = boxes[n][0];
        // Subtract before comparing with eps, as in same_conic. Rounding
        // key +/- eps to a grid can discard pairs exactly at tolerance.
        index.visit(
            |[lo, hi]| (0..4).all(|k| lo[k] - key[k] <= eps && key[k] - hi[k] <= eps),
            |m| {
                let (j, b) = conics[m];
                if j > i && same_conic(a, b, eps) {
                    output.push([i, j]);
                }
            },
        );
        // share() keeps the first near-coincident stop, so the order of
        // matching pairs must be the same as a source-order scan.
        output[start..].sort_unstable();
    }
    output
}

/// The exact parameter of `strand` whose paper point is within `eps` of
/// `target`, located on the chord nearest to it.
fn on_strand(strand: &Strand, target: P2, eps: f64) -> Option<f64> {
    let (chord, _) = strand
        .pts
        .windows(2)
        .enumerate()
        .map(|(k, pair)| (k, segment_distance(target, paper(pair[0]), paper(pair[1]))))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let t = locate(strand, chord, target, eps);
    (distance(paper(strand.path.point(t)), target) <= eps).then_some(t)
}

/// Stops of every strand at the events of the strands on its paper conic.
/// Coincident arcs then split at the same paper points, wherever an event
/// came from: a crossing, a junction, or a passage through another member
/// that only one of them makes. Each list stays ascending with its ends.
pub(in crate::drawing) fn share(
    strands: &[Strand],
    stops: &mut [Vec<(f64, P3)>],
    pairs: &[[usize; 2]],
    flat: f64,
    eps: f64,
) {
    if pairs.is_empty() {
        return;
    }
    let mut neighbours = vec![Vec::new(); strands.len()];
    for &[i, j] in pairs {
        neighbours[i].push(j);
        neighbours[j].push(i);
    }
    let mut extra = vec![Vec::new(); strands.len()];
    for (on, others) in neighbours.into_iter().enumerate() {
        if others.is_empty() {
            continue;
        }
        let strand = &strands[on];
        // A stop on the exact conic has a chord within the certified
        // flattening error. Index each arc once, even when many rims
        // coincide. Keep the first chord in case of equal distances.
        let reach = flat + 2. * eps;
        let boxes: Vec<_> = strand
            .pts
            .windows(2)
            .map(|p| {
                [
                    [0, 1].map(|d| p[0][d].min(p[1][d]) - reach),
                    [0, 1].map(|d| p[0][d].max(p[1][d]) + reach),
                ]
            })
            .collect();
        let index = Index::new(&boxes);
        for other in others {
            for &(_, point) in &stops[other] {
                let target = paper(point);
                let mut best = (f64::INFINITY, usize::MAX);
                index.visit(
                    |[lo, hi]| (0..2).all(|d| lo[d] <= target[d] && hi[d] >= target[d]),
                    |k| {
                        let d = segment_distance(
                            target,
                            paper(strand.pts[k]),
                            paper(strand.pts[k + 1]),
                        );
                        if (d, k) < best {
                            best = (d, k);
                        }
                    },
                );
                if best.1 == usize::MAX {
                    continue;
                }
                let t = locate(strand, best.1, target, eps);
                if t > strand.ts[0]
                    && t < *strand.ts.last().unwrap()
                    && distance(paper(strand.path.point(t)), target) <= eps
                {
                    extra[on].push(t);
                }
            }
        }
    }
    for ((strand, stops), extra) in strands.iter().zip(stops.iter_mut()).zip(extra) {
        for t in extra {
            let point = strand.path.point(t);
            let at = stops.partition_point(|stop| stop.0 < t);
            // A stop already at the same point keeps its parameter.
            let near = |stop: &(f64, P3)| {
                distance(paper(stop.1), paper(point)).max((stop.1[2] - point[2]).abs()) <= eps
            };
            if !(at > 0 && near(&stops[at - 1]) || at < stops.len() && near(&stops[at])) {
                stops.insert(at, (t, point));
            }
        }
    }
}

/// An edge-on arc can need thousands of chords in depth while projecting
/// to just one line. Its interior samples are not paper intersections.
/// Retain the exact path for parameter refinement and restore the samples
/// before checking penetration in 3D.
pub(super) fn paper_lines(strands: &mut [Strand], eps: f64) -> Vec<(usize, Strand)> {
    let mut originals = Vec::new();
    for (index, s) in strands.iter_mut().enumerate() {
        if s.pts.len() <= 2 {
            continue;
        }
        let last = s.pts.len() - 1;
        let range = [s.ts[0], s.ts[last]];
        if !matches!(s.path.paper(range), Some(Curve::Line(_))) {
            continue;
        }
        let [a, b] = [paper(s.pts[0]), paper(s.pts[last])];
        let d = sub(b, a);
        let length = dot(d, d).sqrt();
        let mut previous = 0.;
        if length <= eps
            || !s.pts.iter().all(|&point| {
                let p = sub(paper(point), a);
                let along = dot(p, d);
                let ordered = along >= previous;
                previous = along;
                ordered && cross(d, p).abs() <= eps * length
            })
        {
            continue;
        }
        let line = Strand {
            member: s.member,
            path: s.path.clone(),
            ts: range.to_vec(),
            pts: vec![s.pts[0], s.pts[last]],
            plane: s.plane,
        };
        originals.push((index, std::mem::replace(s, line)));
    }
    originals
}

/// Parameters at which every strand must be split so that two pieces either
/// coincide in the paper or meet only at their ends. Each list is ascending
/// and includes both strand ends, with the exact point of every stop.
pub(in crate::drawing) fn arrange(
    strands: &[Strand],
    pairs: &[[usize; 2]],
    eps: f64,
) -> Vec<Vec<(f64, P3)>> {
    let mut splits: Vec<Vec<f64>> = strands
        .iter()
        .map(|s| vec![s.ts[0], *s.ts.last().unwrap()])
        .collect();
    // Strands on one paper conic coincide along whole arcs, whatever their
    // parametrisations. Their chords would cross at spurious points, so they
    // are split at each other's ends instead and compared as arcs.
    for &[i, j] in pairs {
        for [on, other] in [[i, j], [j, i]] {
            for end in [strands[other].pts[0], *strands[other].pts.last().unwrap()] {
                if let Some(t) = on_strand(&strands[on], paper(end), eps) {
                    splits[on].push(t);
                }
            }
        }
    }
    split_chords(strands, pairs, eps, &mut splits);
    strands
        .iter()
        .zip(splits)
        .map(|(strand, mut stops)| {
            stops.sort_by(f64::total_cmp);
            let mut output: Vec<(f64, P3)> = Vec::with_capacity(stops.len());
            for t in stops {
                let point = strand.path.point(t);
                // Stops closer than the tolerance are one event.
                if output.last().is_none_or(|(_, previous)| {
                    distance(paper(*previous), paper(point)).max((point[2] - previous[2]).abs())
                        > eps
                }) {
                    output.push((t, point));
                }
            }
            let end = (*strand.ts.last().unwrap(), *strand.pts.last().unwrap());
            if output.len() > 1 {
                output.pop();
            }
            output.push(end);
            output
        })
        .collect()
}

/// Release the chord index before allocating final stop lists.
fn split_chords(strands: &[Strand], pairs: &[[usize; 2]], eps: f64, splits: &mut [Vec<f64>]) {
    let twins: HashSet<_> = pairs.iter().copied().collect();
    let count = strands.iter().map(|s| s.pts.len() - 1).sum();
    let mut chords = Vec::with_capacity(count);
    let mut boxes = Vec::with_capacity(count);
    for (s, strand) in strands.iter().enumerate() {
        for (i, pair) in strand.pts.windows(2).enumerate() {
            chords.push((s, i));
            boxes.push([
                [0, 1].map(|k| pair[0][k].min(pair[1][k])),
                [0, 1].map(|k| pair[0][k].max(pair[1][k])),
            ]);
        }
    }
    // One entry per chord, even for long diagonals and dense clusters.
    // Use meet's exact inclusive separation test. Keep its argument order;
    // split parameters are sorted below, so traversal order cannot affect them.
    let index = Index::new(&boxes);
    for (first, &[lo, hi]) in boxes.iter().enumerate() {
        index.visit(
            |[other_lo, other_hi]| {
                (0..2).all(|k| hi[k] + eps >= other_lo[k] && other_hi[k] + eps >= lo[k])
            },
            |second| {
                if second <= first {
                    return;
                }
                let (ca, cb) = (chords[first], chords[second]);
                if ca.0 != cb.0 && !twins.contains(&[ca.0, cb.0]) {
                    meet(strands, ca, cb, eps, splits);
                }
            },
        );
    }
}

/// Extra stops where an end of one strand lies on the exact path of another
/// strand, though off its chords by up to `reach`: a contour ending on an
/// edge is tangent to it on paper, so neither a chord crossing nor an end
/// within `eps` of a chord finds that junction, where visibility changes.
/// Each stop is the exact parameter whose paper point is within `eps` of the
/// end; interior stops only.
pub(in crate::drawing) fn junctions(strands: &[Strand], reach: f64, eps: f64) -> Vec<Vec<f64>> {
    // Index just the two endpoints per path. Querying the chords avoids
    // scanning every sample of a large arc for every point inside its box.
    let endpoints: Vec<_> = strands
        .iter()
        .flat_map(|strand| [strand.pts[0], *strand.pts.last().unwrap()].map(|p| [paper(p); 2]))
        .collect();
    let index = Index::new(&endpoints);
    let mut output = Vec::with_capacity(strands.len());
    let mut hits = Vec::new();
    for (i, strand) in strands.iter().enumerate() {
        let [first, last] = [strand.ts[0], *strand.ts.last().unwrap()];
        for (k, pair) in strand.pts.windows(2).enumerate() {
            let [a, b] = [paper(pair[0]), paper(pair[1])];
            index.visit(
                |[lo, hi]| {
                    (0..2)
                        .all(|d| hi[d] >= a[d].min(b[d]) - reach && lo[d] <= a[d].max(b[d]) + reach)
                },
                |end| {
                    let target = endpoints[end][0];
                    if end / 2 == i || segment_distance(target, a, b) > reach {
                        return;
                    }
                    let t = locate(strand, k, target, eps);
                    let at = paper(strand.path.point(t));
                    if distance(at, target) <= eps
                        && distance(at, paper(strand.pts[0])) > eps
                        && distance(at, paper(*strand.pts.last().unwrap())) > eps
                        && t > first
                        && t < last
                    {
                        hits.push((end, t));
                    }
                },
            );
        }
        // Keep endpoint order, with chord order breaking ties.
        hits.sort_by_key(|&(end, _)| end);
        output.push(hits.drain(..).map(|(_, t)| t).collect());
    }
    output
}

fn meet(
    strands: &[Strand],
    ca: (usize, usize),
    cb: (usize, usize),
    eps: f64,
    splits: &mut [Vec<f64>],
) {
    let ends = |(s, i): (usize, usize)| [paper(strands[s].pts[i]), paper(strands[s].pts[i + 1])];
    let [p, q] = [ends(ca), ends(cb)];
    let [dp, dq] = [sub(p[1], p[0]), sub(q[1], q[0])];
    let [lp, lq] = [dp[0].portable_hypot(dp[1]), dq[0].portable_hypot(dq[1])];
    if lp <= eps || lq <= eps {
        return;
    }
    // Signed distances of each chord's ends from the other chord's line.
    let from_p = q.map(|point| cross(dp, sub(point, p[0])) / lp);
    let from_q = p.map(|point| cross(dq, sub(point, q[0])) / lq);
    let mut split = |chord: (usize, usize), target: P2| {
        let t = locate(&strands[chord.0], chord.1, target, eps);
        splits[chord.0].push(t);
    };
    // An end of one chord strictly inside the other chord.
    let mut touched = false;
    for (chord, own, other, offsets, direction, length) in
        [(ca, p, q, from_p, dp, lp), (cb, q, p, from_q, dq, lq)]
    {
        for (end, offset) in other.into_iter().zip(offsets) {
            let station = dot(sub(end, own[0]), direction) / length;
            if offset.abs() <= eps && station > eps && station < length - eps {
                split(chord, end);
                touched = true;
            }
        }
    }
    if touched || from_p.iter().all(|d| d.abs() <= eps) || from_q.iter().all(|d| d.abs() <= eps) {
        return;
    }
    if from_p[0] * from_p[1] < 0. && from_q[0] * from_q[1] < 0. {
        let s = from_q[0] / (from_q[0] - from_q[1]);
        let u = from_p[0] / (from_p[0] - from_p[1]);
        let (sa, sb) = (&strands[ca.0], &strands[cb.0]);
        let start = [
            sa.ts[ca.1] + (sa.ts[ca.1 + 1] - sa.ts[ca.1]) * s,
            sb.ts[cb.1] + (sb.ts[cb.1 + 1] - sb.ts[cb.1]) * u,
        ];
        let [ta, tb] = crossing((sa, ca.1), (sb, cb.1), start, eps);
        splits[ca.0].push(ta);
        splits[cb.0].push(tb);
    }
}

#[cfg(test)]
mod tests;

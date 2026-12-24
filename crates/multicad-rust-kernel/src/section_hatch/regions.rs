//! Partition a drawing along its visible outlines, then discard subdivision
//! edges between cells with the same material owner.
use super::*;

/// The partition already supplies closed boundaries and a triangulation.
/// Keep these together so a near-tangent crossing is never split twice.
pub struct VisibleRegion {
    pub(super) boundary: Vec<Segment>,
    pub(super) triangles: Vec<[Point; 3]>,
}

// Snap drawing chords to a nanometre grid. The bounded coordinates fit in
// 48 bits, so orientation products fit in i128. Compute each crossing once
// and share its vertex, including T junctions and overlapping segments.
// Splitting constrained triangles in place can invert a nearly flat face.
type Vertex = [i64; 2];
type Chord = [Vertex; 2];
const GRID: f64 = 1e6;

fn orient(a: Vertex, b: Vertex, p: Vertex) -> i128 {
    i128::from(b[0] - a[0]) * i128::from(p[1] - a[1])
        - i128::from(b[1] - a[1]) * i128::from(p[0] - a[0])
}

fn partition(outlines: impl Iterator<Item = Segment>) -> Result<Triangulation2d, HatchError> {
    let mut edges = BTreeSet::new();
    for (count, segment) in outlines.enumerate() {
        if count >= MAX_BOUNDARY {
            return Err(HatchError::Limit);
        }
        if segment
            .iter()
            .flatten()
            .any(|x| !x.is_finite() || x.abs() > 1e8)
        {
            return Err(HatchError::Invalid);
        }
        let mut pair = segment.map(|p| p.map(|x| (x * GRID).round() as i64));
        pair.sort_unstable();
        if pair[0] != pair[1] {
            edges.insert(pair);
        }
    }
    // Snapping an intersection can place it on an adjacent chord. Repeat
    // under the same budget until the subdivision is stable.
    let mut budget = MAX_WORK;
    for _ in 0..8 {
        let next = split(&edges, &mut budget)?;
        if next == edges {
            return triangulate(edges);
        }
        edges = next;
    }
    Err(HatchError::Limit)
}

fn split(input: &BTreeSet<Chord>, budget: &mut usize) -> Result<BTreeSet<Chord>, HatchError> {
    let edges: Vec<Chord> = input.iter().copied().collect();
    let mut splits: Vec<_> = edges.iter().map(|&pair| BTreeSet::from(pair)).collect();
    let mut count = edges.len();
    for (i, &[a, b]) in edges.iter().enumerate() {
        for (j, &[c, d]) in edges.iter().enumerate().skip(i + 1) {
            if c[0] > b[0] {
                break;
            }
            *budget = budget.checked_sub(1).ok_or(HatchError::Limit)?;
            if a[1].max(b[1]) < c[1].min(d[1]) || c[1].max(d[1]) < a[1].min(b[1]) {
                continue;
            }
            let [ac, ad] = [c, d].map(|p| orient(a, b, p));
            let [ca, cb] = [a, b].map(|p| orient(c, d, p));
            if ac.signum() * ad.signum() < 0 && ca.signum() * cb.signum() < 0 {
                let t = ca as f64 / (ca - cb) as f64;
                let crossing =
                    std::array::from_fn(|k| a[k] + ((b[k] - a[k]) as f64 * t).round() as i64);
                count += usize::from(splits[i].insert(crossing))
                    + usize::from(splits[j].insert(crossing));
            } else {
                for (side, p, k, [lo, hi]) in [
                    (ac, c, i, [a, b]),
                    (ad, d, i, [a, b]),
                    (ca, a, j, [c, d]),
                    (cb, b, j, [c, d]),
                ] {
                    if side == 0 && lo < p && p < hi {
                        count += usize::from(splits[k].insert(p));
                    }
                }
            }
            if count > MAX_BOUNDARY {
                return Err(HatchError::Limit);
            }
        }
    }
    let mut output = BTreeSet::new();
    for (vertices, [a, b]) in splits.into_iter().zip(edges) {
        let mut vertices: Vec<_> = vertices.into_iter().collect();
        if (b[1] - a[1]).abs() > b[0] - a[0] {
            vertices.sort_unstable_by_key(|p| (p[1], p[0]));
        }
        for pair in vertices.windows(2) {
            let mut edge = [pair[0], pair[1]];
            edge.sort_unstable();
            output.insert(edge);
        }
    }
    Ok(output)
}

fn triangulate(edges: BTreeSet<Chord>) -> Result<Triangulation2d, HatchError> {
    let mut ids = BTreeMap::new();
    let mut cdt = Triangulation2d::new();
    for point in edges.iter().flatten() {
        if let std::collections::btree_map::Entry::Vacant(slot) = ids.entry(*point) {
            let [x, y] = point.map(|x| x as f64);
            slot.insert(
                cdt.insert(Point2::new(x, y))
                    .map_err(|_| HatchError::Invalid)?,
            );
        }
    }
    for [a, b] in edges {
        if cdt.try_add_constraint(ids[&a], ids[&b]).is_empty() {
            return Err(HatchError::Invalid);
        }
    }
    Ok(cdt)
}

pub fn visible_regions<E>(
    outlines: impl Iterator<Item = Segment>,
    mut owner: impl FnMut(Point) -> Result<Option<usize>, E>,
    failure: impl Fn(HatchError) -> E,
) -> Result<BTreeMap<usize, VisibleRegion>, E> {
    let cdt = partition(outlines).map_err(failure)?;
    let mut boundaries = BTreeMap::<_, (BTreeSet<_>, Vec<_>)>::new();
    for face in cdt.inner_faces() {
        let center = face.center();
        let Some(source) = owner([center.x / GRID, center.y / GRID])? else {
            continue;
        };
        let (boundary, triangles) = boundaries.entry(source).or_default();
        triangles.push(face.positions().map(|p| [p.x / GRID, p.y / GRID]));
        for edge in face.adjacent_edges() {
            let id = edge.as_undirected().fix();
            if !boundary.insert(id) {
                boundary.remove(&id);
            }
        }
    }
    Ok(boundaries
        .into_iter()
        .map(|(source, (edges, triangles))| {
            let segments = edges
                .into_iter()
                .map(|edge| {
                    cdt.undirected_edge(edge)
                        .positions()
                        .map(|p| [p.x / GRID, p.y / GRID])
                })
                .collect();
            (
                source,
                VisibleRegion {
                    boundary: segments,
                    triangles,
                },
            )
        })
        .collect())
}

#[test]
fn shared_endpoints_overlaps_and_crossings_keep_a_single_region() {
    let edges = [
        [[0., 0.], [8., 0.]],
        [[8., 0.], [8., 8.]],
        [[8., 8.], [0., 8.]],
        [[0., 8.], [0., 0.]],
        [[0., 0.], [8., 8.]],
        [[8., 0.], [0., 8.]],
        [[4., 0.], [4., 8.]],
        [[0., 4.], [8., 4.]],
        [[2., 0.], [7., 0.]],
        [[4., 4.], [7., 7.]],
        [[4.0000001, 4.], [7., 7.]],
    ];
    let run =
        |edges: Vec<Segment>| visible_regions(edges.into_iter(), |_| Ok(Some(0)), |e| e).unwrap();
    let result = run(edges.to_vec());
    let reversed = run(edges.into_iter().rev().collect());
    assert_eq!(result[&0].triangles, reversed[&0].triangles);
    let area: f64 = result[&0]
        .triangles
        .iter()
        .map(|&[a, b, c]| {
            ((b[0] - a[0]) * (c[1] - a[1]) - (c[0] - a[0]) * (b[1] - a[1])).abs() / 2.
        })
        .sum();
    assert_eq!(area, 64.);
    assert!(
        result[&0]
            .boundary
            .iter()
            .all(|[a, b]| (0..2).any(|k| a[k] == b[k] && (a[k] == 0. || a[k] == 8.)))
    );
}

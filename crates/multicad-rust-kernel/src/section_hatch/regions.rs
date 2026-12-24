//! Partition a drawing along its visible outlines, then discard subdivision
//! edges between cells with the same material owner.
use super::*;

/// The partition already supplies closed boundaries and a triangulation.
/// Keep these together so a near-tangent crossing is never split twice.
pub struct VisibleRegion {
    pub(super) boundary: Vec<Segment>,
    pub(super) triangles: Vec<[Point; 3]>,
}

pub fn visible_regions<E>(
    outlines: impl Iterator<Item = Segment>,
    mut owner: impl FnMut(Point) -> Result<Option<usize>, E>,
    failure: impl Fn(HatchError) -> E,
) -> Result<BTreeMap<usize, VisibleRegion>, E> {
    let mut cdt = Triangulation2d::new();
    let mut edges = BTreeSet::new();
    for (count, segment) in outlines.enumerate() {
        if count >= MAX_BOUNDARY {
            return Err(failure(HatchError::Limit));
        }
        let mut insert = |point: Point| {
            if point.iter().any(|x| !x.is_finite() || x.abs() > 1e8) {
                return Err(failure(HatchError::Invalid));
            }
            // Merge roundoff at shared endpoints before splitting crossings.
            let [x, y] = point.map(|x| (x * 1e6).round() / 1e6);
            cdt.insert(Point2::new(x, y))
                .map_err(|_| failure(HatchError::Invalid))
        };
        let mut pair = [insert(segment[0])?, insert(segment[1])?];
        pair.sort_unstable();
        if pair[0] != pair[1] {
            edges.insert(pair);
        }
    }
    let mut work = MAX_WORK;
    for [a, b] in edges {
        let splits = cdt.add_constraint_and_split(a, b, |p| p);
        work = work
            .checked_sub(splits.len())
            .ok_or_else(|| failure(HatchError::Limit))?;
        if cdt.num_constraints() > MAX_BOUNDARY {
            return Err(failure(HatchError::Limit));
        }
    }
    let mut boundaries = BTreeMap::<_, (BTreeSet<_>, Vec<_>)>::new();
    for face in cdt.inner_faces() {
        let center = face.center();
        let Some(source) = owner([center.x, center.y])? else {
            continue;
        };
        let (boundary, triangles) = boundaries.entry(source).or_default();
        triangles.push(face.positions().map(|p| [p.x, p.y]));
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
                .map(|edge| cdt.undirected_edge(edge).positions().map(|p| [p.x, p.y]))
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

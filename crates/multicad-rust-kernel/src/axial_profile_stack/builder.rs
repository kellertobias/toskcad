use super::*;
use std::collections::BTreeMap;
pub(super) struct Builder {
    pub(super) vertices: Vec<Point>,
    vertex_ids: BTreeMap<[u64; 3], usize>,
    pub(super) edges: Vec<Edge>,
    edge_ids: BTreeMap<[usize; 2], usize>,
    pub(super) faces: Vec<Face>,
}
impl Builder {
    pub(super) fn new() -> Self {
        Self {
            vertices: Vec::new(),
            vertex_ids: BTreeMap::new(),
            edges: Vec::new(),
            edge_ids: BTreeMap::new(),
            faces: Vec::new(),
        }
    }
    fn vertex(&mut self, p: Point) -> usize {
        let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
        *self.vertex_ids.entry(key).or_insert_with(|| {
            let id = self.vertices.len();
            self.vertices.push(p);
            id
        })
    }
    pub(super) fn face(
        &mut self,
        points: &[Point],
        curves: &[Curve],
        support: Support,
        center: Point,
        area: f64,
        source: usize,
    ) {
        let ids: Vec<_> = points.iter().map(|&p| self.vertex(p)).collect();
        let mut boundary = Vec::with_capacity(ids.len());
        for (i, (&a, &b)) in ids
            .iter()
            .zip(ids.iter().cycle().skip(1))
            .enumerate()
            .take(ids.len())
        {
            let mut key = [a, b];
            key.sort();
            let edge = if let Some(&edge) = self.edge_ids.get(&key) {
                let old = &self.edges[edge];
                assert_eq!(old.vertices, [b, a]);
                let expected = match old.curve {
                    Curve::Line => Curve::Line,
                    Curve::Arc {
                        center_mm,
                        radius_mm,
                        sweep_rad,
                    } => Curve::Arc {
                        center_mm,
                        radius_mm,
                        sweep_rad: -sweep_rad,
                    },
                };
                // Both uses are authored by this sealed factory. A mismatch
                // is a programming error, not a recoverable source input.
                assert_eq!(expected, curves[i]);
                edge
            } else {
                let edge = self.edges.len();
                self.edges.push(Edge {
                    vertices: [a, b],
                    curve: curves[i],
                });
                self.edge_ids.insert(key, edge);
                edge
            };
            boundary.push(OrientedEdge {
                edge,
                forward: self.edges[edge].vertices == [a, b],
            });
        }
        self.faces.push(Face {
            support,
            boundary,
            center_mm: center,
            area_mm2: area,
            sources: vec![source],
        });
    }
}
pub(super) fn cap_properties(points: &[Point], curves: &[Curve]) -> (Point, f64) {
    let mut twice_area = 0.;
    let mut mx = 0.;
    let mut my = 0.;
    for (i, (a, b)) in points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .enumerate()
        .take(points.len())
    {
        match curves[i] {
            Curve::Line => {
                twice_area += a[0] * b[1] - b[0] * a[1];
                mx += (b[1] - a[1]) * (a[0] * a[0] + a[0] * b[0] + b[0] * b[0]) / 6.;
                my -= (b[0] - a[0]) * (a[1] * a[1] + a[1] * b[1] + b[1] * b[1]) / 6.;
            }
            Curve::Arc {
                radius_mm: r,
                sweep_rad,
                ..
            } => {
                twice_area += r * r * sweep_rad;
                let primitive = |x: f64| x - x * x * x / 3.;
                mx += r * r * r / 2. * (primitive(b[1] / r) - primitive(a[1] / r));
                my -= r * r * r / 2. * (primitive(b[0] / r) - primitive(a[0] / r));
            }
        }
    }
    let area = twice_area / 2.;
    ([mx / area, my / area, points[0][2]], area.abs())
}

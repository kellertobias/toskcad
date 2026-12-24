//! Static bounding volume hierarchy for the exact drawing passes. The
//! caller supplies the overlap predicate so that a query uses precisely the
//! same tolerances and floating-point comparisons as the final test.

type Bounds<const D: usize> = [[f64; D]; 2];

struct Node<const D: usize> {
    bounds: Bounds<D>,
    /// First node after this subtree, in preorder.
    next: usize,
    /// Range in the permutation for a leaf, empty for an internal node.
    items: std::ops::Range<usize>,
}

pub(in crate::drawing) struct Index<'a, const D: usize> {
    boxes: &'a [Bounds<D>],
    order: Vec<usize>,
    nodes: Vec<Node<D>>,
}

impl<'a, const D: usize> Index<'a, D> {
    pub(in crate::drawing) fn new(boxes: &'a [Bounds<D>]) -> Self {
        let mut order: Vec<_> = (0..boxes.len()).collect();
        let mut nodes = Vec::new();
        if !boxes.is_empty() {
            Self::build(boxes, &mut order, 0, &mut nodes);
        }
        Self {
            boxes,
            order,
            nodes,
        }
    }

    fn build(boxes: &[Bounds<D>], order: &mut [usize], first: usize, nodes: &mut Vec<Node<D>>) {
        let mut bounds = boxes[order[0]];
        let center = |i: usize, k: usize| boxes[i][0][k].midpoint(boxes[i][1][k]);
        let mut low = [f64::INFINITY; D];
        let mut high = [f64::NEG_INFINITY; D];
        for &i in order.iter() {
            for k in 0..D {
                bounds[0][k] = bounds[0][k].min(boxes[i][0][k]);
                bounds[1][k] = bounds[1][k].max(boxes[i][1][k]);
                let mid = center(i, k);
                low[k] = low[k].min(mid);
                high[k] = high[k].max(mid);
            }
        }
        let node = nodes.len();
        nodes.push(Node {
            bounds,
            next: node + 1,
            items: first..first + order.len(),
        });
        if order.len() <= 8 {
            return;
        }
        let span = |k: usize| high[k] - low[k];
        let axis = (0..D).max_by(|&a, &b| span(a).total_cmp(&span(b))).unwrap();
        let mid = order.len() / 2;
        order.select_nth_unstable_by(mid, |&i, &j| center(i, axis).total_cmp(&center(j, axis)));
        let (left, right) = order.split_at_mut(mid);
        Self::build(boxes, left, first, nodes);
        Self::build(boxes, right, first + mid, nodes);
        nodes[node].next = nodes.len();
        nodes[node].items = 0..0;
    }

    /// Calls `hit` once for each matching input index, in spatial order.
    /// `overlaps` must also accept every enclosing box of a match.
    pub(in crate::drawing) fn visit(
        &self,
        overlaps: impl FnMut(&Bounds<D>) -> bool,
        mut hit: impl FnMut(usize),
    ) {
        self.any(overlaps, |i| {
            hit(i);
            false
        });
    }

    /// As for visit, but stops when a candidate passes the exact test.
    pub(in crate::drawing) fn any(
        &self,
        mut overlaps: impl FnMut(&Bounds<D>) -> bool,
        mut hit: impl FnMut(usize) -> bool,
    ) -> bool {
        let mut at = 0;
        while let Some(node) = self.nodes.get(at) {
            if !overlaps(&node.bounds) {
                at = node.next;
                continue;
            }
            for &i in &self.order[node.items.clone()] {
                if overlaps(&self.boxes[i]) && hit(i) {
                    return true;
                }
            }
            at += 1;
        }
        false
    }
}

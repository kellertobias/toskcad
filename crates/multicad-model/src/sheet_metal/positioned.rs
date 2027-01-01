//! Register each bend on the original sheet, then trim the retained web at
//! the selected bend tangent. The same resulting hinge drives the native
//! folded solid and developed cut pattern.
use super::*;
use multicad_core::model::{FlangeReference, ResolvedFlange};
use std::collections::BTreeMap;

const EPS: f64 = 1e-6;

pub(crate) struct SketchBendLine {
    pub ends_mm: [[f64; 3]; 2],
    pub normal: [f64; 3],
}

pub(crate) type SketchBendLines = BTreeMap<(EntityId, EntityId), SketchBendLine>;

pub(super) struct Located {
    pub edge: usize,
    pub reference: [[f64; 2]; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Outline(usize),
    Bend(usize),
}

#[derive(Clone, Copy)]
struct Edge {
    ends: [[f64; 2]; 2],
    source: Source,
}

impl Edge {
    fn new(index: usize, edge: &CurvedEdge2d) -> Result<Self, String> {
        match *edge {
            CurvedEdge2d::Line { a, b } => Ok(Self {
                ends: [a, b],
                source: Source::Outline(index),
            }),
            _ => Err("Positioned bends need a straight-sided sheet outline".into()),
        }
    }

    fn curve(self) -> CurvedEdge2d {
        let [a, b] = self.ends;
        CurvedEdge2d::Line { a, b }
    }
}

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: [f64; 2]) -> f64 {
    a[0].portable_hypot(a[1])
}

fn dot2(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

struct Cut {
    root: [f64; 2],
    outward: [f64; 2],
}

impl Cut {
    fn distance(&self, point: [f64; 2]) -> f64 {
        dot2(sub(point, self.root), self.outward)
    }

    fn trim(&self, edges: Vec<Edge>, source: Source) -> Result<Vec<Edge>, String> {
        let mut kept = vec![];
        for edge in edges {
            let [a, b] = edge.ends;
            let [d1, d2] = edge.ends.map(|point| {
                let d = self.distance(point);
                if d.abs() <= EPS { 0. } else { d }
            });
            let point_on_root = || {
                let t = d1 / (d1 - d2);
                std::array::from_fn(|i| a[i] + t * (b[i] - a[i]))
            };
            let ends = match (d1 > 0., d2 > 0.) {
                (false, false) => [a, b],
                (false, true) => [a, point_on_root()],
                (true, false) => [point_on_root(), b],
                (true, true) => continue,
            };
            if length(sub(ends[1], ends[0])) > EPS {
                kept.push(Edge { ends, ..edge });
            }
        }
        let gaps: Vec<_> = (0..kept.len())
            .filter_map(|index| {
                let ends = [kept[index].ends[1], kept[(index + 1) % kept.len()].ends[0]];
                (length(sub(ends[1], ends[0])) > EPS).then_some((index, ends))
            })
            .collect();
        let &[(index, ends)] = gaps.as_slice() else {
            return Err("The bend must leave one connected stationary web and one hinge".into());
        };
        kept.insert(index + 1, Edge { ends, source });
        Ok(kept)
    }

    fn clears(&self, edge: &CurvedEdge2d) -> bool {
        let farthest = match edge {
            CurvedEdge2d::Line { a, b } => self.distance(*a).max(self.distance(*b)),
            CurvedEdge2d::Circle { center, radius_mm } => self.distance(*center) + radius_mm,
            CurvedEdge2d::Arc {
                center,
                a,
                b,
                clockwise,
            } => {
                let heading = |p: [f64; 2]| p[1].portable_atan2(p[0]);
                let start = heading(sub(*a, *center));
                let end = heading(sub(*b, *center));
                let extrema = heading(self.outward);
                let delta = |to: f64| {
                    let step = if *clockwise { start - to } else { to - start };
                    step.rem_euclid(std::f64::consts::TAU)
                };
                if delta(extrema) <= delta(end) {
                    self.distance(*center) + length(sub(*a, *center))
                } else {
                    self.distance(*a).max(self.distance(*b))
                }
            }
            CurvedEdge2d::BSpline(_) => return false,
        };
        farthest < -EPS
    }
}

pub(super) fn prepare(
    base: &mut CurvedProfile,
    origins: &mut Vec<Origin>,
    sheet: &model::ResolvedSheet,
    lines: &SketchBendLines,
) -> Result<Option<Vec<Located>>, String> {
    if !sheet
        .flanges
        .iter()
        .any(|flange| flange.position.is_some() || flange.reference != FlangeReference::Edge)
    {
        return Ok(None);
    }
    let edges: Vec<_> = base
        .outer
        .iter()
        .enumerate()
        .map(|(index, edge)| Edge::new(index, edge))
        .collect::<Result<_, _>>()?;
    if origins.len() < edges.len() {
        return Err("The sheet outline has no matching source edges".into());
    }
    let outline = model::sheet_outline_from_frame(
        SheetFrame {
            origin: base.frame.origin,
            u: base.frame.u,
            v: base.frame.v,
        },
        &edges
            .iter()
            .map(|edge| (edge.ends[0], edge.ends[1], true))
            .collect::<Vec<_>>(),
        sheet.reverse,
        sheet.thickness_mm,
    );
    let local_vector = |world| [dot(world, base.frame.u), dot(world, base.frame.v)];
    let local =
        |world: [f64; 3]| local_vector(std::array::from_fn(|i| world[i] - base.frame.origin[i]));
    let mut retained = edges.clone();
    let mut references = Vec::new();
    let mut cuts = Vec::new();
    for flange in &sheet.flanges {
        let fail = |message| format!("Flange {}: {message}", flange.index + 1);
        let guide = match flange.reference {
            FlangeReference::SketchLine { sketch, curve, .. } => {
                let line = lines
                    .get(&(sketch, curve))
                    .ok_or_else(|| fail("The solved sketch line is missing"))?;
                if dot(outline.normal, line.normal).abs() < 1. - 1e-9 {
                    return Err(fail("The bend sketch plane must be parallel to the sheet"));
                }
                model::sketch_flange_guide(&outline, flange, line.ends_mm)
            }
            FlangeReference::Edge => model::edge_flange_guide(&outline, flange),
        }
        .map_err(|e| format!("Flange {}: {e}", flange.index + 1))?;
        let source =
            if flange.reference != FlangeReference::Edge || flange.bend_start_offset_mm > EPS {
                let cut = Cut {
                    root: local(guide.span_mm[0]),
                    outward: local_vector(guide.outward),
                };
                if base.holes.iter().flatten().any(|edge| !cut.clears(edge)) {
                    return Err(fail(
                        "A base opening crosses the bend line or lies on its moving side",
                    ));
                }
                let source = Source::Bend(flange.index);
                retained = cut
                    .trim(retained, source)
                    .map_err(|e| format!("Flange {}: {e}", flange.index + 1))?;
                cuts.push((flange.index, cut));
                source
            } else {
                Source::Outline(flange.edge)
            };
        references.push((flange, source, guide.reference_span_mm.map(local)));
    }

    let located: Vec<_> = references
        .into_iter()
        .map(|(flange, source, reference)| {
            if let Source::Outline(original) = source
                && let Some((other, _)) = cuts.iter().find(|(_, cut)| {
                    edges[original]
                        .ends
                        .iter()
                        .any(|&point| cut.distance(point) > EPS)
                })
            {
                let [first, second] = [flange.index.min(*other), flange.index.max(*other)];
                return Err(format!(
                    "Flanges {} and {} conflict because one bend divides the other flange's edge",
                    first + 1,
                    second + 1,
                ));
            }
            let edge = retained
                .iter()
                .position(|edge| edge.source == source)
                .ok_or_else(|| {
                    format!(
                        "Flange {} is on the moving side of another bend",
                        flange.index + 1
                    )
                })?;
            Ok(Located { edge, reference })
        })
        .collect::<Result<_, String>>()?;

    let mut retained_origins = Vec::new();
    for edge in &retained {
        let source = match edge.source {
            Source::Outline(index) => origins[index].clone(),
            Source::Bend(index) => {
                let flange: &ResolvedFlange = &sheet.flanges[index];
                match flange.reference {
                    FlangeReference::Edge => origins[flange.edge].clone(),
                    FlangeReference::SketchLine { curve, .. } => Origin {
                        source: curve,
                        role: "sheet.sketch_bend".into(),
                    },
                }
            }
        };
        retained_origins.push(source);
    }
    retained_origins.extend_from_slice(&origins[edges.len()..]);
    *origins = retained_origins;
    base.outer = retained.into_iter().map(Edge::curve).collect();
    Ok(Some(located))
}
